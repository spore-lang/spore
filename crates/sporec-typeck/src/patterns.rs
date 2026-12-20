//! Pattern heads are resolved in the static view. A nominal subtype is
//! not automatically a constructor that can be tested from that view.
use super::*;

fn simple(x: &Expr) -> bool {
    match &x.node {
        Term::Name(..) | Term::Number(_) => true,
        Term::Member(root, ..) => simple(root),
        Term::Specialize(root, xs) => simple(root) && xs.iter().all(simple),
        _ => false,
    }
}
fn fixed(p: &Pattern) -> bool {
    match p {
        Pattern::Bind(_) | Pattern::Default => false,
        Pattern::Record(t, fields, _) => simple(t) && fields.iter().all(|(_, p)| fixed(p)),
        Pattern::Tuple(xs) => xs.iter().all(fixed),
        Pattern::Any | Pattern::Number(_) => true,
    }
}
pub(super) fn wildcard(p: &Pat) -> bool {
    matches!(p, Pat::Any | Pat::Bind(_))
}

impl Checker {
    pub(super) fn default_pattern(
        &mut self,
        env: &Env,
        p: &Pattern,
        ty: &T,
        span: Span,
    ) -> Result<()> {
        if !fixed(p) {
            return Err(error(
                span,
                "default_match",
                "default patterns have fixed heads and bind no variables",
            ));
        }
        let mut ctx = env.clone();
        ctx.scope = ty.head().unwrap().into();
        let pat = self.pattern(
            &mut ctx,
            p,
            &Value::new(T::local("#subject"), ty.clone()),
            false,
            &mut BTreeSet::new(),
            span,
        )?;
        self.defaults.insert(ctx.scope, pat);
        Ok(())
    }

    pub(super) fn pattern(
        &mut self,
        env: &mut Env,
        p: &Pattern,
        input: &Value,
        erased: bool,
        seen: &mut BTreeSet<String>,
        span: Span,
    ) -> Result<Pat> {
        let Value {
            ty, term: subject, ..
        } = input;
        if let Pattern::Bind(n) = p {
            if !seen.insert(n.clone()) {
                return Err(error(
                    span,
                    "duplicate_parameter",
                    format!("repeated pattern binder '{n}'"),
                ));
            }
            let mut slot = Slot::new(self.key(n), ty.clone());
            slot.erased = erased;
            env.insert(n, &slot);
            env.facts.push((slot.term(), subject.clone()));
            return Ok(Pat::Bind(slot.key));
        }
        if matches!(p, Pattern::Any) {
            return Ok(Pat::Any);
        }
        if erased {
            return Err(error(
                span,
                "erased_read",
                "cannot inspect an erased payload",
            ));
        }
        let ty = env.pattern_view(&self.reduce(env, ty)).clone();
        if matches!(p, Pattern::Default) {
            return self.default_test(env, input, seen, span);
        }
        let mut parts = vec![];
        let mut record = None;
        if let Pattern::Record(head, _, _) = p {
            let tag = self.pattern_head(env, head, &ty, &mut parts)?;
            record = Some(tag);
        }
        if let Some((name, base)) = self.projection(&ty)
            && record
                .as_ref()
                .is_none_or(|other| other.head() != ty.head())
        {
            let pat = self.pattern(
                env,
                p,
                &Value::new(subject.select(&name), base),
                false,
                seen,
                span,
            )?;
            return Ok(Pat::Record(ty.head().unwrap().into(), vec![(name, pat)]));
        }
        match p {
            Pattern::Any | Pattern::Bind(_) => unreachable!(),
            Pattern::Default => unreachable!(),
            Pattern::Number(n) if ty.is("builtin.Int") => {
                Ok(Pat::Integer(infer::integer(n, span)?))
            }
            Pattern::Number(_) => Err(error(
                span,
                "pattern_type",
                format!("integer pattern against {ty}"),
            )),
            Pattern::Tuple(xs) => {
                if xs.is_empty() && ty.is("builtin.Unit") {
                    return Ok(Pat::Any);
                }
                let Sigma(slots) = &*ty else {
                    return Err(error(span, "pattern_type", "tuple pattern expects a tuple"));
                };
                if slots.len() != xs.len() {
                    return Err(error(span, "pattern_arity", "wrong tuple arity"));
                }
                let mut fields = vec![];
                let mut sub = Subst::new();
                for (i, (pat, slot)) in xs.iter().zip(slots).enumerate() {
                    let name = i.to_string();
                    let v = subject.select(&name);
                    fields.push((
                        name,
                        self.pattern(
                            env,
                            pat,
                            &Value::new(v.clone(), slot.ty.sub(&sub)),
                            slot.erased,
                            seen,
                            span,
                        )?,
                    ));
                    sub.insert(slot.key.clone(), v);
                }
                Ok(Pat::Record("#tuple".into(), fields))
            }
            Pattern::Record(_, fields, rest) => {
                let tag = record.unwrap();
                let Some(n) = tag.head() else {
                    return Err(error(span, "pattern_type", "not a nominal constructor"));
                };
                if !self.world.defs.get(n).is_some_and(|d| {
                    matches!(d.item.kind, Kind::Case | Kind::Type)
                        && d.item.source != Source::Primitive
                }) {
                    return Err(error(
                        span,
                        "pattern_type",
                        "expected a visible constructor",
                    ));
                }
                if !self.rebuilding.contains(n) {
                    self.layout(n)?;
                }
                if !self.reachable_constructor(&ty, &tag) {
                    return Err(error(
                        span,
                        "hidden_constructor",
                        format!("{tag} cannot be observed through {ty}"),
                    ));
                }
                let mut pending = self.fields(&tag);
                for (key, pat) in fields {
                    let Some(i) = pending.iter().position(|(k, _, _)| k == key) else {
                        return Err(error(
                            span,
                            "invalid_field_pattern",
                            format!("'{key}' is not an independent field"),
                        ));
                    };
                    let (_, q, view) = pending.remove(i);
                    if !self.world.visible(&q, &env.scope) {
                        return Err(error(span, "private_member", format!("'{q}' is private")));
                    }
                    let expected = self.member_type(&q, &view, subject)?;
                    let erased = self.world.defs[&q].item.erased;
                    let p = self.pattern(
                        env,
                        pat,
                        &Value::new(subject.select(key), expected),
                        erased,
                        seen,
                        span,
                    )?;
                    parts.push((key.clone(), p));
                }
                if !*rest && !pending.is_empty() {
                    return Err(error(
                        span,
                        "missing_field",
                        "incomplete field pattern, use ... for remaining fields",
                    ));
                }
                if matches!(&**subject, Local(_)) && self.world.defs[n].item.kind == Kind::Case {
                    self.refine_subject(env, subject, &tag, &parts);
                }
                Ok(match n {
                    "builtin.Bool.True" => Pat::Bool(true),
                    "builtin.Bool.False" => Pat::Bool(false),
                    "builtin.Unit" => Pat::Any,
                    _ => Pat::Record(n.to_owned(), parts),
                })
            }
        }
    }
    fn refine_subject(&self, env: &mut Env, subject: &T, view: &T, fields: &[(String, Pat)]) {
        let mut parts = vec![];
        for (key, _, _) in self.fields(view) {
            let value = match fields
                .iter()
                .find(|(field, _)| field == &key)
                .map(|(_, p)| p)
            {
                Some(Pat::Bind(k)) => T::local(k),
                Some(Pat::Bool(b)) => Bool(*b).into(),
                Some(Pat::Integer(i)) => Integer(i.clone()).into(),
                _ => subject.select(&key),
            };
            parts.push((key, value));
        }
        let key = subject.head().unwrap();
        let concrete = T::from(Record(view.clone(), parts));
        let sub = Subst::from([(key.to_owned(), concrete.clone())]);
        // A further match on a bound field refines its parent's constructor.
        // Keep that equation for dependent siblings such as next : P(request) -> ….
        env.facts.retain_mut(|(lhs, rhs)| {
            if !rhs.contains(key) {
                return true;
            }
            if matches!(&**rhs, Record(..)) && lhs != subject {
                *rhs = rhs.sub(&sub);
                return true;
            }
            false
        });
        env.facts.push((subject.clone(), concrete));
    }
    fn pattern_head(
        &mut self,
        env: &mut Env,
        x: &Expr,
        ty: &T,
        bindings: &mut Vec<(String, Pat)>,
    ) -> Result<T> {
        if let Some(q) = self.path(env, x)
            && self
                .world
                .defs
                .get(&q)
                .is_some_and(|d| d.item.kind == Kind::Case)
        {
            let mut view = ty.clone();
            let mut seen = BTreeSet::new();
            while let Some((_, base)) = self.projection(&view) {
                if view.is(&q) || !seen.insert(view.clone()) {
                    break;
                }
                view = self.whnf(&base);
            }
            return self.case_view(env, x, &q, Some(&view), Some(bindings));
        }
        let t = self.type_term(env, x)?;
        let result = self.reduce(env, &t);
        if let Some(q) = result.head()
            && self
                .world
                .defs
                .get(q)
                .is_some_and(|d| d.item.kind == Kind::Case)
            && Some(world::outer(q)) == ty.head()
            && !self
                .possible_case(env, ty, q)?
                .is_some_and(|tag| self.equal(env, &tag, &result))
        {
            return Err(error(
                x.span,
                "case_index",
                "the branch alias specializes an undetermined index",
            ));
        }
        if ty.head() == result.head() && !self.equal(env, ty, &result) {
            return Err(error(
                x.span,
                "case_index",
                "pattern would change the arguments of its subject",
            ));
        }
        Ok(result)
    }

    fn reachable_constructor(&self, ty: &T, tag: &T) -> bool {
        let Some(view) = ty.head() else { return false };
        let Some(mut name) = tag.head() else {
            return false;
        };
        while name != view {
            if !self
                .world
                .defs
                .get(name)
                .is_some_and(|d| d.item.kind == Kind::Case)
            {
                return false;
            }
            name = world::outer(name);
        }
        true
    }

    pub(super) fn branches(
        &mut self,
        env: &Env,
        subject: &Value,
        branches: &[ast::Branch],
        want: Option<&T>,
        span: Span,
    ) -> Result<(core::Alternatives, T, Purity)> {
        let mut view = env.clone();
        let mut ty = want.cloned();
        let mut patterns = vec![];
        let mut bodies = vec![];
        let mut flow = Purity::default();
        for ast::Branch {
            pattern,
            guard,
            body: e,
        } in branches
        {
            let mut scope = view.clone();
            let mut seen = BTreeSet::new();
            let pat = self.pattern(&mut scope, pattern, subject, false, &mut seen, span)?;
            if subject.flow.is_pure() {
                let proof = T::from(Predicate(vec![(pat.clone(), subject.term.clone())]));
                scope.proofs.push((proof.clone(), Unit.into()));
                assume(&mut scope, &subject.term, &pat, true);
                // A guard can fail even when the pattern succeeded.
                if guard.is_none() {
                    assume(&mut view, &subject.term, &pat, false);
                    view.proofs.push((negative(proof), refutation()));
                }
            }
            let guards = if let Some(test) = guard {
                self.guard(&mut scope, test, &mut seen, &mut flow)?
            } else {
                patterns.push(pat.clone());
                vec![]
            };
            let b = self.infer(&scope, e, want)?;
            self.branch_scope(env, &scope, &b, want, e.span)?;
            if let Some(t) = &ty {
                if want.is_none() {
                    ty = Some(self.join_branches(env, t, &b.ty, e)?);
                }
            } else {
                ty = Some(b.ty.clone())
            }
            bodies.push((pat, guards, b, e));
        }
        let Some(support) = self.coverage(env, &subject.ty, &patterns)? else {
            return Err(error(
                span,
                "non_exhaustive",
                format!("pattern set does not cover {}", subject.ty),
            ));
        };
        let ty = ty.ok_or_else(|| {
            error(
                span,
                "ambiguous_match",
                "empty elimination needs a result type",
            )
        })?;
        // A later arm can widen the result type of every earlier arm.
        let mut arms = Vec::with_capacity(bodies.len());
        for (pattern, guards, mut body, e) in bodies {
            if want.is_none() {
                body = self.expect(env, body, &ty, e)?;
            }
            flow.merge(body.flow);
            arms.push(Arm {
                pattern,
                guards,
                body: body.term,
            });
        }
        self.close_coverage(&mut arms, support);
        Ok((arms, ty, flow))
    }

    pub(super) fn close_coverage(
        &mut self,
        arms: &mut core::Alternatives,
        support: coverage::Support,
    ) {
        if !support.is_empty() && !arms.is_empty() {
            let key = self.key("#residual");
            let premises = support
                .iter()
                .map(|path| path.iter().fold(T::local(&key), |t, k| t.select(k)))
                .collect();
            arms.push(Arm::plain(Pat::Bind(key), Impossible(premises).into()));
        }
    }

    // A local pattern witness may be consumed in its branch. Exposing
    // it in the inferred type or residual effects would break scope.
    fn branch_scope(
        &self,
        outer: &Env,
        inner: &Env,
        v: &Value,
        want: Option<&T>,
        span: Span,
    ) -> Result<()> {
        for (name, binding) in &inner.locals {
            if outer
                .locals
                .get(name)
                .is_some_and(|old| old.term == binding.term)
            {
                continue;
            }
            let Local(k) = &*binding.term else { continue };
            if (want.is_none() && v.ty.free(k)) || v.flow.iter().any(|x| x.free(k)) {
                return Err(error(
                    span,
                    "escaping_index",
                    "a branch-local witness occurs in the result type or effects",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn join_branches(&self, env: &Env, a: &T, b: &T, e: &Expr) -> Result<T> {
        if self.compatible(env, b, a) {
            return Ok(a.clone());
        }
        if self.compatible(env, a, b) {
            return Ok(b.clone());
        }
        if let Some(t) = self
            .parents(a)
            .into_iter()
            .find(|t| self.compatible(env, b, t))
        {
            return Ok(t);
        }
        Err(self.problem(e, a, b))
    }

    fn default_test(
        &mut self,
        env: &mut Env,
        v: &Value,
        seen: &mut BTreeSet<String>,
        span: Span,
    ) -> Result<Pat> {
        let ty = env.pattern_view(&self.reduce(env, &v.ty)).clone();
        if ty.is("builtin.Unit") {
            return Ok(Pat::Any);
        }
        if let Sigma(ps) = &*ty {
            let product = Pattern::Tuple(vec![Pattern::Default; ps.len()]);
            return self.pattern(env, &product, v, false, seen, span);
        }
        let error = || {
            error(
                span,
                "no_default_match",
                format!("'{ty}' has no default pattern"),
            )
        };
        let mut n = ty.head().ok_or_else(error)?;
        loop {
            if n == "builtin.Bool" {
                return Ok(Pat::Bool(true));
            }
            if let Some(p) = self.defaults.get(n) {
                if let Pat::Record(tag, parts) = p
                    && let Some(current) = ty.head()
                    && current != n
                {
                    let matches = current == tag || current.starts_with(&format!("{tag}."));
                    if matches && parts.iter().all(|(_, p)| wildcard(p)) {
                        return Ok(Pat::Any);
                    }
                    if !matches && !tag.starts_with(&format!("{current}.")) {
                        return Ok(Pat::Never);
                    }
                }
                return Ok(p.clone());
            }
            let Some(d) = self.world.defs.get(n) else {
                break;
            };
            if d.item.kind != Kind::Case {
                break;
            }
            n = &d.scope;
        }
        Err(error())
    }

    pub(super) fn predicate(&mut self, env: &Env, test: &ast::Test) -> Result<T> {
        let mut ctx = env.logic();
        let mut seen = BTreeSet::new();
        let mut tests = vec![];
        for (pat, subject) in test.components() {
            let v = self.infer(&ctx, subject, None)?;
            v.flow.pure(subject.span)?;
            let p = self.pattern(&mut ctx, pat, &v, false, &mut seen, subject.span)?;
            assume(&mut ctx, &v.term, &p, true);
            ctx.proofs.push((
                Predicate(vec![(p.clone(), v.term.clone())]).into(),
                Unit.into(),
            ));
            tests.push((p, v.term));
        }
        Ok(Predicate(tests).into())
    }

    fn guard(
        &mut self,
        scope: &mut Env,
        test: &ast::Test,
        seen: &mut BTreeSet<String>,
        flow: &mut Purity,
    ) -> Result<Vec<(Pat, T)>> {
        let mut tests = vec![];
        for (p, subject) in test.components() {
            let mut value = self.infer(scope, subject, None)?;
            let action = value.term.clone();
            if !value.flow.is_pure() {
                // Evidence describes this observation, never a second invocation.
                let slot = Slot::new(self.key("#guard"), value.ty.clone());
                scope.insert(&slot.key, &slot);
                value.term = slot.term();
            }
            let pat = self.pattern(scope, p, &value, false, seen, subject.span)?;
            assume(scope, &value.term, &pat, true);
            scope.proofs.push((
                Predicate(vec![(pat.clone(), value.term)]).into(),
                Unit.into(),
            ));
            tests.push((pat, action));
            flow.merge(value.flow);
        }
        Ok(tests)
    }

    pub(super) fn conditional(
        &mut self,
        env: &Env,
        name: Option<&str>,
        test: &ast::Test,
        yes: &Expr,
        no: &Expr,
        want: Option<&T>,
    ) -> Result<Value> {
        let mut success = env.clone();
        let mut failure = env.clone();
        let mut flow = Purity::default();
        let mut tests = vec![];
        let mut saved = vec![];
        let mut seen = BTreeSet::new();
        let mut common = true;
        let components = test.components();
        let single = components.len() == 1;
        for (i, (pattern, subject)) in components.into_iter().enumerate() {
            let mut value = self.infer(&success, subject, None)?;
            let binding = if value.flow.is_pure() {
                None
            } else {
                // The first subject dominates both continuations. A later
                // effect is reached only on success, so its saved name
                // cannot occur in the group's common refutation.
                if i > 0 {
                    if name.is_some() {
                        return Err(error(
                            subject.span,
                            "effectful_index",
                            "a later component of a named test must be pure and total",
                        ));
                    }
                    common = false;
                }
                let slot = Slot::new(self.key("#condition"), value.ty.clone());
                success.insert(&slot.key, &slot);
                if i == 0 {
                    failure.insert(&slot.key, &slot);
                }
                let action = std::mem::replace(&mut value.term, slot.term());
                Some((slot.key, action.argument(true, false)))
            };
            let pat = self.pattern(
                &mut success,
                pattern,
                &value,
                false,
                &mut seen,
                subject.span,
            )?;
            assume(&mut success, &value.term, &pat, true);
            if single {
                assume(&mut failure, &value.term, &pat, false);
            }
            let test = T::from(Predicate(vec![(pat.clone(), value.term.clone())]));
            success.proofs.push((test, Unit.into()));
            tests.push((pat, value.term));
            saved.push(binding);
            flow.merge(value.flow);
        }
        if common {
            let proof = T::from(Predicate(tests.clone()));
            let contra = negative(proof.clone());
            success.proofs.push((proof.clone(), Unit.into()));
            failure.proofs.push((contra.clone(), refutation()));
            if let Some(n) = name {
                if seen.contains(n) {
                    return Err(error(
                        yes.span,
                        "duplicate_parameter",
                        "evidence name already bound",
                    ));
                }
                success.locals.insert(n.into(), Value::new(Unit, proof));
                failure
                    .locals
                    .insert(n.into(), Value::new(refutation(), contra));
            }
        }
        let mut good = self.infer(&success, yes, want)?;
        self.branch_scope(env, &success, &good, want, yes.span)?;
        let mut bad = self.infer(&failure, no, want)?;
        self.branch_scope(env, &failure, &bad, want, no.span)?;
        let ty = if let Some(t) = want {
            t.clone()
        } else {
            let ty = self.join_branches(env, &good.ty, &bad.ty, no)?;
            good = self.expect(env, good, &ty, yes)?;
            bad = self.expect(env, bad, &ty, no)?;
            ty
        };
        flow.merge(good.flow);
        flow.merge(bad.flow);
        let term = tests
            .into_iter()
            .zip(saved)
            .rev()
            .fold(good.term, |then, ((p, s), binding)| {
                let choose = Match(
                    s,
                    vec![Arm::plain(p, then), Arm::plain(Pat::Any, bad.term.clone())],
                )
                .into();
                if let Some((k, action)) = binding {
                    Let(k, action, choose).into()
                } else {
                    choose
                }
            });
        Ok(Value::new(term, ty).with(flow))
    }
}

fn negative(ty: T) -> T {
    Pi(
        vec![Slot::unnamed(ty)],
        Purity::default(),
        T::builtin("Empty"),
    )
    .into()
}
fn refutation() -> T {
    let var = Slot::new("#impossible", T::builtin("Empty"));
    T::from(Match(var.term(), vec![])).lambda(&[var])
}
fn assume(env: &mut Env, t: &T, p: &Pat, success: bool) {
    match p {
        Pat::Bool(b) => env.facts.push((t.clone(), Bool(*b == success).into())),
        Pat::Integer(n) if success => env.facts.push((t.clone(), Integer(n.clone()).into())),
        Pat::Integer(_) => env.facts.push((
            Predicate(vec![(p.clone(), t.clone())]).into(),
            T::builtin("Empty"),
        )),
        Pat::Record(_, fields) if success => {
            for (key, p) in fields {
                assume(env, &t.select(key), p, true)
            }
        }
        _ => {}
    }
}
