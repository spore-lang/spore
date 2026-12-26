//! Validate strict positivity of stored recursive data. Function domains
//! are forbidden even under another domain. Declared covariance is a
//! separate question and cannot certify this property.
use super::*;

#[derive(Default)]
struct Uses {
    // An occurrence in a function input remains negative along the
    // entire path to the enclosing recursive family.
    families: BTreeMap<String, bool>,
    negative_parameters: BTreeSet<String>,
}

impl Uses {
    fn walk(&mut self, c: &Checker, t: &T, forbidden: bool, unsafe_slots: &BTreeSet<String>) {
        let t = c.whnf(t);
        match &*t {
            Local(key) if forbidden => {
                self.negative_parameters.insert(key.clone());
            }
            Pi(params, _, out) | Forall(params, out) => {
                for p in params {
                    self.walk(c, &p.ty, true, unsafe_slots);
                }
                self.walk(c, out, forbidden, unsafe_slots);
            }
            Sigma(slots) => {
                for p in slots {
                    self.walk(c, &p.ty, forbidden, unsafe_slots);
                }
            }
            Nominal(q, args) => {
                self.families
                    .entry(q.clone())
                    .and_modify(|b| *b |= forbidden)
                    .or_insert(forbidden);
                for (i, arg) in args.iter().enumerate() {
                    let unsafe_arg = q == "builtin.Ref"
                        || c.headers
                            .get(q)
                            .and_then(|h| h.generics.get(i))
                            .is_some_and(|p| unsafe_slots.contains(&p.key));
                    self.walk(c, arg, forbidden || unsafe_arg, unsafe_slots);
                }
            }
            // A stuck type-level function does not supply a positivity
            // guarantee for its argument.
            Call(_, args) | Instantiate(_, args) => {
                for arg in args {
                    self.walk(c, arg, true, unsafe_slots);
                }
            }
            _ => {}
        }
    }
}

impl Checker {
    pub(super) fn check_positivity(&mut self) -> Result<()> {
        let mut shapes = BTreeMap::<String, Vec<T>>::new();
        for q in self.bases.keys().cloned().collect::<Vec<_>>() {
            let fields = self.in_scope(&q, |c| -> Result<Vec<T>> {
                let h = &c.headers[&q];
                let env = h.env.clone();
                let self_ty = T::from(Nominal(
                    q.clone(),
                    h.generics.iter().map(Slot::term).collect(),
                ));
                let mut fields = c.parents(&self_ty);
                for k in c.world.children_of(&q).cloned().collect::<Vec<_>>() {
                    if c.world.defs[&k].item.kind == Kind::Field {
                        fields.push(c.member_type(&env, &k, &self_ty, &T::local("#receiver"))?);
                    }
                }
                if let Some(cases) = c.world.branches.get(&q) {
                    for case in cases {
                        let args = self_ty.args().to_vec();
                        fields.push(Nominal(case.clone(), args).into());
                    }
                }
                Ok(fields)
            })?;
            shapes.insert(q, fields);
        }
        // Propagate through nested families and mutual recursion before
        // deciding whether a cycle visits any negative edge.
        let mut unsafe_slots = BTreeSet::new();
        let edges = loop {
            let before = unsafe_slots.len();
            let mut edges = BTreeMap::new();
            for (q, fields) in &shapes {
                let uses = self.in_scope(q, |c| {
                    let mut uses = Uses::default();
                    for ty in fields {
                        uses.walk(c, ty, false, &unsafe_slots);
                    }
                    uses
                });
                unsafe_slots.extend(uses.negative_parameters);
                edges.insert(q.clone(), uses.families);
            }
            if before == unsafe_slots.len() {
                break edges;
            }
        };
        for (q, targets) in &edges {
            let mut pending: Vec<_> = targets
                .iter()
                .filter_map(|(name, b)| b.then_some(name))
                .collect();
            let mut seen = BTreeSet::new();
            while let Some(name) = pending.pop() {
                if name == q {
                    return Err(self.world.defs[q].error(
                        "negative_recursion",
                        format!("'{q}' occurs in a non-positive position in recursive data"),
                    ));
                }
                if seen.insert(name)
                    && let Some(next) = edges.get(name)
                {
                    pending.extend(next.keys());
                }
            }
        }
        Ok(())
    }
}
