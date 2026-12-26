//! Canonical signatures for validation of the trusted standard library.
use super::*;
use crate::core::Face;

impl Image {
    pub(crate) fn canonical(&self, t: &T) -> T {
        Keys {
            image: self,
            active: BTreeSet::new(),
        }
        .normal(t, 0)
    }
}

struct Keys<'a> {
    image: &'a Image,
    active: BTreeSet<String>,
}
fn fresh(depth: usize, i: usize) -> String {
    format!("#binder{depth}:{i}")
}

impl Keys<'_> {
    fn slots(&mut self, ps: &[Slot], depth: usize) -> (Vec<Slot>, Subst) {
        let mut sub = Subst::new();
        let mut out = vec![];
        for (i, p) in ps.iter().enumerate() {
            let ty = self.normal(&p.ty.sub(&sub), depth + 1);
            let key = fresh(depth, i);
            if p.key != "_" {
                sub.insert(p.key.clone(), T::local(&key));
            }
            out.push(Slot {
                key,
                ty,
                ..p.clone()
            });
        }
        (out, sub)
    }

    fn normal(&mut self, t: &T, depth: usize) -> T {
        if depth > 96 {
            return t.clone();
        }
        let head = match &**t {
            Global(n, _) | Specialized(n, _, _) => Some(n.as_str()),
            Call(f, _) | Instantiate(f, _) => match &**f {
                Global(n, _) | Specialized(n, _, _) => Some(n.as_str()),
                Instantiate(g, _) => match &**g {
                    Global(n, _) | Specialized(n, _, _) => Some(n.as_str()),
                    _ => g.head(),
                },
                _ => None,
            },
            _ => None,
        };
        let opening = head.filter(|q| self.image.definitions.contains_key(*q));
        if let Some(n) = opening
            && !self.active.insert(n.into())
        {
            return t.clone();
        }
        let mut v = self.image.whnf(t);
        if let Global(q, levels) = &*v
            && let Some(d) = self.image.definitions.get(q)
            && matches!(&*d.body, Lambda(..))
        {
            v = d.at_levels(levels);
        } else if let Specialized(q, args, body) = &*v
            && let Some(resolved) = self.image.specialize_body(q, args, body)
            && matches!(&*resolved, Lambda(..))
        {
            v = resolved;
        }
        let result = self.components(&v, depth);
        if let Some(n) = opening {
            self.active.remove(n);
        }
        result
    }

    fn components(&mut self, t: &T, depth: usize) -> T {
        let inner = depth + 1;
        match &**t {
            Lambda(ps, b) | Forall(ps, b) | Pi(ps, _, b) => {
                let (ps, sub) = self.slots(ps, depth);
                let body = self.normal(&b.sub(&sub), inner);
                match &**t {
                    Pi(_, purity, _) => Pi(
                        ps,
                        purity
                            .iter()
                            .map(|l| self.normal(&l.sub(&sub), inner))
                            .collect(),
                        body,
                    ),
                    Forall(..) => Forall(ps, body),
                    _ => Lambda(ps, body),
                }
                .into()
            }
            Sigma(ps) => Sigma(self.slots(ps, depth).0).into(),
            Match(x, arms) => {
                let mut out = vec![];
                for (arm, body) in arms {
                    let mut sub = Subst::new();
                    let head = pattern(&arm.pattern, depth, &mut sub);
                    let guards = arm
                        .guards
                        .iter()
                        .map(|(pat, x)| {
                            let value = self.normal(&x.sub(&sub), inner);
                            (pattern(pat, depth, &mut sub), value)
                        })
                        .collect();
                    out.push((
                        ArmHead {
                            pattern: head,
                            guards,
                        },
                        self.normal(&body.sub(&sub), inner),
                    ));
                }
                Match(self.normal(x, inner), out).into()
            }
            Predicate(cs) => {
                let mut sub = Subst::new();
                Predicate(
                    cs.iter()
                        .map(|(p, x)| {
                            let value = self.normal(&x.sub(&sub), inner);
                            (pattern(p, depth, &mut sub), value)
                        })
                        .collect(),
                )
                .into()
            }
            Cube(vars, out, faces) => {
                let names = (0..vars.len()).map(|i| fresh(depth, i)).collect::<Vec<_>>();
                let sub = vars
                    .iter()
                    .zip(&names)
                    .map(|(x, y)| (x.clone(), T::local(y)))
                    .collect::<Subst>();
                let rename =
                    |n: &str, b| Face::End(sub.get(n).and_then(T::head).unwrap_or(n).to_owned(), b);
                let walls = faces
                    .iter()
                    .map(|(f, x)| (f.rename(&rename), self.normal(&x.sub(&sub), inner)))
                    .collect();
                Cube(names, self.normal(&out.sub(&sub), inner), walls).into()
            }
            Record(tag, fs) => {
                let mut fields = fs
                    .iter()
                    .map(|(k, v)| (k.clone(), self.normal(v, inner)))
                    .collect::<Vec<_>>();
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                Record(self.normal(tag, inner), fields).into()
            }
            // A stuck eliminator retains its declared head. Only its
            // parameters are compared structurally.
            Call(f, xs) | Instantiate(f, xs) if matches!(&**f, Global(..) | Specialized(..)) => {
                let args = xs.iter().map(|x| self.normal(x, inner)).collect();
                if matches!(&**t, Call(..)) {
                    f.call(args)
                } else {
                    f.instantiate(args)
                }
            }
            _ => t.map(&mut |x| self.normal(x, inner)),
        }
    }
}
fn pattern(p: &Pat, depth: usize, sub: &mut Subst) -> Pat {
    match p {
        Pat::Bind(n) => {
            let name = fresh(depth, sub.len());
            sub.insert(n.clone(), T::local(&name));
            Pat::Bind(name)
        }
        Pat::Record(tag, fs) => Pat::Record(
            tag.clone(),
            fs.iter()
                .map(|(k, p)| (k.clone(), pattern(p, depth, sub)))
                .collect(),
        ),
        _ => p.clone(),
    }
}
