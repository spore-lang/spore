//! A branch's own parameters and its parent's indices occupy different
//! telescopes. The declared injection is the only equation between them.
use super::*;

fn supplied(x: &Expr) -> bool {
    let (head, args) = data::split_args(x);
    !args.is_empty()
        || match &head.node {
            Term::Member(parent, _, ls) => !ls.is_empty() || supplied(parent),
            Term::Name(_, ls) => !ls.is_empty(),
            _ => false,
        }
}

impl Checker {
    /// An external subtype can be observed through a case just like that
    /// case's direct constructor. Keep the instantiated arguments on
    /// every such route, rejecting inconsistent views of one branch.
    pub(super) fn register_indices(&mut self, q: &str, target: &T) -> Result<()> {
        let mut todo = vec![target.clone()];
        let mut seen = BTreeSet::new();
        let mut entries = BTreeMap::new();
        while let Some(t) = todo.pop() {
            if !seen.insert(t.clone()) {
                continue;
            }
            let Some(n) = t.head() else { continue };
            let d = &self.world.defs[n];
            if d.item.kind == Kind::Case {
                let first = self.headers[&d.scope].generics.len();
                for (i, x) in t
                    .args()
                    .iter()
                    .skip(first)
                    .take(d.item.generics.len())
                    .enumerate()
                {
                    if let Some(y) = entries.insert(core::index_name(n, i), x.clone())
                        && !self.equal(&self.headers[q].env, x, &y)
                    {
                        return Err(self.world.defs[q].error(
                            "case_index",
                            "the same branch is inherited at conflicting indices",
                        ));
                    }
                }
            }
            todo.extend(self.parents(&t));
        }
        if !entries.is_empty() {
            self.report
                .image
                .case_indices
                .insert(q.into(), entries.into_iter().collect());
        }
        Ok(())
    }

    pub(super) fn case_view(
        &mut self,
        env: &mut Env,
        x: &Expr,
        q: &str,
        hint: Option<&T>,
        bindings: Option<&mut Vec<(String, Pat)>>,
    ) -> Result<T> {
        let pattern = bindings.is_some();
        if !self.rebuilding.contains(q) {
            self.layout(q)?;
        }
        let d = self.world.defs[q].clone();
        let h = self.header(q)?;
        let parent = self.header(&d.scope)?;
        let count = parent.generics.len();
        let (head, args) = data::split_args(x);
        let (root, levels) = match &head.node {
            Term::Member(obj, _, ls) => (Some(obj), ls),
            Term::Name(_, ls) => (None, ls),
            _ => return Err(error(x.span, "case_index", "expected a branch name")),
        };
        let mut sub = self.level_instance(env, q, levels, x.span)?;
        let explicit = if let Some(root) = root
            && supplied(root)
        {
            let root = self.type_term(env, root)?;
            Some(self.reduce(env, &root))
        } else {
            None
        };
        let hint = hint.filter(|ty| {
            ty.is(q)
                || ty.is(&d.scope)
                || ty
                    .head()
                    .is_some_and(|root| d.scope.starts_with(&format!("{root}.")))
        });
        // A pattern may refine a neutral index only through a fixed
        // injection. Writing List[Int].Item can never refine List[A].
        let fixed = if pattern {
            hint.or(explicit.as_ref())
        } else {
            explicit.as_ref().or(hint)
        };
        if let Some(ty) = fixed {
            sub.extend(self.member_subst(ty.head().unwrap(), ty));
        }
        let mut inherited = vec![];
        for (i, p) in parent.generics.iter().enumerate() {
            let a = fixed
                .and_then(|ty| ty.args().get(i))
                .filter(|t| !t.is("#levels"))
                .cloned()
                .or_else(|| {
                    env.locals
                        .values()
                        .find(|v| v.term == p.term())
                        .map(|v| v.term.clone())
                })
                .unwrap_or_else(|| self.unknown("index"));
            inherited.push(a);
        }
        sub.extend(bind(&parent.generics, &inherited));
        let own = sub_slots(&h.generics[count..], &sub);
        let actual = self.static_args(env, &own, args, x.span, false)?;
        let mut check = vec![];
        for (i, p) in own.iter().enumerate() {
            let value = if let Some(t) = hint
                .filter(|ty| ty.is(q))
                .and_then(|t| t.args().get(count + i))
            {
                t.clone()
            } else if pattern {
                self.unknown(core::name(&p.key))
            } else {
                actual[i].clone()
            };
            check.push(value);
        }
        let mut generic = inherited.clone();
        generic.extend(check.clone());
        let raw = self.nominal(q, generic, &sub);
        let owner = self
            .parents(&raw)
            .into_iter()
            .next()
            .unwrap_or_else(|| self.nominal(&d.scope, inherited.clone(), &sub));
        let mut solutions = Subst::new();
        if let Some(t) = fixed.filter(|ty| ty.is(&d.scope)) {
            self.constrain(env, &owner, t, &mut solutions, x.span)?;
        }
        if let Some(bindings) = bindings {
            let mut params = Subst::new();
            for (i, (p, v)) in own.iter().zip(&check).enumerate() {
                if let Meta(k) = &**v
                    && !solutions.contains_key(k)
                {
                    // An unconstrained branch parameter is existential.
                    // No source spelling is introduced by the pattern.
                    let key = self.key("#index");
                    let slot = Slot {
                        key,
                        ty: p.ty.sub(&params).solved(&solutions),
                        ..p.clone()
                    };
                    env.insert(&slot.key, &slot);
                    bindings.push((core::index_name(q, i), Pat::Bind(slot.key.clone())));
                    solutions.insert(k.clone(), slot.term());
                }
                params.insert(p.key.clone(), v.solved(&solutions));
            }
        }
        let owner = owner.solved(&solutions);
        let problem = || {
            error(
                x.span,
                "case_index",
                format!("'{q}' injects into {owner}, incompatible with this instance"),
            )
        };
        let mut values = vec![];
        for (i, current) in inherited.iter().enumerate() {
            let target = &owner.args()[i];
            let current = current.solved(&solutions);
            if current.open() && target.open() {
                return Err(error(
                    x.span,
                    "generic_arity",
                    "the family index needs an explicit argument",
                ));
            }
            if !current.open()
                && !self.equal(env, &current, target)
                && (!pattern || !self.assume_index(env, &current, target))
            {
                return Err(problem());
            }
            values.push(target.clone());
        }
        if let Some(applied) = &explicit
            && !self.equal(env, applied, &owner)
        {
            return Err(problem());
        }
        for (given, value) in actual.iter().zip(&check) {
            let v = value.solved(&solutions);
            if v.open() {
                return Err(error(
                    x.span,
                    "generic_arity",
                    "a branch argument is not determined by its injection",
                ));
            }
            if !given.open() && !self.equal(env, given, &v) {
                return Err(problem());
            }
            values.push(v);
        }
        let tag = self.nominal(q, values, &sub);
        if pattern && let Some(ty) = hint {
            let mut view = tag.clone();
            while view.head() != ty.head() {
                let Some(base) = self.parents(&view).into_iter().next() else {
                    break;
                };
                view = base;
            }
            if !self.assume_index(env, ty, &view) {
                return Err(problem());
            }
        }
        Ok(tag)
    }

    /// Only injective constructors decompose. A neutral family application
    /// supplies no equality between its inputs.
    fn assume_index(&self, env: &mut Env, subject: &T, actual: &T) -> bool {
        let x = self.reduce(env, subject);
        let y = self.reduce(env, actual);
        if self.equal(env, &x, &y) {
            return true;
        }
        match (&*x, &*y) {
            (Local(k), _) if !y.contains(k) => {
                env.facts.push((x, y));
                true
            }
            (Nominal(q, xs), Nominal(p, ys)) if q == p && xs.len() == ys.len() => {
                xs.iter().zip(ys).all(|(a, b)| self.assume_index(env, a, b))
            }
            (Record(t, fs), Record(u, gs)) if t == u && fs.len() == gs.len() => {
                fs.iter().all(|(n, a)| {
                    gs.iter()
                        .find(|(m, _)| m == n)
                        .is_some_and(|(_, b)| self.assume_index(env, a, b))
                })
            }
            _ => false,
        }
    }
}

impl Checker {
    /// A failed attempt at solving a neutral index does not establish
    /// disjointness. Coverage can discard only a rigid contradiction.
    pub(super) fn possible_case(&mut self, env: &Env, parent: &T, q: &str) -> Result<Option<T>> {
        self.layout(q)?;
        let count = self.headers[&self.world.defs[q].scope].generics.len();
        let h = self.header(q)?;
        let mut args = parent
            .args()
            .iter()
            .take(count)
            .cloned()
            .collect::<Vec<_>>();
        let mut hidden = vec![];
        for p in &h.generics[count..] {
            let key = self.key(core::name(&p.key));
            args.push(T::unknown(&key));
            hidden.push(key);
        }
        let tag = self.nominal(q, args, &self.member_subst(parent.head().unwrap(), parent));
        let Some(injection) = self.parents(&tag).into_iter().next() else {
            return Err(self.world.defs[q].error("case_index", "missing branch injection"));
        };
        let mut solutions = Subst::new();
        let _ = self.constrain(
            env,
            &injection,
            parent,
            &mut solutions,
            self.world.defs[q].span(),
        );
        for k in hidden {
            solutions.entry(k.clone()).or_insert_with(|| T::local(&k));
        }
        if self.disjoint(env, &injection.solved(&solutions), parent) {
            return Ok(None);
        }
        Ok(Some(tag.solved(&solutions)))
    }

    fn disjoint(&self, env: &Env, a: &T, b: &T) -> bool {
        let a = self.reduce(env, a);
        let b = self.reduce(env, b);
        match (&*a, &*b) {
            (Bool(_), Bool(_))
            | (Integer(_), Integer(_))
            | (Natural(_), Natural(_))
            | (Text(_), Text(_)) => a != b,
            (Nominal(x, xs), Nominal(y, ys)) => {
                x != y || xs.iter().zip(ys).any(|(p, q)| self.disjoint(env, p, q))
            }
            (Record(x, fs), Record(y, gs)) => {
                x.head() != y.head()
                    || fs.iter().any(|(k, v)| {
                        gs.iter()
                            .find(|(n, _)| n == k)
                            .is_some_and(|(_, u)| self.disjoint(env, v, u))
                    })
            }
            (Record(tag, _), Natural(n)) | (Natural(n), Record(tag, _)) => {
                tag.is("builtin.Nat.Succ") && *n == 0.into()
                    || tag.is("builtin.Nat.Zero") && *n != 0.into()
            }
            _ => false,
        }
    }
}
