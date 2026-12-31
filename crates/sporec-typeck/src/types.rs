use super::*;
impl Checker {
    pub(super) fn params(
        &mut self,
        env: &mut Env,
        params: &[Param],
        generic: bool,
    ) -> Result<Vec<Slot>> {
        self.constrained_params(env, params, generic, &[])
    }

    pub(super) fn constrained_params(
        &mut self,
        env: &mut Env,
        params: &[Param],
        generic: bool,
        constraints: &[(Expr, bool, Expr)],
    ) -> Result<Vec<Slot>> {
        let mut seen = BTreeSet::new();
        let mut slots = vec![];
        for (index, p) in params.iter().enumerate() {
            self.world
                .check_local(env.check_scope(), &p.name.node, p.name.span)?;
            if p.name.node != "_" && !seen.insert(p.name.node.clone()) {
                return Err(error(
                    p.name.span,
                    "duplicate_parameter",
                    format!("duplicate parameter '{}'", p.name.node),
                ));
            }
            let mut inner = env.clone();
            let implicit = if p.generics.is_empty() {
                vec![]
            } else {
                self.params(&mut inner, &p.generics, true)?
            };
            let mut where_env = inner.clone();
            for later in &params[index..] {
                if later.name.node != "_"
                    && !p.generics.iter().any(|g| g.name.node == later.name.node)
                {
                    Rc::make_mut(&mut where_env.locals).remove(&later.name.node);
                    where_env.pending.insert(later.name.node.clone());
                }
            }
            let mut memberships = vec![];
            let mut bounds = vec![];
            let mut clauses = Vec::new();
            if let Some(x) = &p.ty {
                clauses.push((false, p.upper, x));
            }
            for (subject, upper, target) in constraints {
                if let Term::Name(name, ls) = &subject.node
                    && name == &p.name.node
                {
                    if !ls.is_empty() {
                        return Err(error(
                            subject.span,
                            "where_subject",
                            "a where parameter subject cannot take level arguments",
                        ));
                    }
                    clauses.push((true, *upper, target));
                }
            }
            for (from_where, upper, x) in clauses {
                if x.name() == Some("Purity") {
                    if !generic
                        || p.erased
                        || upper
                        || !matches!(&x.node, Term::Name(_, ls) if ls.is_empty())
                    {
                        return Err(error(
                            x.span,
                            "invalid_purity",
                            "Purity is a single static sort",
                        ));
                    }
                    memberships.push(T::named("Purity"));
                } else {
                    let scope = if from_where { &where_env } else { &inner };
                    if upper {
                        bounds.push(self.type_term(scope, x)?);
                    } else {
                        memberships.push(self.type_term(scope, x)?);
                    }
                }
            }
            let key = self.key(&p.name.node);
            let upper = !bounds.is_empty();
            let membership = match self.principal_view(&inner, &memberships, p.name.span)? {
                Some(i) => Some(self.resolve_levels(&memberships[i])),
                None if memberships.is_empty() => None,
                None => {
                    return Err(error(
                        p.name.span,
                        "incompatible_constraint",
                        format!("conflicting declarations of {}", p.name.node),
                    ));
                }
            };
            let ty = if upper {
                let universe = membership.as_ref().map(|kind| self.whnf(kind));
                if let Some(kind) = &universe
                    && !matches!(&**kind, Universe(_))
                {
                    return Err(error(
                        p.name.span,
                        "incompatible_constraint",
                        "a type bound requires a type parameter",
                    ));
                }
                if bounds.len() > 1 {
                    for bound in &bounds {
                        self.ensure_layout(&self.whnf(bound))?;
                    }
                    let mut minimal: Vec<T> = vec![];
                    for bound in bounds {
                        if minimal
                            .iter()
                            .any(|kept| self.directly_compatible(&inner, kept, &bound))
                        {
                            continue;
                        }
                        minimal.retain(|kept| !self.directly_compatible(&inner, &bound, kept));
                        minimal.push(bound);
                    }
                    bounds = minimal;
                }
                let principal = self.principal_view(&inner, &bounds, p.name.span)?;
                let ty = bounds.remove(principal.unwrap_or(0));
                // Projected bounds can expose members absent on the source.
                bounds.retain(|other| !self.directly_compatible(&inner, &ty, other));
                if universe.is_some() || !bounds.is_empty() {
                    let bounds = bounds
                        .into_iter()
                        .map(|ty| (self.key("coerce"), ty))
                        .collect();
                    env.premises
                        .insert(key.clone(), Premises { universe, bounds });
                }
                ty
            } else {
                membership.unwrap_or_else(|| T::unknown(&format!(":input:{key}")))
            };
            self.telescope(&inner, &p.generics, &implicit, &ty, None);
            let slot = Slot {
                key,
                erased: p.erased,
                upper,
                ty: ty.abstract_over(&sub_slots(&implicit, &self.input_kinds)),
            };
            env.insert(&p.name.node, &slot);
            slots.push(slot)
        }
        Ok(slots)
    }

    fn principal_view(&mut self, env: &Env, types: &[T], span: Span) -> Result<Option<usize>> {
        let [first, others @ ..] = types else {
            return Ok(None);
        };
        if others.is_empty() {
            return Ok(Some(0));
        }
        // A later declaration can supply the view that makes a premise redundant.
        for ty in types {
            if let Nominal(q, _) = &*self.whnf(ty)
                && self.world.defs.contains_key(q)
                && !self.rebuilding.contains(q)
            {
                self.layout(q)?;
            }
        }
        for ty in others {
            if let (Universe(a), Universe(b)) = (&*self.whnf(first), &*self.whnf(ty)) {
                self.equate_levels(a, b, span)?;
            }
        }
        let mut candidates = types
            .iter()
            .enumerate()
            .filter(|(_, ty)| types.iter().all(|t| self.compatible(env, ty, t)));
        Ok(candidates.next().and_then(|(index, principal)| {
            candidates
                .all(|(_, ty)| self.equal(env, principal, ty))
                .then_some(index)
        }))
    }

    pub(super) fn type_term(&mut self, env: &Env, x: &Expr) -> Result<T> {
        let env = &env.logic();
        match &x.node {
            Term::Arrow { .. }
            | Term::TupleType(_)
            | Term::Evidence(_)
            | Term::Refine(..)
            | Term::Dimension { lambda: false, .. } => self.formation(env, x),
            Term::Name(n, ls)
                if n == "Type"
                    && !env.locals.contains_key(n)
                    && self.world.resolve(&env.scope, n).is_none() =>
            {
                let height = match ls.as_slice() {
                    [] => self.fresh_level(),
                    [l] => self.level(env, l, x.span)?,
                    _ => return Err(error(x.span, "level_arity", "Type takes one level")),
                };
                Ok(Universe(height).into())
            }
            _ => {
                let mut value = self.infer(env, x, None)?;
                value.flow.pure(x.span)?;
                if let Meta(k) = &*value.ty
                    && k.starts_with(":input:")
                {
                    let kind = T::from(Universe(self.fresh_level()));
                    self.input_kinds.insert(k.clone(), kind.clone());
                    value.ty = kind;
                }
                if matches!(&*self.whnf(&value.ty), Universe(_)) {
                    return Ok(value.term);
                }
                if let Some(v) = self.interpret(env, &value, Kind::AsType, x.span)? {
                    v.flow.pure(x.span)?;
                    if matches!(&*self.whnf(&v.ty), Universe(_)) {
                        return Ok(v.term);
                    }
                }
                Err(error(
                    x.span,
                    "unknown_type",
                    format!("{} does not denote a type", value.term),
                ))
            }
        }
    }
    pub(super) fn formation(&mut self, env: &Env, x: &Expr) -> Result<T> {
        let mut scope = env.logic();
        Ok(match &x.node {
            Term::Arrow {
                implicit,
                params,
                purity,
                result,
            } => {
                let ps = self.params(&mut scope, params, *implicit)?;
                let purity = self.purity(&scope, purity)?;
                let b = self.type_term(&scope, result)?;
                let mut ps = sub_slots(&ps, &self.input_kinds);
                if *implicit && purity.is_pure() {
                    self.telescope(&scope, params, &ps, &b, None);
                    Forall(ps, b).into()
                } else {
                    // An anonymous input can inherit a carrier obligation from
                    // an ascribed function. It must not share it with other `_`s.
                    for p in &mut ps {
                        if p.key == "_" && self.kan_input(p) {
                            p.key = self.key("#_");
                        }
                    }
                    Pi(ps, purity, b).into()
                }
            }
            Term::TupleType(ps) if ps.is_empty() => T::builtin("Unit"),
            Term::TupleType(ps) => Sigma(self.params(&mut scope, ps, false)?).into(),
            Term::Evidence(cs) => self.predicate(&scope, cs)?,
            Term::Refine(base, cs) => {
                let ty = self.type_term(&scope, base)?;
                let var = Slot::new(self.key("self"), ty.clone());
                scope.insert("self", &var);
                let test = self.predicate(&scope, cs)?.lambda(&[var]);
                Nominal("builtin.Refined".into(), vec![ty, test]).into()
            }
            Term::Dimension {
                params,
                body,
                boundary,
                ..
            } => self.cube(&scope, params, body, boundary, x.span)?,
            _ => return self.type_term(env, x),
        })
    }
    pub(super) fn compatible(&self, env: &Env, actual: &T, expected: &T) -> bool {
        self.subtype(env, actual, expected, &mut BTreeSet::new(), true)
    }
    pub(super) fn directly_compatible(&self, env: &Env, actual: &T, expected: &T) -> bool {
        self.subtype(env, actual, expected, &mut BTreeSet::new(), false)
    }
    fn contravariant_inputs(
        &self,
        env: &Env,
        xs: &[Slot],
        ys: &[Slot],
        seen: &mut BTreeSet<(T, T)>,
    ) -> Option<Subst> {
        let mut names = Subst::new();
        for (x, y) in xs.iter().zip(ys) {
            if !x.same_mode(y) || !self.subtype(env, &y.ty, &x.align_to(y, &mut names), seen, true)
            {
                return None;
            }
        }
        Some(names)
    }
    fn subtype(&self, env: &Env, a: &T, b: &T, seen: &mut BTreeSet<(T, T)>, project: bool) -> bool {
        if a == b {
            return true;
        }
        let a = self.reduce(env, a);
        let b = self.reduce(env, b);
        if a == b {
            return true;
        }
        if seen.len() > 80 || !seen.insert((a.clone(), b.clone())) {
            return false;
        }
        let result = match (&*a, &*b) {
            (Cube(..), _) | (_, Cube(..)) => self.same_cube(env, &a, &b),
            (Universe(h), Universe(k)) => {
                let h = self.resolve_height(h);
                let k = self.resolve_height(k);
                h == k
            }
            (Predicate(_), Predicate(_)) => self.equal(env, &a, &b),
            (Local(n), _) if env.bounds.contains_key(n) => {
                self.subtype(env, &env.bounds[n], &b, seen, true)
                    || env
                        .other_bounds(n)
                        .iter()
                        .any(|(_, view)| self.subtype(env, view, &b, seen, true))
            }
            (Pi(xs, e, r), Pi(ys, f, s)) => {
                xs.len() == ys.len()
                    && self
                        .contravariant_inputs(env, xs, ys, seen)
                        .is_some_and(|names| {
                            e.sub(&names).is_subset(f)
                                && self.subtype(env, &r.sub(&names), s, seen, true)
                        })
            }
            (Forall(xs, r), Forall(ys, s)) if xs.len() == ys.len() => self
                .contravariant_inputs(env, xs, ys, seen)
                .is_some_and(|names| self.subtype(env, &r.sub(&names), s, seen, true)),
            (Sigma(xs), Sigma(ys)) if xs.len() == ys.len() => {
                let sub = core::renaming(xs, ys);
                xs.iter()
                    .zip(ys)
                    .all(|(x, y)| self.subtype(env, &x.ty.sub(&sub), &y.ty, seen, true))
            }
            (Nominal(n, xs), Nominal(m, ys))
                if n == m
                    && matches!(n.as_str(), "builtin.Id" | "builtin.Path")
                    && xs.len() == 3
                    && ys.len() == 3 =>
            {
                self.subtype(env, &xs[0], &ys[0], seen, true)
                    && self.equal_at(env, &ys[0], &xs[1], &ys[1])
                    && self.equal_at(env, &ys[0], &xs[2], &ys[2])
            }
            (Nominal(n, xs), Nominal(m, ys)) if n == m && xs.len() == ys.len() => {
                xs.iter().zip(ys).enumerate().all(|(i, (x, y))| {
                    let variance = self.variance(n, i);
                    if variance > 0 {
                        self.subtype(env, x, y, seen, true)
                    } else if variance < 0 {
                        self.subtype(env, y, x, seen, true)
                    } else {
                        self.equal(env, x, y)
                    }
                })
            }
            (Nominal(..), _) => self
                .parents(&a)
                .iter()
                .any(|p| self.subtype(env, p, &b, seen, false)),
            _ => self.equal(env, &a, &b),
        };
        let projected = !result && project && self.project_to(env, &a, &b).is_some();
        seen.remove(&(a, b));
        result || projected
    }

    pub(super) fn expect(&mut self, env: &Env, value: Value, want: &T, x: &Expr) -> Result<Value> {
        if &value.ty == want {
            return Ok(value);
        }
        if want.open() && !value.ty.open() {
            let mut sub = Subst::new();
            self.constrain(env, want, &value.ty, &mut sub, x.span)?;
            let ty = want.solved(&sub);
            if !ty.open() {
                return self.expect(env, value, &ty, x);
            }
            return Err(error(
                x.span,
                "ambiguous_argument",
                "undetermined implicit argument in target type",
            ));
        }
        if matches!(&**want, Meta(_)) {
            return Ok(value);
        }
        let expected = self.reduce(env, want);
        let actual = self.reduce(env, &value.ty);
        if let (Universe(a), Universe(b)) = (&*actual, &*expected) {
            self.equate_levels(a, b, x.span)?;
            return Ok(Value {
                ty: self.resolve_levels(want),
                ..value
            });
        }
        if matches!(&*expected, Universe(_))
            && !matches!(&*actual, Universe(_))
            && let Some(v) = self.interpret(env, &value, Kind::AsType, x.span)?
        {
            if !matches!(&*self.whnf(&v.ty), Universe(_)) {
                return Err(self.problem(x, want, &value.ty));
            }
            return self.expect(env, v, want, x);
        }
        // Solve the constructor at its own components before comparing
        // whole types. Even a constant family can mention an action in
        // its written index. A tuple variable still uses ordinary subtyping.
        if let Term::Tuple(xs) = &x.node
            && let Sigma(ps) = &*expected
            && ps.len() == xs.len()
            && !expected.open()
            && let Some(elements) = value.tuple_components(xs.len())
        {
            let tuple = self.tuple_literal(env, xs, Some(expected), elements)?;
            return Ok(Value {
                ty: want.clone(),
                ..tuple
            });
        }
        self.unify_levels(env, &actual, &expected, x.span)?;
        if self.compatible(env, &actual, &expected) {
            let term = self.restrict_view(env, &value, &actual, &expected, x.span)?;
            self.kan_alias(env, &actual, &expected, x.span);
            return Ok(Value {
                term,
                ty: want.clone(),
                ..value
            });
        }
        if let Some(term) = self.adapt_cube(env, &value, &actual, &expected, x.span)? {
            return Ok(Value {
                term,
                ty: want.clone(),
                ..value
            });
        }
        if let Some(v) = self.convert_record(env, Some(&value), &expected, x)? {
            return Ok(v);
        }
        Err(self.problem(x, want, &value.ty))
    }
}
