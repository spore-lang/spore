//! Relations are checked after formation, once all sibling branch paths
//! and inherited implementations are known.
use super::*;
use world::{instance, outer};

impl Checker {
    pub(super) fn owner_dependency(
        &self,
        q: &str,
        vars: &[Slot],
        levels: &[String],
        seen: &mut BTreeSet<String>,
    ) -> bool {
        if !seen.insert(q.to_owned()) {
            return false;
        }
        let depends = |t: &T| {
            vars.iter().any(|p| t.contains(&p.key))
                || self
                    .resolve_levels(t)
                    .any(&|f| matches!(f, Universe(h) if levels.iter().any(|n|h.1.contains_key(n))))
        };
        if let Some(h) = self.headers.get(q)
            && h.ty(true).is_some_and(|t| depends(&t))
        {
            return true;
        }
        let Some(d) = self.report.image.definitions.get(q) else {
            return false;
        };
        if depends(&d.body) {
            return true;
        }
        let mut deps = vec![];
        fn names(t: &T, out: &mut Vec<String>) {
            if let Global(n, _) = &**t {
                out.push(n.clone());
            }
            t.map(&mut |child| {
                names(child, out);
                child.clone()
            });
        }
        names(&d.body, &mut deps);
        deps.iter()
            .any(|n| outer(n) == outer(q) && self.owner_dependency(n, vars, levels, seen))
    }

    pub(super) fn validate_layout(&mut self, q: &str) -> Result<()> {
        let d = self.world.defs[q].clone();
        let h = self.headers[q].clone();
        let target = self.generic_view(q, &h.generics);
        let bases = self.parents(&target);
        let mut branches = BTreeMap::new();
        let mut impls = BTreeMap::new();
        let mut sources = vec![q.to_owned()];
        sources.extend(
            self.report
                .image
                .parents
                .get(q)
                .into_iter()
                .flatten()
                .cloned(),
        );
        for name in &sources {
            if let Some(branch) = self.world.defs.get(name)
                && branch.item.kind == Kind::Case
                && branches
                    .insert(&branch.scope, name)
                    .is_some_and(|other| other != name)
            {
                return Err(d.error(
                    "disjoint_branches",
                    "a value cannot inhabit two disjoint branches",
                ));
            }
            for m in self.world.children_of(name) {
                let item = &self.world.defs[m].item;
                if !instance(item.kind) {
                    continue;
                }
                if item.name.node == d.item.name.node {
                    return Err(d.error(
                        "receiver_shadow",
                        "an instance member hides the enclosing type",
                    ));
                }
                if matches!(item.kind, Kind::Property | Kind::Method)
                    && impls.insert(&item.name.node, m).is_some_and(|old| old != m)
                {
                    return Err(d.error(
                        "incoherent_member",
                        format!("distinct implementations of {}", item.name.node),
                    ));
                }
            }
        }
        for base in &bases {
            if let Some(root) = base.head()
                && self.world.branches.contains_key(root)
                && !(d.item.kind == Kind::Case && root == d.scope)
                && let Some(children) = self.world.branches.get(q)
            {
                for child in children {
                    let mapped = self.report.image.parents[child].iter().any(|p| {
                        self.world
                            .defs
                            .get(p)
                            .is_some_and(|d| d.scope == root && d.item.kind == Kind::Case)
                    });
                    if !mapped {
                        return Err(d.error(
                            "unmapped_case",
                            format!("{child} does not select a branch of {root}"),
                        ));
                    }
                }
            }
        }
        self.validate_inheritance(&h.env, &target, &bases)?;
        self.validate_projections(&h.env, &target)?;
        // Primitive formation is checked by the registered interface. In
        // particular Id and Path have no independent record layout.
        if d.item.source != Source::Primitive
            && let Some(bound) = &h.result
            && let Universe(want) = &**bound
        {
            let level = self.layout_height(&h.env, &target, &mut BTreeSet::from([q.to_owned()]));
            self.equate_levels(&level, want, d.span())
                .map_err(|p| p.at(d.file))?;
        }
        Ok(())
    }

    pub(super) fn equal_at(&self, env: &Env, ty: &T, x: &T, y: &T) -> bool {
        self.equal_at_depth(env, ty, x, y, 0)
    }

    fn equal_at_depth(&self, env: &Env, ty: &T, x: &T, y: &T, depth: usize) -> bool {
        if self.equal(env, x, y) {
            return true;
        }
        if depth >= 48 {
            return false;
        }
        let ty = self.reduce(env, ty);
        if ty.is("builtin.Unit") {
            return true;
        }
        // Use fresh coordinates, not just endpoints: paths between the same
        // functions can differ, and their fibres may themselves require eta.
        if let Some(view) = dimensions::cube_view(&ty)
            && let Cube(vars, fibre, _) = &*view
        {
            let coords = (0..vars.len())
                .map(|i| format!("#dim:{depth}:{i}"))
                .collect::<Vec<_>>();
            let at = |p: &T| At(p.clone(), coords.clone(), view.clone()).into();
            let ty = fibre.sub(&dimensions::dim_sub(vars, &coords));
            return self.equal_at_depth(env, &ty, &at(x), &at(y), depth + 1);
        }
        // Pointwise comparison is available only for pure arrows.
        if matches!(&*ty, Pi(_, p, _) if !p.is_pure()) {
            return false;
        }
        if let Pi(ps, _, result) | Forall(ps, result) = &*ty {
            let inputs = (0..ps.len())
                .map(|i| T::local(&format!("#eta:{depth}:{i}")))
                .collect::<Vec<_>>();
            let apply = |term: &T| {
                if matches!(&*ty, Forall(..)) {
                    term.instantiate(inputs.clone())
                } else {
                    term.call(inputs.clone())
                }
            };
            let (a, b) = (apply(x), apply(y));
            return self.equal_at_depth(env, &result.sub(&bind(ps, &inputs)), &a, &b, depth + 1);
        }
        if let Sigma(fields) = &*ty {
            let mut subst = Subst::new();
            for (i, p) in fields.iter().enumerate() {
                let key = i.to_string();
                let a = x.select(&key);
                if !self.equal_at_depth(env, &p.ty.sub(&subst), &a, &y.select(&key), depth + 1) {
                    return false;
                }
                if p.key != "_" {
                    subst.insert(p.key.clone(), a);
                }
            }
            return true;
        }
        let Some(n) = ty.head() else { return false };
        if !self.world.defs.get(n).is_some_and(|d| {
            matches!(d.item.kind, Kind::Type | Kind::Case) && d.item.source == Source::Ordinary
        }) || self.world.branches.contains_key(n)
        {
            return false;
        }
        self.fields(&ty)
            .iter()
            .all(|(k, _, _)| self.equal(env, &x.select(k), &y.select(k)))
    }
}

impl Checker {
    fn validate_inheritance(&mut self, env: &Env, target: &T, bases: &[T]) -> Result<()> {
        let receiver = T::local("#subject");
        let d = self.world.defs[target.head().unwrap()].clone();
        // Resolve each inherited requirement in its own parameter instance.
        // The implementation must meet *every* requirement. Parent order
        // has no semantic role, including when only one path is still open.
        let mut names = BTreeSet::new();
        for base in bases {
            for name in base.head().into_iter().chain(
                base.head()
                    .and_then(|n| self.report.image.parents.get(n))
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            ) {
                for key in self.world.children_of(name) {
                    let member = &self.world.defs[key].item;
                    if matches!(member.kind, Kind::Field | Kind::Method | Kind::Property) {
                        names.insert(member.name.node.clone());
                    }
                }
            }
        }
        for name in names {
            let Some((chosen, owner)) = self.lookup_member(target, &name) else {
                return Err(d.error(
                    "E_RELATION_INCOMPLETE",
                    format!("missing inherited member '{name}'"),
                ));
            };
            let implementation = self.world.defs[&chosen].clone();
            let mut default = None;
            for base in bases {
                let Some((key, view)) = self.lookup_member(base, &name) else {
                    continue;
                };
                let requirement = self.world.defs[&key].clone();
                if requirement.item.kind != Kind::Field && chosen != key {
                    return Err(
                        implementation.error("fixed_member", format!("cannot redefine '{name}'"))
                    );
                }
                if !requirement.item.erased && implementation.item.erased {
                    return Err(implementation.error(
                        "erasure_mismatch",
                        "specialization changes an erasure promise",
                    ));
                }
                if let Some(old) = &requirement.item.public
                    && implementation.item.public.as_ref().is_none_or(|p| {
                        !p.is_empty() && p != old && !old.starts_with(&format!("{p}."))
                    })
                {
                    return Err(implementation
                        .error("visibility_mismatch", "specialization narrows visibility"));
                }
                if implementation.item.kind == Kind::Field && owner != *target {
                    let next = if requirement.item.body.is_some() {
                        Some(self.default_value(env, &key, &view, d.span())?)
                    } else {
                        None
                    };
                    if let Some(ref existing) = default {
                        let agree = match (existing, &next) {
                            (Some(x), Some(y)) => self.equal(env, x, y),
                            (None, None) => true,
                            _ => false,
                        };
                        if !agree {
                            return Err(d.error(
                                "E_PATH_COHERENCE",
                                format!("conflicting defaults for '{name}'"),
                            ));
                        }
                    }
                    default = Some(next);
                }
                if key == chosen && view == owner {
                    continue;
                }
                let expected = self.member_type_at(env, &key, &view, &receiver, target)?;
                let actual = self.member_type_at(env, &chosen, &owner, &receiver, target)?;
                let shared = implementation.item.kind == Kind::Field && owner != *target;
                self.unify_levels(env, &actual, &expected, d.span())?;
                if !self.compatible(env, &actual, &expected)
                    || shared && !self.compatible(env, &expected, &actual)
                {
                    let code = if shared {
                        "E_PATH_COHERENCE"
                    } else {
                        "incompatible_member"
                    };
                    return Err(d.error(
                        code,
                        format!("'{name}' requires {expected}, found {actual}"),
                    ));
                }
                if requirement.item.kind != Kind::Field && view != owner {
                    let left =
                        self.bind_member(env, &chosen, &owner, &receiver, target, d.span())?;
                    let right = self.bind_member(env, &key, &view, &receiver, target, d.span())?;
                    if !self.equal(env, &left, &right) {
                        return Err(d.error(
                            "E_PATH_COHERENCE",
                            format!("distinct instances of '{name}' disagree"),
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}
