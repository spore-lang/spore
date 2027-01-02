//! A branch's own parameters and its parent's indices occupy different
//! telescopes. The declared injection is the only equation between them.
use super::*;

pub(super) fn supplied(x: &Expr) -> bool {
    let (head, args) = data::split_args(x);
    !args.is_empty()
        || match &head.node {
            Term::Member(parent, _, ls) => !ls.is_empty() || supplied(parent),
            Term::Name(_, ls) => !ls.is_empty(),
            _ => false,
        }
}

fn view_key(index: &str, i: usize) -> String {
    format!("{index}:view:{i}")
}

// A declared default already has its resolved constructor identity.
// Open its indices at the use site without looking up any names there.
pub(super) enum CaseHead<'a> {
    Written(&'a Expr),
    Declared(Span),
}

impl Header {
    fn index_bounds<'a>(&'a self, p: &'a Slot) -> impl Iterator<Item = &'a T> {
        p.upper
            .then_some(&p.ty)
            .into_iter()
            .chain(self.env.other_bounds(&p.key).iter().map(|(_, t)| t))
    }
}

impl Checker {
    // Matching opens a branch's own indices without knowing the concrete
    // types. Pack their conversions with the same hidden, erasable payload.
    pub(super) fn indexed_record(
        &mut self,
        env: &Env,
        tag: &T,
        mut fields: Vec<(String, T)>,
        span: Span,
    ) -> Result<T> {
        let q = tag.head().unwrap();
        if let Some(bounds) = self.case_bounds.get(q) {
            let sub = self.member_subst_in(env, q, tag);
            for (key, actual, bound) in bounds.clone() {
                let witness = self.bound_witness(env, &actual.sub(&sub), &bound.sub(&sub), span)?;
                fields.push((key, witness));
            }
        }
        Ok(Record(tag.clone(), fields).into())
    }

    /// An external subtype can be observed through a case just like that
    /// case's direct constructor. Keep the instantiated arguments on
    /// every such route, rejecting inconsistent views of one branch.
    pub(super) fn register_indices(&mut self, q: &str, target: &T) -> Result<()> {
        let mut todo = vec![target.clone()];
        let mut seen = BTreeSet::new();
        let mut entries = BTreeMap::new();
        let mut views = vec![];
        while let Some(t) = todo.pop() {
            if !seen.insert(t.clone()) {
                continue;
            }
            let Some(n) = t.head() else { continue };
            let d = &self.world.defs[n];
            if d.item.kind == Kind::Case {
                let first = self.headers[&d.scope].generics.len();
                let h = &self.headers[n];
                let sub = self.member_subst(n, &t);
                for (i, (p, x)) in h.generics.iter().zip(t.args()).skip(first).enumerate() {
                    let index = core::index_name(n, i);
                    if let Some(y) = entries.insert(index.clone(), x.clone()) {
                        if !self.equal(&self.headers[q].env, x, &y) {
                            return Err(self.world.defs[q].error(
                                "case_index",
                                "the same branch is inherited at conflicting indices",
                            ));
                        }
                        continue;
                    }
                    for (j, bound) in h.index_bounds(p).enumerate() {
                        views.push((view_key(&index, j), x.clone(), bound.sub(&sub)));
                    }
                }
            }
            todo.extend(self.parents(&t));
        }
        if !views.is_empty() {
            self.case_bounds.insert(q.into(), views);
        }
        if !entries.is_empty() {
            self.image_mut()
                .case_indices
                .insert(q.into(), entries.into_iter().collect());
        }
        Ok(())
    }

    // Source patterns and generated case maps open the same telescope.
    pub(super) fn open_index(
        &mut self,
        env: &mut Env,
        index: String,
        p: &Slot,
        extra: Option<&Premises>,
        apply: impl Fn(&T) -> T,
        bindings: &mut Vec<(String, Pat)>,
    ) -> T {
        let slot = Slot {
            key: self.key("#index"),
            ty: apply(&p.ty),
            ..p.clone()
        };
        if slot.upper {
            bindings.push((view_key(&index, 0), Pat::Bind(slot.coercion_key())));
        }
        if let Some(extra) = extra {
            let mut bounds = vec![];
            for (j, (_, ty)) in extra.bounds.iter().enumerate() {
                let key = self.key("coerce");
                bindings.push((view_key(&index, j + 1), Pat::Bind(key.clone())));
                bounds.push((key, apply(ty)));
            }
            let universe = extra.universe.as_ref().map(apply);
            env.premises
                .insert(slot.key.clone(), Premises { universe, bounds });
        }
        env.insert(&slot.key, &slot);
        bindings.push((index, Pat::Bind(slot.key.clone())));
        slot.term()
    }

    // An injection may identify a hidden parameter with an outer type
    // variable. Its conversions are still local to the successful arm.
    fn refine_index(
        &mut self,
        env: &mut Env,
        index: &str,
        solution: &T,
        bounds: impl Iterator<Item = T>,
        bindings: &mut Vec<(String, Pat)>,
    ) {
        let Local(key) = &**solution else { return };
        for (j, ty) in bounds.enumerate() {
            if self.equal(env, solution, &ty) {
                continue;
            }
            let witness = if env.bounds.contains_key(key) {
                let name = self.key("coerce");
                let extra = env.premises.entry(key.clone()).or_default();
                extra.bounds.push((name.clone(), ty));
                name
            } else {
                env.bounds.insert(key.clone(), ty);
                format!("{key}#coerce")
            };
            bindings.push((view_key(index, j), Pat::Bind(witness)));
        }
    }

    pub(super) fn case_view(
        &mut self,
        env: &mut Env,
        x: &Expr,
        q: &str,
        hint: Option<&T>,
        bindings: Option<&mut Vec<(String, Pat)>>,
    ) -> Result<T> {
        self.open_case(env, CaseHead::Written(x), q, hint, bindings)?
            .ok_or_else(|| {
                error(
                    x.span,
                    "case_index",
                    format!("'{q}' cannot match this instance"),
                )
            })
    }

    // A fixed default pattern can be used at a narrower instance than
    // its declaration. Only a rigid clash makes that test always fail.
    pub(super) fn open_case(
        &mut self,
        env: &mut Env,
        head: CaseHead<'_>,
        q: &str,
        hint: Option<&T>,
        bindings: Option<&mut Vec<(String, Pat)>>,
    ) -> Result<Option<T>> {
        let pattern = bindings.is_some();
        if !self.rebuilding.contains(q) {
            self.layout(q)?;
        }
        let d = self.world.defs[q].clone();
        let h = self.header(q)?;
        let parent = self.header(&d.scope)?;
        let count = parent.generics.len();
        let (root, levels, args, span) = match head {
            CaseHead::Written(x) => {
                let (base, args) = data::split_args(x);
                let (root, levels) = match &base.node {
                    Term::Member(obj, _, ls) => (Some(obj), ls),
                    Term::Name(_, ls) => (None, ls),
                    _ => return Err(error(x.span, "case_index", "expected a branch name")),
                };
                (root, levels.as_slice(), args, x.span)
            }
            CaseHead::Declared(span) => (None, &[][..], &[][..], span),
        };
        let mut sub = self.level_instance(env, q, levels, span)?;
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
        let own = self.sub_level_slots(&h.generics[count..], &sub);
        let actual = self.static_args(env, &own, args, span, false)?;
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
            self.constrain(env, &owner, t, &mut solutions, span)?;
        }
        if let Some(bindings) = bindings {
            let mut params = Subst::new();
            for (i, (p, v)) in h.generics[count..].iter().zip(&check).enumerate() {
                if let Meta(k) = &**v {
                    let index = core::index_name(q, i);
                    let apply = |ty: &T| ty.sub(&sub).sub(&params).solved(&solutions);
                    if let Some(solution) = solutions.get(k) {
                        self.refine_index(
                            env,
                            &index,
                            solution,
                            h.index_bounds(p).map(apply),
                            bindings,
                        );
                    } else {
                        let value = self.open_index(
                            env,
                            index,
                            p,
                            h.env.premises.get(&p.key),
                            apply,
                            bindings,
                        );
                        solutions.insert(k.clone(), value);
                    }
                }
                params.insert(p.key.clone(), v.solved(&solutions));
            }
        }
        let owner = owner.solved(&solutions);
        let problem = || {
            error(
                span,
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
                    span,
                    "generic_arity",
                    "the family index needs an explicit argument",
                ));
            }
            if matches!(head, CaseHead::Written(_))
                && !current.open()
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
                    span,
                    "generic_arity",
                    "a branch argument is not determined by its injection",
                ));
            }
            if !given.open() && !self.equal(env, given, &v) {
                return Err(problem());
            }
            values.push(v);
        }
        // An unapplied pattern eliminates a value whose constructor
        // already discharged these obligations.
        if let CaseHead::Written(x) = head
            && (!pattern || !args.is_empty())
        {
            self.check_premises(env, &h, count, &values, &sub, x)?;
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
                if matches!(head, CaseHead::Written(_)) {
                    return Err(problem());
                }
                if self.disjoint(env, ty, &view) {
                    return Ok(None);
                }
                // A neutral index keeps the declared test. The tag is
                // known on success, its index function need not be injective.
            }
        }
        Ok(Some(tag))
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
            (Record(t, fs), Record(u, gs)) if self.equal(env, t, u) => {
                let left: Vec<_> = fs.iter().filter(|(k, _)| !core::is_index(k)).collect();
                let right: Vec<_> = gs.iter().filter(|(k, _)| !core::is_index(k)).collect();
                left.len() == right.len()
                    && left.into_iter().all(|(n, a)| {
                        right
                            .iter()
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
            | (Rational(_), Rational(_))
            | (Scalar(_), Scalar(_))
            | (MachineInt(_), MachineInt(_))
            | (Float(_), Float(_))
            | (Natural(_), Natural(_))
            | (ByteArray(_), ByteArray(_))
            | (Text(_), Text(_)) => a != b,
            (Nominal(x, xs), Nominal(y, ys)) => {
                x != y || xs.iter().zip(ys).any(|(p, q)| self.disjoint(env, p, q))
            }
            (Record(x, fs), Record(y, gs)) => {
                x.head() != y.head()
                    || fs.iter().filter(|(k, _)| !core::is_index(k)).any(|(k, v)| {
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
