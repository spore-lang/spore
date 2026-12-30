//! Level expressions are maxima of constants and shifted variables. Keep
//! omitted heights fresh at each reference. An inferred type argument is
//! subject to exactly the same equations as one written by the caller.
use super::*;
use ast::Level;
use num_bigint::BigUint;

impl Height {
    pub(super) fn flexible(&self) -> bool {
        self.1.keys().any(|k| k.starts_with('?'))
    }
    fn minus(&self, offset: &BigUint) -> Option<Self> {
        if &self.0 < offset || self.1.values().any(|n| n < offset) {
            return None;
        }
        Some(Height(
            &self.0 - offset,
            self.1
                .iter()
                .map(|(k, i)| (k.clone(), i - offset))
                .collect(),
        ))
    }
    fn hole(&self) -> Option<(&str, &BigUint)> {
        let (k, n) = self.1.first_key_value()?;
        (self.1.len() == 1 && k.starts_with('?') && self.0 == *n).then_some((k, n))
    }
}

impl Checker {
    pub(super) fn fresh_level(&mut self) -> Height {
        Height::variable(&format!("?{}", self.key("level")))
    }

    pub(super) fn resolve_levels(&self, t: &T) -> T {
        if self.level_solutions.is_empty() || !t.any(&|f| matches!(f,Universe(h) if h.flexible())) {
            return t.clone();
        }
        let mut cur = t.clone();
        for _ in 0..self.level_solutions.len() {
            let next = cur.sub(&self.level_solutions);
            if next == cur {
                break;
            }
            cur = next;
        }
        cur
    }
    pub(super) fn sub_level_slots(&self, slots: &[Slot], sub: &Subst) -> Vec<Slot> {
        slots
            .iter()
            .map(|p| Slot {
                ty: self.resolve_levels(&p.ty).sub(sub),
                ..p.clone()
            })
            .collect()
    }
    pub(super) fn resolve_height(&self, h: &Height) -> Height {
        if !h.flexible() {
            return h.clone();
        }
        let t = self.resolve_levels(&Universe(h.clone()).into());
        let Universe(h) = &*t else { unreachable!() };
        h.clone()
    }

    pub(super) fn equate_levels(&mut self, l: &Height, r: &Height, span: Span) -> Result<()> {
        let l = self.resolve_height(l);
        let r = self.resolve_height(r);
        if l == r {
            return Ok(());
        }
        let hole_id = |k: &str| {
            k.strip_prefix('?')
                .and_then(|rest| rest.split('#').next())
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(0)
        };
        let pair = match (l.hole(), r.hole()) {
            (Some((lk, _)), Some((rk, _))) if hole_id(rk) > hole_id(lk) => [(&r, &l), (&l, &r)],
            _ => [(&l, &r), (&r, &l)],
        };
        for (a, b) in pair {
            if let Some((k, n)) = a.hole()
                && !b.1.contains_key(k)
                && let Some(u) = b.minus(n)
            {
                self.level_solutions
                    .insert(k.to_owned(), Universe(u).into());
                return Ok(());
            }
            // max(x, y, ...) = 0 determines every operand individually.
            if b.small() && a.0 == BigUint::ZERO && a.1.keys().all(|k| k.starts_with('?')) {
                for k in a.1.keys() {
                    self.level_solutions.insert(k.clone(), T::universe(0));
                }
                return Ok(());
            }
        }
        Err(error(
            span,
            "universe_mismatch",
            format!(
                "expected {}, found {}",
                T::from(Universe(r)),
                T::from(Universe(l))
            ),
        ))
    }

    pub(super) fn level_instance(
        &mut self,
        env: &Env,
        q: &str,
        levels: &[Level],
        span: Span,
    ) -> Result<Subst> {
        let header = self.header(q)?;
        let names = self.level_parameters(q, &header);
        self.instantiate_levels(env, names, levels, span)
    }

    pub(super) fn level_parameters(&self, q: &str, header: &Header) -> Vec<String> {
        let mut names = self.world.defs[q].item.levels.clone();
        for p in header.generics.iter().chain(&header.params) {
            if let Some(extra) = header.env.premises.get(&p.key) {
                if let Some(kind) = &extra.universe {
                    self.input_levels(kind, &mut names);
                }
                for (_, ty) in &extra.bounds {
                    self.input_levels(ty, &mut names);
                }
            }
            self.input_levels(&p.ty, &mut names);
        }
        if self.world.defs[q].item.kind == Kind::Static
            && let Some(ty) = &header.result
        {
            self.binder_levels(ty, &mut names);
        }
        names
    }

    fn input_levels(&self, ty: &T, names: &mut Vec<String>) {
        flexible_names(&self.resolve_levels(&ty.solved(&self.input_kinds)), names);
    }

    // A first-class signature exposes its input groups, not arbitrary
    // unresolved levels from the result or the initializer.
    fn binder_levels(&self, ty: &T, names: &mut Vec<String>) {
        let mut group = ty;
        while let Pi(ps, _, rest) | Forall(ps, rest) = &**group {
            for p in ps {
                self.input_levels(&p.ty, names);
            }
            group = rest;
        }
    }

    pub(super) fn local_binder_levels(
        &mut self,
        env: &Env,
        v: &mut Value,
        names: &mut Vec<String>,
    ) {
        let mut inferred = vec![];
        self.binder_levels(&v.ty, &mut inferred);
        if inferred.is_empty() {
            return;
        }
        // An alias of a captured monomorphic argument cannot abstract
        // over the level already shared with the enclosing function.
        let mut outer = vec![];
        for value in env
            .locals
            .values()
            .chain(env.shadowed.values())
            .chain(&env.receiver)
        {
            self.input_levels(&value.ty, &mut outer);
        }
        let mut sub = Subst::new();
        for level in inferred {
            if !outer.contains(&level) {
                let name = self.key("level");
                sub.insert(level, Universe(Height::variable(&name)).into());
                names.push(name);
            }
        }
        v.ty = self.resolve_levels(&v.ty).sub(&sub);
        v.term = self.resolve_levels(&v.term).sub(&sub);
    }

    pub(super) fn instantiate_levels(
        &mut self,
        env: &Env,
        names: Vec<String>,
        levels: &[Level],
        span: Span,
    ) -> Result<Subst> {
        if !levels.is_empty() && names.len() != levels.len() {
            return Err(error(
                span,
                "level_arity",
                format!(
                    "expected {} level arguments, found {}",
                    names.len(),
                    levels.len()
                ),
            ));
        }
        let mut result = Subst::new();
        for (i, n) in names.into_iter().enumerate() {
            let h = match levels.get(i) {
                None => self.fresh_level(),
                Some(l) => self.level(env, l, span)?,
            };
            result.insert(n, Universe(h).into());
        }
        Ok(result)
    }

    pub(super) fn level(&mut self, env: &Env, l: &Level, span: Span) -> Result<Height> {
        let offset = |n: &str| {
            n.parse().map_err(|_| {
                error(
                    span,
                    "invalid_level",
                    "expected a natural-number level offset",
                )
            })
        };
        Ok(match l {
            Level::Number(n) => Height(offset(n)?, BTreeMap::new()),
            Level::Var(n) if n == "_" => self.fresh_level(),
            Level::Var(n) => env
                .levels
                .get(n)
                .cloned()
                .ok_or_else(|| error(span, "unknown_level", format!("unbound level '{n}'")))?,
            Level::Add(l, n) => self.level(env, l, span)?.shift(&offset(n)?),
            Level::Join(xs) => {
                let mut h = Height::default();
                for l in xs {
                    h = h.join(self.level(env, l, span)?);
                }
                h
            }
        })
    }
}

impl Checker {
    fn level_names(&self, q: &str) -> Vec<String> {
        let mut levels = vec![];
        if let Some(d) = self.world.defs.get(q)
            && !q.starts_with("builtin.")
        {
            if d.item.kind == Kind::Case {
                levels = self.level_names(&d.scope);
            }
            levels.extend(d.item.levels.iter().cloned());
        }
        levels
    }
    pub(super) fn nominal(&self, q: &str, mut args: Vec<T>, sub: &Subst) -> T {
        let levels = self
            .level_names(q)
            .into_iter()
            .map(|k| {
                sub.get(&k)
                    .map(|v| self.resolve_levels(v))
                    .unwrap_or_else(|| Universe(Height::variable(&k)).into())
            })
            .collect::<Vec<_>>();
        if !levels.is_empty() {
            args.push(Nominal("#levels".into(), levels).into());
        }
        Nominal(q.to_owned(), args).into()
    }
    pub(super) fn member_subst(&self, owner: &str, view: &T) -> Subst {
        let Some(h) = self.headers.get(owner) else {
            return Subst::new();
        };
        let mut sub = bind(&h.generics, view.args());
        if let Some(ls) = view.args().last().filter(|t| t.is("#levels")) {
            sub.extend(
                self.level_names(owner)
                    .into_iter()
                    .zip(ls.args().iter().cloned()),
            );
        }
        sub
    }
    pub(super) fn member_subst_in(&self, env: &Env, owner: &str, view: &T) -> Subst {
        let mut sub = self.member_subst(owner, view);
        let Some(h) = self.headers.get(owner) else {
            return sub;
        };
        let has_flex = self
            .level_parameters(owner, h)
            .iter()
            .any(|k| k.starts_with('?') && !sub.contains_key(k));
        if !has_flex {
            return sub;
        }
        for (p, arg) in h.generics.iter().zip(view.args()) {
            if arg.is("#levels") {
                break;
            }
            if arg.open() {
                continue;
            }
            if p.upper {
                if let Some(kind) = h
                    .env
                    .premises
                    .get(&p.key)
                    .and_then(|extra| extra.universe.as_ref())
                {
                    let kind = self.resolve_levels(kind).sub(&sub);
                    if let Universe(level) = &*kind {
                        self.match_height(level, &self.height(env, arg), &mut sub);
                    }
                }
                let pat = self
                    .resolve_levels(&p.ty.solved(&self.input_kinds))
                    .sub(&sub);
                if pat.any(&|f| matches!(f, Universe(u) if u.flexible())) {
                    self.match_bound_levels(env, &pat, arg, &mut sub);
                }
                for (_, bound) in h.env.other_bounds(&p.key) {
                    let pat = self.resolve_levels(bound).sub(&sub);
                    if pat.any(&|f| matches!(f, Universe(u) if u.flexible())) {
                        self.match_bound_levels(env, &pat, arg, &mut sub);
                    }
                }
            } else {
                let pat = self
                    .resolve_levels(&p.ty.solved(&self.input_kinds))
                    .sub(&sub);
                let pat = self.reduce(env, &pat);
                if let Universe(level) = &*pat {
                    self.match_height(level, &self.height(env, arg), &mut sub);
                } else if let Lambda(ps, body) = &**arg
                    && let Pi(xs, _, r) | Forall(xs, r) = &*pat
                    && xs.len() == ps.len()
                {
                    let mut under = env.clone();
                    let mut names = Subst::new();
                    for (x, param) in xs.iter().zip(ps) {
                        self.match_type_levels(&under, &x.ty.sub(&names), &param.ty, &mut sub);
                        if x.key != "_" {
                            names.insert(x.key.clone(), param.term());
                        }
                        under.insert(&param.key, param);
                    }
                    let expected = r.sub(&names).sub(&sub);
                    if let Universe(level) = &*self.reduce(&under, &expected) {
                        self.match_height(level, &self.height(&under, body), &mut sub);
                    } else if let Some(actual) = self.neutral_type(&under, body) {
                        self.match_type_levels(&under, &expected, &actual, &mut sub);
                    }
                } else if let Some(actual) = self.neutral_type(env, arg) {
                    self.match_type_levels(env, &pat, &actual, &mut sub);
                }
            }
        }
        sub
    }
    fn match_height(&self, pat: &Height, actual: &Height, sub: &mut Subst) {
        let pat = self.resolve_height(pat);
        let actual = self.resolve_height(actual);
        if let Some((k, offset)) = pat.hole()
            && !actual.1.contains_key(k)
            && let Some(u) = actual.minus(offset)
        {
            sub.entry(k.to_owned())
                .or_insert_with(|| Universe(u).into());
        } else if actual.small()
            && pat.0 == BigUint::ZERO
            && pat.1.keys().all(|k| k.starts_with('?'))
        {
            for k in pat.1.keys() {
                sub.entry(k.clone()).or_insert_with(|| T::universe(0));
            }
        }
    }
    fn match_type_levels(&self, env: &Env, pat: &T, actual: &T, sub: &mut Subst) {
        if pat == actual || !pat.any(&|f| matches!(f, Universe(h) if h.flexible())) {
            return;
        }
        let left = self.reduce(env, pat);
        let right = self.reduce(env, actual);
        match (&*left, &*right) {
            (Universe(l), Universe(r)) if l.flexible() => self.match_height(l, r, sub),
            (Nominal(q, xs), Nominal(p, ys)) if q == p && xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys) {
                    self.match_type_levels(env, x, y, sub);
                }
            }
            (Pi(xs, _, a), Pi(ys, _, b))
            | (Forall(xs, a), Forall(ys, b))
            | (Lambda(xs, a), Lambda(ys, b))
                if xs.len() == ys.len() =>
            {
                let mut names = Subst::new();
                for (x, y) in xs.iter().zip(ys) {
                    self.match_type_levels(env, &x.ty.sub(&names), &y.ty, sub);
                    if x.key != "_" {
                        names.insert(x.key.clone(), y.term());
                    }
                }
                self.match_type_levels(env, &a.sub(&names), b, sub);
            }
            (Sigma(xs), Sigma(ys)) if xs.len() == ys.len() => {
                let mut names = Subst::new();
                for (x, y) in xs.iter().zip(ys) {
                    self.match_type_levels(env, &x.ty.sub(&names), &y.ty, sub);
                    if x.key != "_" {
                        names.insert(x.key.clone(), y.term());
                    }
                }
            }
            _ => {}
        }
    }
    fn match_bound_levels(&self, env: &Env, bound: &T, actual: &T, sub: &mut Subst) {
        let mut todo = vec![self.reduce(env, actual)];
        let mut seen = BTreeSet::new();
        while let Some(ty) = todo.pop() {
            if !seen.insert(ty.clone()) {
                continue;
            }
            if ty.head() == bound.head() {
                self.match_type_levels(env, bound, &ty, sub);
                return;
            }
            if let Local(key) = &*ty {
                if let Some(upper) = env.bounds.get(key) {
                    todo.push(upper.clone());
                }
                for (_, other) in env.other_bounds(key) {
                    todo.push(other.clone());
                }
            } else {
                todo.extend(self.parents(&ty));
            }
        }
    }
    pub(super) fn generic_view(&self, q: &str, ps: &[Slot]) -> T {
        self.nominal(q, ps.iter().map(Slot::term).collect(), &Subst::new())
    }
}

impl Checker {
    fn neutral_signature(&self, env: &Env, name: &str, owner: Option<&T>, args: &[T]) -> Option<T> {
        let decl = self.world.defs.get(name)?;
        let kind = decl.item.kind;
        let header = self.headers.get(name)?;
        let mut ty = self
            .report
            .image
            .definitions
            .get(name)
            .map(|def| def.ty.clone())
            .or_else(|| header.ty(world::callable(kind)))?;
        let mut sub = owner
            .map(|view| self.member_subst_in(env, &decl.scope, view))
            .unwrap_or_default();
        if world::instance(kind) {
            // Bound members take their receiver before the source arguments.
            // A default value has already discarded that binder.
            if kind != Kind::Field {
                ty = header.with_receiver(ty);
            }
            if let [complete] = args {
                sub.insert(format!("{}#Self", decl.scope), complete.clone());
            }
        } else if !args.is_empty() {
            let keys = self.level_parameters(name, header);
            sub.extend(keys.into_iter().zip(args.iter().cloned()));
        }
        Some(self.resolve_levels(&ty).sub(&sub))
    }

    /// Read back the classifier of a neutral index without re-running a
    /// source-level expression. In particular F(x) has F's codomain level.
    pub(super) fn neutral_type(&self, env: &Env, t: &T) -> Option<T> {
        match &**t {
            Local(n) => env
                .locals
                .values()
                .chain(env.shadowed.values())
                .chain(env.receiver.iter())
                .find(|v| v.term.head() == Some(n))
                .map(|v| v.ty.solved(&self.input_kinds)),
            Global(n, levels) => self.neutral_signature(env, n, None, levels),
            Specialized(n, args, _) => {
                let (owner, rest) = args.split_first()?;
                self.neutral_signature(env, n, Some(owner), rest)
            }
            Select(v, core::Projection { name: k, .. }) => {
                let owner = self.reduce(env, &self.neutral_type(env, v)?);
                if let Sigma(fields) = &*owner {
                    return v.tuple_field_type(fields, k.parse().ok()?);
                }
                let (q, view) = self.lookup_member(&owner, k)?;
                let mut sub = self.member_subst_in(env, world::outer(&q), &view);
                sub.insert(format!("{}#self", world::outer(&q)), v.clone());
                sub.insert(format!("{}#Self", world::outer(&q)), owner.clone());
                let ty = self
                    .headers
                    .get(&q)?
                    .ty(self.world.defs[&q].item.kind == Kind::Method)?;
                Some(self.resolve_levels(&ty).sub(&sub))
            }
            Call(f, args) | Instantiate(f, args) => {
                let target = self.reduce(env, &self.neutral_type(env, f)?);
                match &*target {
                    Pi(xs, _, r) | Forall(xs, r) => Some(r.sub(&bind(xs, args))),
                    _ => None,
                }
            }
            AtLevels(x, levels) => self.neutral_type(env, x).map(|t| t.sub(levels)),
            Argument { value, .. } | Block(value) => self.neutral_type(env, value),
            Bool(_) => Some(T::builtin("Bool")),
            Integer(_) => Some(T::builtin("Int")),
            Rational(_) => Some(T::builtin("Rat")),
            Scalar(_) => Some(T::builtin("Scalar")),
            MachineInt(m) => Some(T::named(m.ty_name())),
            Float(f) => Some(T::named(f.ty_name())),
            Natural(_) => Some(T::builtin("Nat")),
            Text(_) => Some(T::builtin("Str")),
            Unit => Some(T::builtin("Unit")),
            Record(h, _) => Some(h.clone()),
            _ => None,
        }
    }
    pub(super) fn height(&self, env: &Env, t: &T) -> Height {
        self.resolve_height(&self.height_in(env, t, &mut BTreeSet::new()))
    }

    fn height_in(&self, env: &Env, t: &T, seen: &mut BTreeSet<String>) -> Height {
        let ty = self.reduce(env, t);
        match &*ty {
            Universe(h) => h.clone().shift(&1u32.into()),
            Nominal(q, args) if q == core::SUBTYPE => {
                args.iter().fold(Height::default(), |h, arg| {
                    h.join(self.height_in(env, arg, seen))
                })
            }
            Pi(xs, ..) | Forall(xs, _) | Sigma(xs) => {
                let mut scope = env.clone();
                let mut h = Height::default();
                for p in xs {
                    h = h.join(self.height_in(&scope, &p.ty, seen));
                    scope.insert(&p.key, p);
                }
                if let Pi(_, _, b) | Forall(_, b) = &*ty {
                    h = h.join(self.height_in(&scope, b, seen));
                }
                h
            }
            Nominal(q, args) if seen.insert(q.clone()) => {
                let mut h = Height::default();
                if matches!(
                    q.as_str(),
                    "builtin.Ref"
                        | "builtin.List"
                        | "builtin.Option"
                        | "builtin.Refined"
                        | "builtin.Either"
                        | "builtin.Id"
                        | "builtin.Path"
                        | "builtin.WellFoundedTree"
                ) {
                    let count = if q == "builtin.Either" { 2 } else { 1 };
                    for a in args.iter().take(count) {
                        h = h.join(self.height_in(env, a, seen));
                    }
                    if matches!(q.as_str(), "builtin.Refined" | "builtin.WellFoundedTree")
                        && let Some(f) = args.get(1)
                    {
                        h = h.join(self.height_in(env, &f.call(vec![T::local("#index")]), seen));
                    }
                } else if let Some(r) = self.headers.get(q).and_then(|head| head.result.as_ref())
                    && let Universe(u) = &*self
                        .resolve_levels(r)
                        .sub(&self.member_subst_in(env, q, &ty))
                {
                    h = u.clone();
                } else if self
                    .world
                    .defs
                    .get(q)
                    .is_some_and(|d| d.item.source == Source::Ordinary)
                {
                    h = self.layout_height(env, &ty, seen);
                }
                seen.remove(q);
                h
            }
            Cube(_, b, _) => self.height_in(env, b, seen),
            _ => self
                .neutral_type(env, &ty)
                .and_then(|kind| {
                    let kind = self.reduce(env, &kind);
                    match &*kind {
                        Universe(h) => Some(h.clone()),
                        _ if kind != ty && seen.len() < 64 => {
                            let tag = format!("#kind:{ty}");
                            if !seen.insert(tag.clone()) {
                                return None;
                            }
                            let level = self.height_in(env, &kind, seen).minus(&1u32.into());
                            seen.remove(&tag);
                            level
                        }
                        _ => None,
                    }
                })
                .unwrap_or_default(),
        }
    }

    pub(super) fn layout_height(&self, env: &Env, ty: &T, seen: &mut BTreeSet<String>) -> Height {
        let mut h = Height::default();
        for (_, q, owner) in self.fields(ty) {
            if let Some(r) = self.headers.get(&q).and_then(|hdr| hdr.result.as_ref()) {
                let root = world::outer(&q);
                let mut scope = env.clone();
                scope.receiver = Some(Value::new(T::local(&format!("{root}#self")), owner.clone()));
                let resolved = self.resolve_levels(r);
                let subst = if resolved.any(&|f| matches!(f, Universe(u) if u.flexible())) {
                    self.member_subst_in(&scope, root, &owner)
                } else {
                    self.member_subst(root, &owner)
                };
                let field = resolved.sub(&subst);
                h = h.join(self.height_in(&scope, &field, seen));
            }
        }
        if let Some(children) = ty.head().and_then(|n| self.world.branches.get(n)) {
            for q in children {
                let t = T::from(Nominal(q.clone(), ty.args().to_vec()));
                h = h.join(self.height_in(env, &t, seen));
            }
        }
        h
    }
}

impl Checker {
    /// A level instantiated at a reference is shared by its domain, its
    /// codomain and every nested occurrence. Solve those equations once
    /// before subtyping. A speculative comparison must never treat two
    /// inconsistent uses of the same unknown as independently compatible.
    pub(super) fn unify_levels(&mut self, env: &Env, a: &T, b: &T, span: Span) -> Result<()> {
        let flexible = |f: &core::Form| matches!(f, Universe(h) if h.flexible());
        if a != b && (a.any(&flexible) || b.any(&flexible)) {
            self.level_equations(env, a, b, span)?;
        }
        Ok(())
    }

    fn level_equations(&mut self, env: &Env, a: &T, b: &T, span: Span) -> Result<()> {
        if a == b {
            return Ok(());
        }
        let left = self.reduce(env, a);
        let right = self.reduce(env, b);
        match (&*left, &*right) {
            (Universe(l), Universe(r)) if l.flexible() || r.flexible() => {
                self.equate_levels(l, r, span)?
            }
            (Nominal(q, xs), Nominal(p, ys)) if q == p && xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys) {
                    self.level_equations(env, x, y, span)?;
                }
            }
            (Pi(xs, _, a), Pi(ys, _, b))
            | (Forall(xs, a), Forall(ys, b))
            | (Lambda(xs, a), Lambda(ys, b))
                if xs.len() == ys.len() =>
            {
                let renaming = self.level_telescope(env, xs, ys, span)?;
                self.level_equations(env, &a.sub(&renaming), b, span)?;
            }
            (Sigma(xs), Sigma(ys)) if xs.len() == ys.len() => {
                self.level_telescope(env, xs, ys, span)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn level_telescope(
        &mut self,
        env: &Env,
        xs: &[Slot],
        ys: &[Slot],
        span: Span,
    ) -> Result<Subst> {
        let mut names = Subst::new();
        for (x, y) in xs.iter().zip(ys) {
            self.level_equations(env, &x.ty.sub(&names), &y.ty, span)?;
            if x.key != "_" {
                names.insert(x.key.clone(), y.term());
            }
        }
        Ok(names)
    }
}

fn flexible_names(t: &T, names: &mut Vec<String>) {
    t.for_each(|node| {
        if let Universe(h) = node {
            for n in h.1.keys() {
                if n.starts_with('?') && !names.contains(n) {
                    names.push(n.clone());
                }
            }
        }
    });
}

impl Checker {
    pub(super) fn close_levels(&self, report: &mut Report) -> Result<()> {
        for (q, def) in &mut report.image.definitions {
            def.ty = self.resolve_levels(&def.ty);
            def.body = self.resolve_levels(&def.body);
            let d = &self.world.defs[q];
            if d.trusted
                || self.local_scope(&d.scope)
                || !matches!(d.item.kind, Kind::Static | Kind::Fn)
            {
                continue;
            }
            let mut params = self.level_parameters(q, &self.headers[q]);
            if let Some(owner) = self.headers.get(&d.scope) {
                params.extend(self.level_parameters(&d.scope, owner));
            }
            let mut unknown = Vec::new();
            flexible_names(&def.ty, &mut unknown);
            flexible_names(&def.body, &mut unknown);
            if unknown.iter().any(|x| !params.contains(x)) {
                return Err(d.error(
                    "ambiguous_level",
                    "a universe level cannot be inferred from the signature or body",
                ));
            }
        }
        for ty in report.signatures.values_mut() {
            *ty = self.resolve_levels(ty);
        }
        Ok(())
    }
}
