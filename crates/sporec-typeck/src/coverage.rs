//! Ordered matches are evaluated in source order. Exhaustiveness is a
//! separate question about the union of the rows. Specialize a column at
//! a time and keep the empty eliminations used for each residual region.
use super::patterns::wildcard;
use super::*;

type Path = Vec<String>;
pub(super) type Support = BTreeSet<Path>;

#[derive(Clone)]
struct Column {
    key: String,
    ty: T,
    path: Path,
}

/// Only independently accessible fields of a record actually split by
/// this matrix are available. In particular the surrounding context is
/// not a pool from which to synthesize contradictions.
#[derive(Clone, Default)]
struct Matrix {
    columns: Vec<Column>,
    rows: Vec<Vec<Pat>>,
    subst: Subst,
    excluded: BTreeMap<String, BTreeSet<T>>,
    evidence: Vec<(Path, T)>,
}

impl Matrix {
    fn assign(&mut self, key: String, x: T) {
        let one = Subst::from([(key, x)]);
        for v in self.subst.values_mut() {
            *v = v.sub(&one);
        }
        self.subst.extend(one);
    }
    fn literal(&self, i: usize, pat: Option<Pat>, value: Option<T>) -> Self {
        let mut m = self.clone();
        let cell = m.columns.remove(i);
        m.rows.retain_mut(|row| {
            let p = row.remove(i);
            wildcard(&p) || pat.as_ref() == Some(&p)
        });
        if let Some(x) = value {
            m.assign(cell.key, x);
        }
        m
    }
}

impl Checker {
    pub(super) fn coverage(
        &mut self,
        env: &Env,
        ty: &T,
        patterns: &[Pat],
    ) -> Result<Option<Support>> {
        let m = Matrix {
            columns: vec![Column {
                key: self.key("#scrutinee"),
                ty: ty.clone(),
                path: vec![],
            }],
            rows: patterns.iter().map(|p| vec![p.clone()]).collect(),
            ..Matrix::default()
        };
        let mut proof = Support::new();
        Ok(self.cover(env, m, Some(0), &mut proof)?.then_some(proof))
    }

    pub(super) fn uninhabited(&self, ty: &T) -> bool {
        ty.head()
            .and_then(|n| self.world.branches.get(n))
            .is_some_and(Vec::is_empty)
    }

    fn gap_proof(&self, env: &Env, m: &Matrix, support: &mut Support) -> bool {
        for (path, ty) in &m.evidence {
            let ty = self.reduce(env, &ty.sub(&m.subst));
            let impossible = self.uninhabited(&ty)
                || matches!(&*ty, Predicate(cs) if cs.iter().any(|(p, x)| {
                    let key: T = match p {
                        Pat::Integer(k) => Integer(k.clone()).into(),
                        Pat::MachineInt(k) => MachineInt(*k).into(),
                        _ => return false,
                    };
                    let v = self.reduce(env, x);
                    v.head()
                        .and_then(|n| m.excluded.get(n))
                        .is_some_and(|xs| xs.contains(&key))
                }));
            if impossible {
                support.insert(path.clone());
                return true;
            }
        }
        false
    }

    fn cover(
        &mut self,
        env: &Env,
        mut m: Matrix,
        focus: Option<usize>,
        support: &mut Support,
    ) -> Result<bool> {
        if m.rows.iter().any(|row| row.iter().all(wildcard)) {
            return Ok(true);
        }
        let Some(i) = focus
            .or_else(|| (0..m.columns.len()).find(|&i| m.rows.iter().any(|r| !wildcard(&r[i]))))
        else {
            return Ok(self.gap_proof(env, &m, support));
        };
        let cell = m.columns[i].clone();
        let ty = env
            .pattern_view(&self.reduce(env, &cell.ty.sub(&m.subst)))
            .clone();
        if self.uninhabited(&ty) {
            support.insert(cell.path);
            return Ok(true);
        }
        if ty.is("builtin.Bool") || ty.is("builtin.Bool.True") || ty.is("builtin.Bool.False") {
            for b in [false, true] {
                if ty.is(if b {
                    "builtin.Bool.False"
                } else {
                    "builtin.Bool.True"
                }) {
                    continue;
                }
                let branch = m.literal(i, Some(Pat::Bool(b)), Some(Bool(b).into()));
                if !self.cover(env, branch, None, support)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        if ty.is("builtin.Int") || ty.head().and_then(numeric::Width::from_type_name).is_some() {
            let keys = m
                .rows
                .iter()
                .filter_map(|r| match &r[i] {
                    Pat::Integer(n) => Some((Pat::Integer(n.clone()), T::from(Integer(n.clone())))),
                    Pat::MachineInt(n) => Some((Pat::MachineInt(*n), T::from(MachineInt(*n)))),
                    _ => None,
                })
                .collect::<BTreeSet<_>>();
            for (pat, val) in &keys {
                let branch = m.literal(i, Some(pat.clone()), Some(val.clone()));
                if !self.cover(env, branch, None, support)? {
                    return Ok(false);
                }
            }
            let mut default = m.literal(i, None, None);
            default
                .excluded
                .insert(cell.key, keys.into_iter().map(|(_, v)| v).collect());
            return self.cover(env, default, None, support);
        }
        if let Some(q) = ty.head()
            && let Some(branches) = self.world.branches.get(q).cloned()
        {
            for tag in branches {
                let Some(view) = self.possible_case(env, &ty, &tag)? else {
                    continue;
                };
                let mut branch = m.clone();
                branch.columns[i].ty = view;
                branch.rows.retain(|row| match &row[i] {
                    Pat::Record(p, _) => {
                        p == &tag
                            || p.starts_with(&format!("{tag}."))
                            || self
                                .report
                                .image
                                .parents
                                .get(&tag)
                                .is_some_and(|ps| ps.contains(p))
                    }
                    p => wildcard(p),
                });
                if !self.cover(env, branch, Some(i), support)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }

        let mut slots = vec![];
        let mut shape = vec![];
        let tag = if let Sigma(parts) = &*ty {
            let mut sub = Subst::new();
            for (n, p) in parts.iter().enumerate() {
                let key = self.key("#part");
                slots.push((n.to_string(), key.clone(), p.ty.sub(&sub), true));
                if p.key != "_" {
                    sub.insert(p.key.clone(), T::local(&key));
                }
            }
            T::named("#tuple")
        } else if let Some(q) = ty.head()
            && self.world.defs.get(q).is_some_and(|d| {
                matches!(d.item.kind, Kind::Case | Kind::Type) && d.item.source == Source::Ordinary
            })
        {
            self.layout(q)?;
            for (field, key, owner) in self.fields(&ty) {
                let t = self.member_type_at(env, &key, &owner, &T::local(&cell.key), &ty)?;
                let accessible = self.world.visible(&key, &env.scope);
                slots.push((field, self.key("#field"), t, accessible));
            }
            ty.clone()
        } else {
            return Ok(self.gap_proof(env, &m, support));
        };
        m.columns.remove(i);
        for (name, key, ty, visible) in &slots {
            let mut path = cell.path.clone();
            path.push(name.clone());
            if *visible {
                m.evidence.push((path.clone(), ty.clone()));
            }
            shape.push((name.clone(), T::local(key)));
            m.columns.push(Column {
                key: key.clone(),
                ty: ty.clone(),
                path,
            });
        }
        m.assign(cell.key, Record(tag.clone(), shape).into());
        m.rows.retain_mut(|row| {
            let p = row.remove(i);
            if wildcard(&p) {
                row.extend(slots.iter().map(|_| Pat::Any));
                return true;
            }
            let Pat::Record(name, fields) = p else {
                return false;
            };
            if !tag.is(&name)
                && !tag
                    .head()
                    .and_then(|n| self.report.image.parents.get(n))
                    .is_some_and(|ps| ps.contains(&name))
            {
                return false;
            }
            for (key, ..) in &slots {
                let p = fields
                    .iter()
                    .find(|(k, _)| k == key)
                    .map_or(Pat::Any, |(_, p)| p.clone());
                row.push(p);
            }
            true
        });
        self.cover(env, m, None, support)
    }
}
