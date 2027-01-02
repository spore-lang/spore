//! Pattern heads are resolved in the static view. A nominal subtype is
//! not automatically a constructor that can be tested from that view.
use super::*;

fn simple(env: &Env, x: &Expr, argument: bool) -> bool {
    match &x.node {
        Term::Name(n, _) => argument || !env.locals.contains_key(n),
        Term::Number(_) => argument,
        Term::Member(root, ..) => simple(env, root, false),
        Term::Specialize(root, xs) => {
            simple(env, root, false) && xs.iter().all(|x| simple(env, x, true))
        }
        _ => false,
    }
}
fn fixed(env: &Env, p: &Pattern) -> bool {
    match p {
        Pattern::Bind(_) | Pattern::Default => false,
        Pattern::Record(t, fields, _) => {
            simple(env, t, false) && fields.iter().all(|(_, p)| fixed(env, p))
        }
        Pattern::Tuple(xs) => xs.iter().all(|p| fixed(env, p)),
        Pattern::Any | Pattern::Number(_) => true,
    }
}
pub(super) fn wildcard(p: &Pat) -> bool {
    matches!(p, Pat::Any | Pat::Bind(_))
}

// Only stable subjects may enter the conversion environment. Effectful
// tests have already been replaced by fresh slots (see stable below).
fn refinable(t: &T) -> bool {
    matches!(&**t, Local(_) | Select(..) | Call(..) | Match(..))
}

// An erased component can bind a name but must never be inspected.
#[derive(Clone, Copy)]
enum Scrutiny {
    Erased,
    Test,
    Refine,
}

impl Scrutiny {
    fn new(erased: bool, refine: bool) -> Self {
        if erased {
            Self::Erased
        } else if refine {
            Self::Refine
        } else {
            Self::Test
        }
    }
}

// A tuple component and a constructor field name the same kind of
// evidence. Leave unobserved components as projections of the subject.
fn matched_value(p: &Pat, nested: Option<T>) -> Option<T> {
    match p {
        Pat::Bind(k) => Some(T::local(k)),
        Pat::Bool(b) => Some(Bool(*b).into()),
        Pat::Integer(i) => Some(Integer(i.clone()).into()),
        Pat::MachineInt(m) => Some(MachineInt(*m).into()),
        _ => nested,
    }
}

impl Checker {
    pub(super) fn default_pattern(
        &mut self,
        env: &Env,
        p: &Pattern,
        ty: &T,
        span: Span,
    ) -> Result<()> {
        if !fixed(env, p) {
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
        // Use the same subject below a transparent wrapper and at
        // its call site. If the call already returned a constructor,
        // keep its real fields instead of synthetic projections.
        let alias = match p {
            Pattern::Tuple(_) | Pattern::Record(..) | Pattern::Default
                if !erased && refinable(&input.term) && input.flow.is_pure() =>
            {
                let subject = self.pattern_subject(env, env.test_subject(&input.term));
                (subject != input.term && (refinable(&subject) || matches!(&*subject, Record(..))))
                    .then(|| Value::new(subject, input.ty.clone()))
            }
            _ => None,
        };
        let input = alias.as_ref().unwrap_or(input);
        let mode = Scrutiny::new(erased, refinable(&input.term));
        let (pat, case) = self.checked_pattern(env, p, input, mode, seen, span)?;
        if let Some(concrete) = case {
            env.refine_subject(&input.term, concrete);
        }
        Ok(pat)
    }

    // A nested case has a projection as subject. Keep its fully
    // instantiated constructor until the parent is assembled. The tag
    // in Pat alone loses the type arguments and hidden index evidence.
    fn checked_pattern(
        &mut self,
        env: &mut Env,
        p: &Pattern,
        input: &Value,
        mode: Scrutiny,
        seen: &mut BTreeSet<String>,
        span: Span,
    ) -> Result<(Pat, Option<T>)> {
        let erased = matches!(mode, Scrutiny::Erased);
        let Value {
            ty, term: subject, ..
        } = input;
        if let Pattern::Bind(n) = p {
            self.world.check_local(env.check_scope(), n, span)?;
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
            // Capture known components before the enclosing match reorients
            // the equation for its subject. Do not evaluate a field here.
            let value = if matches!(mode, Scrutiny::Refine) && matches!(&**subject, Select(..)) {
                env.subject(subject)
            } else {
                subject.clone()
            };
            env.facts.push((slot.term(), value));
            return Ok((Pat::Bind(slot.key), None));
        }
        if matches!(p, Pattern::Any) {
            return Ok((Pat::Any, None));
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
            if let Sigma(slots) = &*ty {
                // Its components already contribute their own successful
                // tests. Do not add them again after reconstructing the tuple.
                let product = Pattern::Tuple(vec![Pattern::Default; slots.len()]);
                let pat = self.pattern(env, &product, input, false, seen, span)?;
                return Ok((pat, None));
            }
            return self.declared_test(env, input, self.default_test(&ty, span)?, mode, span);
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
            return Ok((
                Pat::Record(ty.head().unwrap().into(), vec![(name, pat)]),
                None,
            ));
        }
        match p {
            Pattern::Any | Pattern::Bind(_) => unreachable!(),
            Pattern::Default => unreachable!(),
            Pattern::Number(n) => {
                let mismatch = || {
                    error(
                        span,
                        "pattern_type",
                        format!("integer pattern against {ty}"),
                    )
                };
                let width = ty.head().and_then(numeric::Width::from_type_name);
                if width.is_none() && !ty.is("builtin.Int") {
                    return Err(mismatch());
                }
                match (width, numeric::parse_number_literal(n, false, span)?) {
                    (None, numeric::ParsedLiteral::Int(k)) => {
                        Ok(env.tested(subject, Pat::Integer(k)))
                    }
                    (Some(w), numeric::ParsedLiteral::MachineInt(m)) if m.width() == w => {
                        Ok(env.tested(subject, Pat::MachineInt(m)))
                    }
                    _ => Err(mismatch()),
                }
            }
            Pattern::Tuple(xs) => {
                if xs.is_empty() && ty.is("builtin.Unit") {
                    return Ok((Pat::Any, None));
                }
                let Sigma(slots) = &*ty else {
                    return Err(error(span, "pattern_type", "tuple pattern expects a tuple"));
                };
                if slots.len() != xs.len() {
                    return Err(error(span, "pattern_arity", "wrong tuple arity"));
                }
                let refine = matches!(mode, Scrutiny::Refine);
                let known = env.subject(subject);
                let mut fields = vec![];
                let mut values = vec![];
                let mut sub = Subst::new();
                for (i, (pat, slot)) in xs.iter().zip(slots).enumerate() {
                    let name = i.to_string();
                    let v = subject.select(&name);
                    // Keep the origin of a stable subject packed in
                    // a tuple. An action already has a fresh saved slot.
                    let (p, nested) = if let Record(tag, parts) = &*known
                        && tag.is("#tuple")
                        && let Some((key, part)) = parts.get(i)
                        && key == &name
                        && matches!(
                            pat,
                            Pattern::Tuple(_) | Pattern::Record(..) | Pattern::Default
                        )
                        && (refinable(part) || matches!(&**part, Record(..)))
                    {
                        let input = Value::new(part.clone(), slot.ty.sub(&sub));
                        (
                            self.pattern(env, pat, &input, slot.erased, seen, span)?,
                            None,
                        )
                    } else {
                        self.checked_pattern(
                            env,
                            pat,
                            &Value::new(v.clone(), slot.ty.sub(&sub)),
                            Scrutiny::new(slot.erased, refine),
                            seen,
                            span,
                        )?
                    };
                    if refine {
                        let value = matched_value(&p, nested).unwrap_or_else(|| env.subject(&v));
                        values.push((name.clone(), value));
                    }
                    fields.push((name, p));
                    sub.insert(slot.key.clone(), v);
                }
                let value = refine.then(|| Record(T::named("#tuple"), values).into());
                Ok((Pat::Record("#tuple".into(), fields), value))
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
                let refine =
                    matches!(mode, Scrutiny::Refine) && self.world.defs[n].item.kind == Kind::Case;
                let mut values = vec![];
                for (field, pat) in fields {
                    let key = &field.node;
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
                    if !env.trusted {
                        self.record_instance_member(env.file, field.span, &q);
                    }
                    let expected = self.member_type(env, &q, &view, subject)?;
                    let erased = self.world.defs[&q].item.erased;
                    let (p, case) = self.checked_pattern(
                        env,
                        pat,
                        &Value::new(subject.select(key), expected),
                        Scrutiny::new(erased, matches!(mode, Scrutiny::Refine)),
                        seen,
                        span,
                    )?;
                    if refine && let Some(value) = matched_value(&p, case) {
                        values.push((key.clone(), value));
                    }
                    parts.push((key.clone(), p));
                }
                if !*rest && !pending.is_empty() {
                    return Err(error(
                        span,
                        "missing_field",
                        "incomplete field pattern, use ... for remaining fields",
                    ));
                }
                Ok(match n {
                    "builtin.Bool.True" => env.tested(subject, Pat::Bool(true)),
                    "builtin.Bool.False" => env.tested(subject, Pat::Bool(false)),
                    "builtin.Unit" => (Pat::Any, None),
                    _ => {
                        let case = refine
                            .then(|| self.matched_case(env, subject, &tag, &parts, &values, span));
                        (Pat::Record(n.to_owned(), parts), case)
                    }
                })
            }
        }
    }

    // Default heads have already passed the declaration's visibility and
    // fixed-head checks. Open them at the actual indices. In particular the
    // type of the next field can depend on the tag just tested.
    fn declared_test(
        &mut self,
        env: &mut Env,
        input: &Value,
        pat: Pat,
        mode: Scrutiny,
        span: Span,
    ) -> Result<(Pat, Option<T>)> {
        let subject = &input.term;
        let Pat::Record(name, fields) = pat else {
            return Ok(env.tested(subject, pat));
        };
        let ty = env.pattern_view(&self.reduce(env, &input.ty)).clone();
        let mut parts = vec![];
        let tuple = name == "#tuple";
        let case = !tuple && self.world.defs[&name].item.kind == Kind::Case;
        let view = if case && self.reachable_constructor(&ty, &T::named(&name)) {
            let mut scope = env.clone();
            let Some(view) = self.open_case(
                &mut scope,
                indices::CaseHead::Declared(span),
                &name,
                Some(&ty),
                Some(&mut parts),
            )?
            else {
                return Ok((Pat::Never, None));
            };
            *env = scope;
            view
        } else {
            ty
        };
        let refine = matches!(mode, Scrutiny::Refine);
        let mut values = vec![];
        for (key, field) in fields {
            // Index witnesses in the declaration belong to a different
            // instance. The case opening above supplied fresh ones.
            if core::is_index(&key) {
                continue;
            }
            let v = subject.select(&key);
            let (p, nested) = if matches!(field, Pat::Record(..)) {
                let next = if let Sigma(slots) = &*view {
                    subject.tuple_field_type(slots, parts.len())
                } else if let Some((q, owner)) = self.lookup_member(&view, &key) {
                    Some(self.member_type(env, &q, &owner, subject)?)
                } else {
                    None
                }
                .ok_or_else(|| {
                    error(
                        span,
                        "invalid_field_pattern",
                        format!("unknown field '{key}'"),
                    )
                })?;
                self.declared_test(env, &Value::new(v.clone(), next), field, mode, span)?
            } else {
                env.tested(&v, field)
            };
            if refine && (tuple || case) {
                let value = matched_value(&p, nested).unwrap_or_else(|| env.subject(&v));
                values.push((key.clone(), value));
            }
            parts.push((key, p));
        }
        let value = if refine && tuple {
            Some(Record(T::named("#tuple"), values).into())
        } else if refine && case {
            Some(self.matched_case(env, subject, &view, &parts, &values, span))
        } else {
            None
        };
        Ok((Pat::Record(name, parts), value))
    }

    fn matched_case(
        &mut self,
        env: &mut Env,
        subject: &T,
        view: &T,
        fields: &[(String, Pat)],
        values: &[(String, T)],
        span: Span,
    ) -> T {
        let mut parts = vec![];
        for (key, _, _) in self.fields(view) {
            let value = values
                .iter()
                .find(|(k, _)| k == &key)
                .map_or_else(|| subject.select(&key), |(_, v)| v.clone());
            parts.push((key, value));
        }
        for (key, pat) in fields {
            if core::is_index(key)
                && key.contains(":view:")
                && let Pat::Bind(k) = pat
            {
                parts.push((key.clone(), T::local(k)));
            }
        }
        if let Some(q) = view.head()
            && let Some(bounds) = self.case_bounds.get(q).cloned()
        {
            let sub = self.member_subst_in(env, q, view);
            for (key, actual, bound) in bounds {
                if !parts.iter().any(|(k, _)| k == &key)
                    && let Ok(witness) =
                        self.bound_witness(env, &actual.sub(&sub), &bound.sub(&sub), span)
                {
                    parts.push((key, witness));
                }
            }
        }
        let value = T::from(data::constructor(view, parts));
        env.refine_case(subject, &value);
        value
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
        subject_name: Option<&str>,
    ) -> Result<(core::Alternatives, T, Purity)> {
        let mut view = env.clone();
        let subject = if subject.flow.is_pure() {
            subject.clone()
        } else {
            let slot = Slot::new(self.key("#subject"), subject.ty.clone());
            view.insert(&slot.key, &slot);
            Value::new(stable(&subject.term, slot.term()), subject.ty.clone())
        };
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
            let mut seen = BTreeSet::new();
            let (mut scope, pat, proof) =
                self.success(&view, pattern, &subject, &mut seen, span)?;
            // A guard can fail even when the pattern succeeded.
            if guard.is_none() {
                assume(&mut view, &subject.term, &pat, false);
                view.proofs.push((negative(proof), refutation()));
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
            let mut err = error(
                span,
                "non_exhaustive",
                format!("pattern set does not cover {}", subject.ty),
            );
            if branches.is_empty()
                && let Some(help) = self.empty_match_help(env, &subject, subject_name)
            {
                err = err.with_help(help);
            }
            return Err(err);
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
            arms.push((ArmHead { pattern, guards }, body.term));
        }
        self.close_coverage(&mut arms, support);
        Ok((arms, ty, flow))
    }

    fn empty_match_help(
        &self,
        env: &Env,
        subject: &Value,
        subject_name: Option<&str>,
    ) -> Option<String> {
        let ty = self.reduce(env, &subject.ty);
        let Pi(xs, purity, result) = &*ty else {
            return None;
        };
        let [param] = xs.as_slice() else {
            return None;
        };
        if !purity.is_pure() || !self.reduce(env, result).is("builtin.Empty") {
            return None;
        }
        let domain = &param.ty;
        if let Some(name) = subject_name {
            return Some(format!(
                "apply evidence of type `{domain}` to `{name}` before matching (e.g. `match {name}(proof) {{}}`)"
            ));
        }
        Some(format!(
            "apply evidence of type `{domain}` before matching (e.g. `match neg(proof) {{}}`)"
        ))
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
            arms.push(plain_arm(Pat::Bind(key), Impossible(premises).into()));
        }
    }

    // A local pattern witness may be consumed in its branch. Exposing
    // it in the inferred type or residual effects would break scope.
    pub(super) fn branch_scope(
        &self,
        outer: &Env,
        inner: &Env,
        v: &Value,
        want: Option<&T>,
        span: Span,
    ) -> Result<()> {
        for (name, binding) in inner.locals.iter() {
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

    fn default_test(&self, ty: &T, span: Span) -> Result<Pat> {
        if ty.is("builtin.Unit") {
            return Ok(Pat::Any);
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
        let value = self.infer(&ctx, &test.subject, None)?;
        value.flow.pure(test.subject.span)?;
        let pat = self.pattern(
            &mut ctx,
            &test.pattern,
            &value,
            false,
            &mut BTreeSet::new(),
            test.subject.span,
        )?;
        Ok(Predicate(vec![(pat, value.term)]).into())
    }

    fn warn_strict(&mut self, env: &Env, pat: &Pat, subject: &Expr, action: &T) {
        if !env.trusted
            && let Some(span) = late_effect(pat, subject, action)
        {
            self.report.warnings.push(error(
                span,
                "W_STRICT_CONDITION",
                "tuple conditions evaluate every component; use a nested if to skip later effects",
            ).at(env.file));
        }
    }

    // The proposition names the original decision, including any
    // transparent aliases inside tuples. Only its success environment
    // can see the equations established while checking the subpatterns.
    fn success(
        &mut self,
        before: &Env,
        pattern: &Pattern,
        value: &Value,
        seen: &mut BTreeSet<String>,
        span: Span,
    ) -> Result<(Env, Pat, T)> {
        let mut scope = before.clone();
        let pat = self.pattern(&mut scope, pattern, value, false, seen, span)?;
        let proof = before.positive(&pat, &value.term, &mut scope.proofs);
        Ok((scope, pat, proof))
    }

    fn guard(
        &mut self,
        scope: &mut Env,
        test: &ast::Test,
        seen: &mut BTreeSet<String>,
        flow: &mut Purity,
    ) -> Result<Vec<(Pat, T)>> {
        let mut value = self.infer_subject(scope, &test.subject, None)?;
        let action = value.term.clone();
        if !value.flow.is_pure() {
            let slot = Slot::new(self.key("#guard"), value.ty.clone());
            scope.insert(&slot.key, &slot);
            value.term = stable(&action, slot.term());
        }
        let (success, pat, _) =
            self.success(scope, &test.pattern, &value, seen, test.subject.span)?;
        *scope = success;
        self.warn_strict(scope, &pat, &test.subject, &action);
        flow.merge(value.flow);
        Ok(vec![(pat, action)])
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
        let mut failure = env.clone();
        let mut value = self.infer_subject(env, &test.subject, None)?;
        let mut flow = value.flow.clone();
        // The complete subject dominates both continuations. Neither proof
        // may refer to an action which would repeat its effects.
        let saved = if flow.is_pure() {
            None
        } else {
            let slot = Slot::new(self.key("#condition"), value.ty.clone());
            failure.insert(&slot.key, &slot);
            let action = value.term.clone();
            value.term = stable(&action, slot.term());
            Some((slot.key, action))
        };
        let mut seen = BTreeSet::new();
        let (mut success, pat, proof) = self.success(
            &failure,
            &test.pattern,
            &value,
            &mut seen,
            test.subject.span,
        )?;
        let action = saved.as_ref().map_or(&value.term, |(_, t)| t);
        self.warn_strict(env, &pat, &test.subject, action);
        let contra = negative(proof.clone());
        assume(&mut failure, &value.term, &pat, false);
        failure.proofs.push((contra.clone(), refutation()));
        if let Some(n) = name {
            self.world.check_local(env.check_scope(), n, yes.span)?;
            if seen.contains(n) {
                return Err(error(
                    yes.span,
                    "duplicate_parameter",
                    "evidence name already bound",
                ));
            }
            Rc::make_mut(&mut success.local_order).retain(|key| key != n);
            Rc::make_mut(&mut failure.local_order).retain(|key| key != n);
            Rc::make_mut(&mut success.locals).insert(n.into(), Value::new(Unit, proof));
            Rc::make_mut(&mut failure.locals).insert(n.into(), Value::new(refutation(), contra));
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
        let input = saved.as_ref().map_or(value.term, |(key, _)| T::local(key));
        let mut term = T::from(Match(
            input,
            vec![plain_arm(pat, good.term), plain_arm(Pat::Any, bad.term)],
        ));
        if let Some((key, action)) = saved {
            term = Let(key, action.argument(true, false), term).into();
        }
        Ok(Value::new(term, ty).with(flow))
    }
}

// A runtime component has a fresh identity, but packing it alongside a pure
// expression does not hide the latter's definition from the successful arm.
pub(super) fn stable(action: &T, saved: T) -> T {
    stable_tuple(action, &saved).unwrap_or(saved)
}

pub(super) fn stable_tuple(action: &T, saved: &T) -> Option<T> {
    let Record(ty, fields) = &**action.unblock() else {
        return None;
    };
    if !ty.is("#tuple") {
        return None;
    }
    let fields = fields
        .iter()
        .map(|(k, field)| {
            let x = match &**field {
                Argument {
                    execute: true,
                    value,
                    ..
                } => stable(value, saved.select(k)),
                _ => field.clone(),
            };
            (k.clone(), x)
        })
        .collect();
    Some(Record(ty.clone(), fields).into())
}

fn irrefutable(p: &Pat) -> bool {
    wildcard(p)
        || matches!(p, Pat::Record(tag, parts) if tag == "#tuple" && parts.iter().all(|(_, p)| irrefutable(p)))
}

fn late_effect(pattern: &Pat, x: &Expr, term: &T) -> Option<Span> {
    let (Term::Tuple(xs), Pat::Record(tag, ps), Record(_, fields)) = (&x.node, pattern, &**term)
    else {
        return None;
    };
    if tag != "#tuple" {
        return None;
    }
    let mut can_fail = false;
    for ((item, (_, p)), (_, field)) in xs.iter().zip(ps).zip(fields) {
        let inner = match &**field {
            Argument {
                execute: true,
                value,
                ..
            } => Some(value),
            _ if task::suspends(item) => Some(field),
            _ => None,
        };
        if let Some(value) = inner {
            if can_fail {
                return Some(item.span);
            }
            if let Some(span) = late_effect(p, item, value) {
                return Some(span);
            }
        }
        can_fail |= !irrefutable(p);
    }
    None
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
    T::from(Match(var.term().argument(false, true), vec![])).lambda(&[var])
}
impl Env {
    // This environment belongs to the success continuation. A later
    // field may already depend on this test, before we can reconstruct
    // the enclosing product. Binders and omitted fields add no test.
    fn tested(&mut self, subject: &T, pat: Pat) -> (Pat, Option<T>) {
        assume(self, subject, &pat, true);
        (pat, None)
    }

    // Reveal the tested constructor, with its instantiated indices. A
    // field already has an equation x = s.k. Storing s = C { k: x }
    // would make conversion chase a cycle. Leave every payload as its
    // original projection, using further tests only on demand.
    fn refine_case(&mut self, subject: &T, case: &T) {
        let (Select(..) | Call(..) | Match(..), Record(tag, fields)) = (&**subject, &**case) else {
            return;
        };
        let parts = fields
            .iter()
            .map(|(key, value)| {
                let x = if core::is_index(key) {
                    value.clone()
                } else {
                    subject.select(key)
                };
                (key.clone(), x)
            })
            .collect();
        self.facts
            .push((subject.clone(), Record(tag.clone(), parts).into()));
    }

    fn refine_subject(&mut self, subject: &T, concrete: T) {
        let Local(key) = &**subject else { return };
        let source = self.subject(subject);
        let prior = (source != *subject && !source.contains(key))
            .then(|| Subst::from([(key.clone(), source)]));
        let sub = Subst::from([(key.to_owned(), concrete.clone())]);
        self.facts.retain_mut(|(lhs, rhs)| {
            if !rhs.contains(key) {
                return true;
            }
            if lhs == subject {
                return false;
            }
            // Refining a field also refines its parent for dependent siblings.
            if matches!(&**rhs, Record(..)) && matches!(&**lhs, Local(_)) {
                *rhs = rhs.sub(&sub);
                return true;
            }
            let Local(k) = &**lhs else { return false };
            // With p = (x, y), x = p.0 would be circular. Earlier aliases
            // z = p or z = first(p) can still use the new equation.
            if !concrete.contains(k) {
                return true;
            }
            if let Some(before) = &prior {
                *rhs = rhs.sub(before);
                return true;
            }
            // A neutral projection still identifies the caller's argument.
            // Keep it for Kan dispatch only, outside conversion.
            if matches!(&**rhs, Select(..)) {
                self.kan_binders
                    .insert(k.clone(), rhs.sub(&self.kan_binders));
            }
            false
        });
        self.facts.push((subject.clone(), concrete));
    }

    // Keep each successful test before specialization turns its subject
    // into `true`. A failed product has only the refutation of the whole.
    fn positive(&self, pattern: &Pat, input: &T, proofs: &mut Vec<(T, T)>) -> T {
        let subject = self.subject(input);
        let tests = if let Some(parts) = subject.tuple_tests(pattern) {
            for (p, x) in &parts {
                self.positive(p, x, proofs);
            }
            parts
        } else {
            vec![(pattern.clone(), subject)]
        };
        let proof = T::from(Predicate(tests));
        proofs.push((proof.clone(), Unit.into()));
        proof
    }

    // Follow pure bindings before branch facts specialize the local name.
    // Do not unfold the decision itself: conversions need its original test.
    pub(super) fn subject(&self, t: &T) -> T {
        self.follow_subject(t, false)
    }

    // Discrimination may follow aliases anywhere along a projection.
    // Looking up a saved proof must instead keep its lexical receiver.
    fn test_subject(&self, t: &T) -> T {
        self.follow_subject(t, true)
    }

    fn follow_subject(&self, t: &T, follow_projections: bool) -> T {
        let mut term = t.unblock().clone();
        for (key, body) in self.facts.iter().rev() {
            if !matches!(&*term, Local(_)) {
                break;
            }
            if term == *key {
                term = body.unblock().clone();
            }
        }
        if let Select(root, projection) = &*term {
            let saved = self.follow_subject(root, follow_projections);
            if let Record(_, fields) = &*saved
                && let Some((_, value)) = fields.iter().find(|(name, _)| name == &projection.name)
            {
                return value.clone();
            }
            if follow_projections && refinable(&saved) && saved != *root {
                return Select(saved, projection.clone()).into();
            }
        }
        term
    }
}

fn assume(env: &mut Env, t: &T, p: &Pat, success: bool) {
    let subject = env.test_subject(t);
    let value: T = match p {
        Pat::Bool(b) => Bool(*b == success).into(),
        Pat::Integer(n) if success => Integer(n.clone()).into(),
        Pat::MachineInt(m) if success => MachineInt(*m).into(),
        Pat::Integer(_) | Pat::MachineInt(_) => {
            env.facts.push((
                Predicate(vec![(p.clone(), subject)]).into(),
                T::builtin("Empty"),
            ));
            return;
        }
        _ => return,
    };
    if subject != *t && !matches!(&*subject, Bool(_) | Integer(_) | MachineInt(_)) {
        env.facts.push((subject, value.clone()));
    }
    env.facts.push((t.clone(), value));
}
