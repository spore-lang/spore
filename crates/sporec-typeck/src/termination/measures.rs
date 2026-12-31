//! Explicit measures are checked in the definition's own telescope. At
//! each recursive call compare the same expressions after substitution
//! and branch refinement. An unknown comparison is never a certificate.
use super::*;
use num_bigint::BigInt;

#[derive(Default, Clone)]
pub(super) struct Facts(Vec<(T, T)>);

impl Facts {
    fn rewrite(&self, t: &T) -> T {
        fn replace(t: &T, from: &T, to: &T) -> T {
            if t == from {
                return to.clone();
            }
            t.map(&mut |x| replace(x, from, to))
        }
        self.0
            .iter()
            .fold(t.clone(), |t, (from, to)| replace(&t, from, to))
    }

    pub(super) fn bind(&mut self, k: &str, x: &T) {
        if k != "_" && !matches!(&**x, Argument { execute: true, .. }) {
            self.0.push((T::local(k), self.rewrite(x)));
        }
    }

    pub(super) fn refine(&mut self, c: &Checker, x: &T, pat: &Pat) {
        // Match only stable variables and projections. Two executions
        // of the same effectful expression need not have the same result.
        let subject = self.rewrite(x);
        let mut head = &subject;
        while let Select(v, _) = &**head {
            head = v;
        }
        if !matches!(&**head, Local(_)) {
            return;
        }
        if let Some(value) = rebuild(c, &subject, pat) {
            self.0.push((subject, value));
        }
    }
}

fn rebuild(c: &Checker, subject: &T, pat: &Pat) -> Option<T> {
    Some(match pat {
        Pat::Bind(k) => T::local(k),
        Pat::Bool(v) => Bool(*v).into(),
        Pat::Integer(n) => Integer(n.clone()).into(),
        Pat::MachineInt(m) => MachineInt(*m).into(),
        Pat::Record(tag, fields) => {
            if fields.iter().any(|(k, _)| core::is_index(k)) {
                return None;
            }
            let ty = T::named(tag);
            if c.world.branches.contains_key(tag) {
                return None;
            }
            // Omission ('...') is not an equality between hidden values.
            // Rebuild every independent field from its original projection.
            let names = if tag == "#tuple" {
                fields.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()
            } else {
                c.fields(&ty).into_iter().map(|(k, _, _)| k).collect()
            };
            let parts = names
                .into_iter()
                .map(|k| {
                    let v = subject.select(&k);
                    let value = fields
                        .iter()
                        .find(|(n, _)| n == &k)
                        .and_then(|(_, p)| rebuild(c, &v, p));
                    (k, value.unwrap_or(v))
                })
                .collect();
            Record(ty, parts).into()
        }
        _ => return None,
    })
}

#[derive(Default)]
struct Sum {
    constant: BigInt,
    terms: BTreeMap<T, usize>,
}

impl Sum {
    fn collect(c: &Checker, scope: &str, t: &T) -> Option<Self> {
        let mut sum = Self::default();
        let mut pending = vec![t.clone()];
        // The checker may still be validating the function that computes
        // a measure. An expanding or cyclic obligation proves nothing.
        let mut allowance = 4096usize;
        while let Some(t) = pending.pop() {
            allowance = allowance.checked_sub(1)?;
            if let Call(f, args) = &*t
                && matches!(&**f,Global(q, _) if q=="builtin.Nat.plus")
                && let [a, b] = args.as_slice()
            {
                pending.extend([a.clone(), b.clone()]);
                continue;
            }
            let t = if matches!(&*t, Record(..)) {
                t
            } else {
                c.whnf_in(scope, &t, &Subst::new())
            };
            match &*t {
                Natural(n) => sum.constant += n,
                Record(tag, _) if tag.is("builtin.Nat.Zero") => {}
                Record(tag, fields)
                    if tag.is("builtin.Nat.Succ")
                        && let Some((_, previous)) = fields.first() =>
                {
                    sum.constant += 1;
                    pending.push(previous.clone());
                }
                _ => *sum.terms.entry(t).or_default() += 1,
            }
        }
        Some(sum)
    }
    fn compare(c: &Checker, scope: &str, old: &T, new: &T) -> Option<Change> {
        let before = Self::collect(c, scope, old)?;
        let after = Self::collect(c, scope, new)?;
        // Every remaining summand is a natural number. A non-increase
        // in an earlier component suffices for lexicographic descent.
        if after
            .terms
            .iter()
            .any(|(t, n)| before.terms.get(t).is_none_or(|m| m < n))
        {
            return None;
        }
        match before.constant.cmp(&after.constant) {
            std::cmp::Ordering::Greater => Some(Change::Smaller),
            std::cmp::Ordering::Equal => Some(Change::Same),
            _ => None,
        }
    }
}

impl Checker {
    pub(super) fn check_measures(&mut self) -> Result<()> {
        let keys = self
            .report
            .image
            .definitions
            .keys()
            .filter(|q| self.world.defs[*q].item.decreases.is_some())
            .cloned()
            .collect::<Vec<_>>();
        if keys.is_empty() {
            return Ok(());
        }
        let mut refs = BTreeMap::new();
        for (q, d) in &self.report.image.definitions {
            flow::references(&d.body, refs.entry(q.clone()).or_default());
        }
        for q in keys {
            let d = self.world.defs[&q].clone();
            let m = d.item.decreases.as_ref().unwrap();
            let parts = if let Term::Tuple(xs) = &m.node {
                xs.as_slice()
            } else {
                std::slice::from_ref(m)
            };
            let env = self.headers[&q].env.logic();
            let invalid = || {
                error(
                    m.span,
                    "invalid_decreases",
                    "expected an independent, pure natural-number measure",
                )
                .at(d.file)
            };
            if parts.is_empty() {
                return Err(invalid());
            }
            let mut terms = vec![];
            for part in parts {
                let v = self
                    .in_scope(&d.scope, |c| c.infer(&env, part, Some(&T::builtin("Nat"))))
                    .map_err(|_| invalid())?;
                let mut names = BTreeSet::new();
                flow::references(&v.term, &mut names);
                let deps = flow::dependencies(&refs, names.into_iter());
                if !v.flow.is_pure()
                    || v.term.open()
                    || deps.contains(&q)
                    || !deps.is_disjoint(&self.report.image.assumptions)
                {
                    return Err(invalid());
                }
                terms.push(v.term);
            }
            self.measures.insert(q, terms);
        }
        Ok(())
    }

    pub(super) fn compare_measures(
        &self,
        caller: &str,
        f: &T,
        args: &[T],
        facts: &Facts,
        pairs: &mut Changes,
    ) {
        let Some(before) = self.measures.get(caller) else {
            return;
        };
        let (head, generic) = match &**f {
            Instantiate(root, xs) if self.direct_name(f).is_none() => (root, xs.as_slice()),
            _ => (f, &[][..]),
        };
        let (name, receiver) = match &**head {
            Call(root, rs) if let [r] = rs.as_slice() => (self.direct_name(root), Some(r)),
            _ => (self.direct_name(head), None),
        };
        let Some(name) = name else { return };
        let Some(after) = self.measures.get(name) else {
            return;
        };
        let h = &self.headers[name];
        if h.params.len() != args.len() || h.generics.len() > generic.len() {
            return;
        }
        let mut sub = bind(&h.params, args);
        sub.extend(bind(&h.generics, generic));
        if self.world.defs[name].item.kind == Kind::Method {
            let Some(r) = receiver else { return };
            sub.insert(
                h.env
                    .receiver
                    .as_ref()
                    .unwrap()
                    .term
                    .head()
                    .unwrap()
                    .to_owned(),
                r.clone(),
            );
        } else if receiver.is_some() {
            return;
        }
        let scope = &self.world.defs[caller].scope;
        for (i, (a, b)) in before.iter().zip(after).enumerate() {
            let index = Parameter::Measure(i);
            if let Some(change) =
                Sum::compare(self, scope, &facts.rewrite(a), &facts.rewrite(&b.sub(&sub)))
            {
                pairs.insert((index, index), change);
            }
        }
    }
}
