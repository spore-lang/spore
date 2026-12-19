//! Projections compose with inheritance but never bring a member or
//! pattern into scope. Track every path, including sibling projections
//! with different targets. Only a strictly smaller instance can recur.
use super::*;

#[derive(Clone)]
pub(super) struct Projection {
    pub fields: Vec<String>,
    pub target: T,
}

impl Checker {
    pub(super) fn projection(&self, ty: &T) -> Option<(String, T)> {
        let q = ty.head()?;
        if q == "builtin.Refined" {
            return Some(("value".into(), ty.args().first()?.clone()));
        }
        let (field, target) = self.projections.get(q)?;
        Some((field.clone(), target.sub(&self.member_subst(q, ty))))
    }

    fn collect_projections(
        &self,
        view: &T,
        active: &mut BTreeMap<String, T>,
        fields: &mut Vec<String>,
        paths: &mut Vec<Projection>,
    ) -> std::result::Result<(), String> {
        if let Some((name, target)) = self.projection(view) {
            let q = view.head().unwrap();
            let prev = active.insert(q.into(), view.clone());
            if let Some(t) = prev.as_ref()
                && !self.descending(t, view)
            {
                return Err(q.into());
            }
            fields.push(name);
            let target = self.whnf(&target);
            if !paths
                .iter()
                .any(|p| p.fields == *fields && p.target == target)
            {
                paths.push(Projection {
                    fields: fields.clone(),
                    target: target.clone(),
                });
                self.collect_projections(&target, active, fields, paths)?;
            }
            fields.pop();
            if let Some(t) = prev {
                active.insert(q.into(), t);
            } else {
                active.remove(q);
            }
        }
        for parent in self.parents(view) {
            self.collect_projections(&parent, active, fields, paths)?;
        }
        Ok(())
    }

    fn projections_from(&self, view: &T) -> std::result::Result<Vec<Projection>, String> {
        let mut paths = Vec::new();
        self.collect_projections(view, &mut BTreeMap::new(), &mut Vec::new(), &mut paths)?;
        Ok(paths)
    }

    pub(super) fn project_to(&self, env: &Env, from: &T, to: &T) -> Option<Projection> {
        self.projections_from(from)
            .ok()?
            .into_iter()
            .find(|p| self.directly_compatible(env, &p.target, to))
    }

    pub(super) fn validate_projections(&self, env: &Env, source: &T) -> Result<()> {
        let d = &self.world.defs[source.head().unwrap()];
        let paths = self.projections_from(source).map_err(|n| {
            d.error(
                "projection_cycle",
                format!("projection revisits '{n}' without a smaller instance"),
            )
        })?;
        let mut targets = Vec::<(T, &[String])>::new();
        for path in &paths {
            let name = &path.fields[0];
            let Some((field, _)) = self.lookup_member(source, name) else {
                return Err(d.error(
                    "invalid_projection",
                    format!("missing independent field '{name}'"),
                ));
            };
            let slot = &self.world.defs[&field].item;
            if slot.kind != Kind::Field || slot.erased || slot.public.is_none() {
                return Err(d.error(
                    "invalid_projection",
                    format!("'{name}' must stay public, independent and retained"),
                ));
            }
            // A shared descendant can create a conflict even when neither
            // projected type is itself a subtype of the other.
            let mut pending = vec![path.target.clone()];
            while let Some(target) = pending.pop() {
                if self.directly_compatible(env, source, &target)
                    || targets
                        .iter()
                        .any(|(t, ns)| *ns != path.fields && self.equal(env, t, &target))
                {
                    return Err(d.error(
                        "E_PATH_COHERENCE",
                        format!("conflicting views from {source} to {target}"),
                    ));
                }
                pending.extend(self.parents(&target));
                targets.push((target, &path.fields));
            }
        }
        Ok(())
    }

    pub(super) fn conflicts_with(&self, env: &Env, from: &T, to: &T) -> bool {
        self.projections_from(from)
            .is_ok_and(|routes| routes.iter().any(|p| self.equal(env, &p.target, to)))
    }
}
