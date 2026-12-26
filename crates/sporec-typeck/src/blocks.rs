//! Sequential bindings. Close steps in reverse to preserve source order.
use super::*;

enum Step {
    Bind {
        key: String,
        action: T,
        span: Span,
        pure: bool,
    },
    Pattern {
        subject: T,
        pattern: Pat,
        support: coverage::Support,
        span: Span,
    },
}

impl Checker {
    pub(super) fn block(
        &mut self,
        env: &Env,
        items: &[Statement],
        last: Option<&Expr>,
        want: Option<&T>,
    ) -> Result<Value> {
        let mut ctx = env.clone();
        let mut steps = Vec::new();
        let mut flow = Purity::default();
        let declarations = self.start_block(&mut ctx, items)?;
        // The pending obligations belong only to this block. An inner
        // block can hide a name but cannot complete an outer signature.
        let mut pending = BTreeMap::<String, (Span, Vec<String>, T)>::new();
        for item in items {
            match item {
                Statement::Decl(d) => {
                    self.declare_local(&ctx, d);
                }
                Statement::Do(e) => {
                    let v = self.infer(&ctx, e, None)?;
                    steps.push(Step::Bind {
                        key: "_".into(),
                        action: v.term.argument(!v.flow.is_pure(), false),
                        span: e.span,
                        pure: v.flow.is_pure(),
                    });
                    flow.merge(v.flow);
                }
                Statement::Let {
                    levels,
                    pattern,
                    annotation: ann,
                    initializer: init,
                } => {
                    let p = &pattern.node;
                    if let Pattern::Bind(n) = p
                        && env.receiver.is_some()
                        && env.scope.rsplit('.').next() == Some(n.as_str())
                    {
                        return Err(error(
                            init.as_ref().or(ann.as_ref()).unwrap().span,
                            "receiver_shadow",
                            "a local hides its enclosing type",
                        ));
                    }
                    let span = init.as_ref().or(ann.as_ref()).unwrap().span;
                    let mut scope = ctx.clone();
                    let mut variables = vec![];
                    for level in levels {
                        let key = self.key(level);
                        variables.push(key.clone());
                        if scope
                            .levels
                            .insert(level.clone(), Height::variable(&key))
                            .is_some()
                        {
                            return Err(error(
                                span,
                                "duplicate_level",
                                "repeated local level binder",
                            ));
                        }
                    }
                    let levels = &variables;
                    let mut ty = ann
                        .as_ref()
                        .map(|t| self.type_term(&scope, t))
                        .transpose()?;
                    let Some(e) = init else {
                        let Pattern::Bind(n) = p else {
                            return Err(error(
                                span,
                                "missing_definition",
                                "a pattern requires an initializer",
                            ));
                        };
                        if pending
                            .insert(n.clone(), (span, levels.clone(), ty.unwrap()))
                            .is_some()
                        {
                            return Err(error(
                                span,
                                "duplicate_name",
                                format!("repeated declaration of '{n}'"),
                            ));
                        }
                        ctx.pending.insert(n.clone());
                        if let Some(old) = ctx.locals.remove(n)
                            && let Local(k) = &*old.term
                        {
                            ctx.shadowed.insert(k.clone(), old);
                        }
                        if !declarations.is_empty() {
                            self.frames.insert(ctx.scope.clone(), ctx.clone());
                        }
                        continue;
                    };
                    if let Pattern::Bind(n) = p
                        && let Some((_, binders, expected)) = pending.remove(n)
                    {
                        let rename = binders
                            .iter()
                            .zip(levels)
                            .map(|(a, b)| (a.clone(), Universe(Height::variable(b)).into()))
                            .collect();
                        let expected = expected.sub(&rename);
                        if binders.len() != levels.len()
                            || ty
                                .as_ref()
                                .is_some_and(|actual| !self.equal(&scope, actual, &expected))
                        {
                            return Err(error(
                                span,
                                "incompatible_signature",
                                format!("definition of '{n}' disagrees with its signature"),
                            ));
                        }
                        ty = Some(expected);
                    }
                    let mut inherited = false;
                    let mut v = match self.infer(&scope, e, ty.as_ref()) {
                        Err(p)
                            if p.code == "erased_read" && matches!(&e.node, Term::Member(..)) =>
                        {
                            let v = self.infer(&scope.logic(), e, ty.as_ref())?;
                            v.flow.pure(e.span)?;
                            inherited = true;
                            v
                        }
                        result => result?,
                    };
                    let key = match p {
                        Pattern::Bind(n) => {
                            self.local_binder_levels(&ctx, &mut v, &mut variables);
                            let key = self.key(n);
                            let mut slot = Slot::new(key.clone(), v.ty);
                            slot.erased = inherited;
                            self.track_evidence(&ctx, &slot, pattern.span);
                            ctx.insert(n, &slot);
                            if !variables.is_empty() {
                                ctx.local_levels.insert(key.clone(), variables);
                            }
                            if v.flow.is_pure() {
                                // A closure can expose a captured family only after
                                // its caller supplies the remaining coordinates.
                                self.kan_arguments(
                                    &scope,
                                    std::slice::from_ref(&slot),
                                    std::slice::from_ref(&v.term),
                                    e.span,
                                );
                                ctx.facts.push((slot.term(), v.term.clone()));
                            } else if let Some(tuple) =
                                patterns::stable_tuple(&v.term, &slot.term())
                            {
                                ctx.facts.push((slot.term(), tuple));
                            }
                            key
                        }
                        Pattern::Any => "_".into(),
                        _ => {
                            // A binding has no failure continuation. Use the ordinary
                            // match proof (including its erased residual premises).
                            let mut inner = ctx.clone();
                            let subject = if v.flow.is_pure() {
                                v.term.clone()
                            } else {
                                patterns::stable(&v.term, T::local(&self.key("#subject")))
                            };
                            let pat = self.pattern(
                                &mut inner,
                                p,
                                &Value::new(subject, v.ty.clone()),
                                inherited,
                                &mut BTreeSet::new(),
                                e.span,
                            )?;
                            let Some(support) =
                                self.coverage(&ctx, &v.ty, std::slice::from_ref(&pat))?
                            else {
                                return Err(error(
                                    e.span,
                                    "non_exhaustive",
                                    "this binding pattern can fail",
                                ));
                            };
                            let mut keys = vec![];
                            pat.binders(&mut keys);
                            for k in keys {
                                self.let_bindings.insert(k, T::local("#out-of-scope"));
                            }
                            ctx = inner;
                            if !declarations.is_empty() {
                                self.frames.insert(ctx.scope.clone(), ctx.clone());
                            }
                            steps.push(Step::Pattern {
                                subject: v.term,
                                pattern: pat,
                                support,
                                span,
                            });
                            flow.merge(v.flow);
                            continue;
                        }
                    };
                    if key != "_" {
                        self.let_bindings
                            .insert(key.clone(), T::local("#out-of-scope"));
                        if !declarations.is_empty() {
                            self.frames.insert(ctx.scope.clone(), ctx.clone());
                        }
                    }
                    steps.push(Step::Bind {
                        key,
                        action: v.term.argument(!v.flow.is_pure(), inherited),
                        span,
                        pure: v.flow.is_pure(),
                    });
                    flow.merge(v.flow);
                }
            }
        }
        if let Some((n, (span, _, _))) = pending.into_iter().min_by_key(|(_, p)| p.0.start) {
            return Err(error(
                span,
                "missing_definition",
                format!("missing initializer for '{n}'"),
            ));
        }
        self.declarations(declarations)?;
        let mut v = if let Some(x) = last {
            self.infer(&ctx, x, want)?
        } else {
            Value::new(Unit, T::builtin("Unit"))
        };
        v.flow.merge(flow);
        for step in steps.into_iter().rev() {
            let escapes =
                |key: &str| key != "_" && (v.ty.free(key) || v.flow.iter().any(|x| x.free(key)));
            v.term = match step {
                Step::Bind {
                    key,
                    action,
                    span,
                    pure,
                } => {
                    if escapes(&key) {
                        if !pure {
                            return Err(error(
                                span,
                                "escaping_index",
                                "a local effectful index escapes",
                            ));
                        }
                        let sub = Subst::from([(key.clone(), action.clone())]);
                        v.ty = v.ty.sub(&sub);
                        v.flow = v.flow.sub(&sub);
                    }
                    Let(key, action, v.term)
                }
                Step::Pattern {
                    subject,
                    pattern,
                    support,
                    span,
                } => {
                    let mut keys = vec![];
                    pattern.binders(&mut keys);
                    if keys.iter().any(|k| escapes(k)) {
                        return Err(error(
                            span,
                            "escaping_index",
                            "a pattern witness escapes the block",
                        ));
                    }
                    let mut arms = vec![plain_arm(pattern, v.term)];
                    self.close_coverage(&mut arms, support);
                    Match(subject, arms)
                }
            }
            .into()
        }
        v.term = Block(v.term).into();
        Ok(v)
    }
}
