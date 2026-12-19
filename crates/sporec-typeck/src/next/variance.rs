//! Variance is an opt-in transport operation. Invariance is absorbing,
//! including under a second function domain. Strict positivity of
//! recursive storage is checked independently in positivity.rs.
use super::*;

impl Checker {
    pub(super) fn variance(&self, q: &str, i: usize) -> i8 {
        if matches!(q, "builtin.Id" | "builtin.Path") && i == 0 {
            return 1;
        }
        let Some(d) = self.world.defs.get(q) else {
            return 0;
        };
        let outer = if d.item.kind == Kind::Case {
            self.headers[&d.scope].generics.len()
        } else {
            0
        };
        if i < outer {
            return self.variance(&d.scope, i);
        }
        d.item.generics.get(i - outer).map_or(0, |p| p.variance)
    }

    fn allowed(&self, ty: &T, key: &str, sign: i8) -> bool {
        if !ty.contains(key) {
            return true;
        }
        let t = self.whnf(ty);
        if !t.contains(key) {
            return true;
        }
        let visit = |x: &T, p| self.allowed(x, key, p);
        match &*t {
            Local(n) => n != key || sign > 0,
            Pi(xs, e, r) => {
                xs.iter().all(|p| visit(&p.ty, -sign))
                    && e.iter().all(|l| visit(l, 0))
                    && visit(r, sign)
            }
            Forall(xs, r) => xs.iter().all(|p| visit(&p.ty, -sign)) && visit(r, sign),
            Sigma(xs) => xs.iter().all(|p| visit(&p.ty, sign)),
            Nominal(n, args) => args
                .iter()
                .enumerate()
                .all(|(i, v)| visit(v, sign * self.variance(n, i))),
            Cube(_, body, faces) => visit(body, sign) && faces.iter().all(|(_, e)| visit(e, 0)),
            // No map for an unknown family, stuck computation or test.
            _ => false,
        }
    }

    pub(super) fn check_variance(&mut self) -> Result<()> {
        for q in self.bases.keys().cloned().collect::<Vec<_>>() {
            let d = self.world.defs[&q].clone();
            if d.trusted {
                continue;
            }
            let h = self.headers[&q].clone();
            let inherited = h.generics.len() - d.item.generics.len();
            for (i, p) in d.item.generics.iter().enumerate() {
                if p.variance == 0 {
                    continue;
                }
                let index = inherited + i;
                let slot = &h.generics[index];
                let mut pending = vec![q.clone()];
                while let Some(name) = pending.pop() {
                    if let Some(children) = self.world.branches.get(&name) {
                        pending.extend(children.iter().cloned());
                    }
                    let invalid = |member: &str| {
                        d.error(
                            "invalid_variance",
                            format!(
                                "{} occurs with incompatible polarity in {member}",
                                p.name.node
                            ),
                        )
                    };
                    if let Some(bases) = self.bases.get(&name) {
                        for parent in bases {
                            if self.world.defs[&name].item.kind == Kind::Case
                                && parent.head() == Some(world::outer(&name))
                                && parent.args().get(index) != Some(&slot.term())
                            {
                                return Err(invalid(&name));
                            }
                            if !self.allowed(parent, &slot.key, p.variance) {
                                return Err(invalid(&name));
                            }
                        }
                    }
                    for member in self.world.children_of(&name) {
                        let k = self.world.defs[member].item.kind;
                        if !world::instance(k) {
                            continue;
                        }
                        if let Some(ty) = self
                            .report
                            .image
                            .definitions
                            .get(member)
                            .map(|d| d.ty.clone())
                            .or_else(|| self.headers.get(member)?.ty(k == Kind::Method))
                            && !self.allowed(&ty, &slot.key, p.variance)
                        {
                            return Err(invalid(member));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
