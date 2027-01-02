use super::*;

/// Independent inference determines overload selection. Keep the checked
/// term, flow and binding identities for the chosen ordinary application.
struct CallSite<'a> {
    node: &'a Expr,
    args: &'a [Expr],
    expected: Option<&'a T>,
    explicit: &'a [Expr],
    principal: Vec<Value>,
}

impl Value {
    // A call or tuple can use a saved value in later types. A pending
    // action cannot stand for the value it will eventually produce.
    pub(super) fn bind_argument(
        &self,
        sub: &mut Subst,
        p: &Slot,
        later: &[Slot],
        output: Option<(&T, &Purity)>,
        span: Span,
    ) -> Result<()> {
        if p.key == "_" {
            return Ok(());
        }
        if !self.flow.is_pure()
            && (later.iter().any(|slot| slot.ty.contains(&p.key))
                || output.is_some_and(|(result, purity)| {
                    result.contains(&p.key) || purity.iter().any(|l| l.contains(&p.key))
                }))
        {
            return Err(error(
                span,
                "unstable_index",
                "bind the result before using it as an index",
            ));
        }
        sub.insert(p.key.clone(), self.term.clone());
        Ok(())
    }
}

impl Checker {
    pub(super) fn application(
        &mut self,
        env: &Env,
        x: &Expr,
        f: &Expr,
        args: &[Expr],
        want: Option<&T>,
    ) -> Result<Value> {
        let (base, explicit) = data::split_args(f);
        if let Some(targets) = self.named_choice(env, f)? {
            return self.dispatch(env, x, targets, args, want);
        }
        let mut target = self.infer(env, base, None)?;
        if target.ty.function().is_none()
            && !matches!(&*self.reduce(env, &target.ty), Forall(..) | Pi(..))
            && let Some(v) = self.interpret(env, &target, Kind::AsFn, f.span)?
        {
            target = v;
        }
        self.apply(
            env,
            target,
            CallSite {
                node: x,
                args,
                expected: want,
                explicit,
                principal: vec![],
            },
        )
    }

    fn apply(&mut self, env: &Env, target: Value, site: CallSite<'_>) -> Result<Value> {
        let CallSite {
            node: x,
            args,
            expected: want,
            explicit,
            principal,
        } = site;
        let mut prepared: Vec<_> = principal.into_iter().map(Some).collect();
        prepared.resize_with(args.len(), || None);
        // Candidate collection may read only signatures to break cycles.
        // Load the chosen body before conversion or emitting a call.
        if let Some(q) = self.direct_name(&target.term)
            && self.world.defs.contains_key(q)
            && !self.report.image.definitions.contains_key(q)
        {
            self.definition(q)?;
        }
        let head = self.reduce(env, &target.ty);
        let (implicit, arrow) = match &*head {
            Forall(ps, r) => (ps.as_slice(), self.whnf(r)),
            _ => (&[][..], head.clone()),
        };
        let mut inputs = self.static_args(env, implicit, explicit, x.span, false)?;
        // Preserve a known protocol even when the continuation's result
        // is still inferred. The final payload gets its own fresh meta.
        if let Term::Apply(f, _) = &x.node
            && f.name().is_some_and(|n| n.starts_with("#Task."))
            && let Some(protocol) = &env.task_protocol
        {
            inputs[..2].clone_from_slice(protocol);
        }
        let instance = bind(implicit, &inputs);
        let arrow = if let Some(n) = self.direct_name(&target.term)
            && let Some(r) = self.necessary.get(n)
            && let Pi(xs, _, b) = &*arrow
        {
            T::from(Pi(xs.clone(), r.clone(), b.clone()))
        } else {
            arrow
        };
        let arrow = arrow.sub(&instance);
        let Pi(slots, purity, result) = &*arrow else {
            return Err(error(
                x.span,
                "not_callable",
                format!("{} is not callable", target.ty),
            ));
        };
        if slots.len() != args.len() {
            return Err(error(
                x.span,
                "arity",
                format!("expected {} arguments, got {}", slots.len(), args.len()),
            ));
        }
        let mut constraints = solve::Constraints::default();
        let mut subst = Subst::new();
        let mut values = vec![];
        let mut flow = target.flow;
        // Expected results may determine empty containers and higher-order
        // inputs. They never participate in selecting an overload.
        if let Some(expected) = want
            && result.open()
            && !expected.open()
        {
            self.collect_constraint(env, result, expected, &mut constraints, x.span)?;
        }
        // Empty literals and omitted lambda domains can be constrained by
        // a later operand. Gather independent information without evaluating it.
        if args.iter().any(|a| {
            matches!(&a.node, Term::Lambda { .. } | Term::Dimension { .. })
                || matches!(&a.node,Term::List(xs) if xs.is_empty())
        }) {
            for ((p, a), cache) in slots.iter().zip(args).zip(&mut prepared) {
                if p.ty.open() && !matches!(&a.node, Term::List(..) | Term::Lambda { .. }) {
                    if cache.is_none() {
                        *cache = self.infer(env, a, None).ok();
                    }
                    if let Some(v) = cache {
                        self.collect_constraint(env, &p.ty, &v.ty, &mut constraints, a.span)?;
                    }
                }
            }
        }
        for (i, (p, a)) in slots.iter().zip(args).enumerate() {
            let pattern = p.ty.sub(&subst);
            let expected = pattern.solved(&constraints.terms);
            let mut scope = env.clone();
            scope.static_position |= p.erased;
            let needs_hint = matches!(
                &a.node,
                Term::Lambda { .. } | Term::List(_) | Term::Hole(_) | Term::Dimension { .. }
            );
            let v = if let Some(v) = prepared[i].take() {
                v
            } else if pattern.open() && !needs_hint {
                self.infer(&scope, a, None)?
            } else if pattern.open() {
                self.synth(&scope, a, Some(&expected))?
            } else {
                self.infer(&scope, a, Some(&expected))?
            };
            if pattern.open()
                && (expected.open()
                    || self
                        .adapt_cube(env, &v, &v.ty, &expected, a.span)?
                        .is_none())
            {
                self.collect_constraint(env, &pattern, &v.ty, &mut constraints, a.span)?;
            }
            if p.erased && !v.flow.is_pure() && !env.static_position {
                self.infer(env, a, Some(&pattern.solved(&constraints.terms)))?;
            }
            v.bind_argument(
                &mut subst,
                p,
                &slots[i + 1..],
                Some((result, purity)),
                a.span,
            )?;
            flow.merge(v.flow.clone());
            values.push(v);
        }
        constraints.solve_purity()?;
        let solved = constraints.terms;
        let inputs = inputs.iter().map(|v| v.solved(&solved)).collect::<Vec<_>>();
        if inputs.iter().any(T::open) {
            return Err(error(
                x.span,
                "ambiguous_argument",
                format!("cannot infer all implicit arguments of {}", target.term),
            ));
        }
        let resolved = bind(implicit, &inputs);
        for ((p, v), arg) in implicit
            .iter()
            .zip(&inputs)
            .zip(explicit.iter().map(Some).chain(std::iter::repeat(None)))
        {
            if arg.is_none_or(|a| matches!(a.node, Term::Hole(false))) && !p.upper {
                self.inferred_input(env, v, &p.ty.sub(&resolved), x.span)?;
            }
        }
        let mut completed = vec![];
        let mut instantiated = Subst::new();
        for ((p, a), v) in slots.iter().zip(args).zip(values) {
            let ty = p.ty.sub(&instantiated).solved(&solved);
            let v = self.expect(env, v, &ty, a)?;
            if p.key != "_" {
                instantiated.insert(p.key.clone(), v.term.clone());
            }
            completed.push(v.term.argument(!v.flow.is_pure(), p.erased));
        }
        let ty = self.resolve_levels(&self.whnf(&result.sub(&instantiated).solved(&solved)));
        flow.merge(purity.sub(&instantiated).sub(&solved));
        let callee = self.instantiate(env, &target.term, implicit, inputs, x.span)?;
        self.kan_call(env, &callee, false, slots, &completed, x.span);
        Ok(Value::new(callee.call(completed), ty).with(flow))
    }

    pub(super) fn operator(
        &mut self,
        env: &Env,
        x: &Expr,
        op: &str,
        args: &[Expr],
        want: Option<&T>,
    ) -> Result<Value> {
        if let (core::SUBTYPE, [source, target]) = (op, args) {
            let from = self.type_term(env, source)?;
            let to = self.type_term(env, target)?;
            self.unify_levels(env, &from, &to, x.span)?;
            if let Some(bounds) = &mut self.layout_bounds {
                bounds.push((env.clone(), from.clone(), to.clone(), x.span));
            } else {
                self.require_bound(env, &from, &to, x.span)?;
            }
            let relation = T::from(Nominal(op.into(), vec![from, to]));
            let h = self.height(env, &relation);
            return Ok(Value::new(relation, Universe(h)));
        }
        if matches!(op, "~=" | "~~") && args.len() == 2 {
            let a = self.infer(&env.logic(), &args[0], None)?;
            let b = self.infer(&env.logic(), &args[1], Some(&a.ty))?;
            a.flow.pure(x.span)?;
            b.flow.pure(x.span)?;
            let h = self.height(env, &a.ty);
            let name = if op == "~=" {
                "builtin.Id"
            } else {
                self.require_kan(env, &a.ty, x.span);
                "builtin.Path"
            };
            return Ok(Value::new(
                Nominal(name.into(), vec![a.ty, a.term, b.term]),
                Universe(h),
            ));
        }
        let name = world::operator(op, args.len() == 1);
        let resolved = self.world.resolve(&env.scope, &name);
        if op == "-"
            && args.len() == 1
            && resolved.as_deref() == Some("builtin.prefix:-")
            && let Term::Number(raw) = &args[0].node
            && args[0].span.start == x.span.start + 1
            && numeric::has_machine_literal_suffix(raw)
        {
            return Ok(match numeric::parse_number_literal(raw, true, x.span)? {
                numeric::ParsedLiteral::Int(k) => Value::new(Integer(k), T::builtin("Int")),
                numeric::ParsedLiteral::Rat(r) => Value::new(Rational(r), T::builtin("Rat")),
                numeric::ParsedLiteral::MachineInt(m) => {
                    Value::new(MachineInt(m), T::named(m.ty_name()))
                }
                numeric::ParsedLiteral::Float(f) => Value::new(Float(f), T::named(f.ty_name())),
            });
        }
        let choice = if let Some(q) = resolved {
            self.choices(&q, None)?
        } else {
            let mut err = error(x.span, "unknown_operator", format!("unregistered '{op}'"));
            let help = match op {
                "&&" => Some(
                    "Spore does not predefine `&&`; use nested `if a { b } else { false }` (or `if a, b { ... }` for pure conditions)",
                ),
                "||" => Some("Spore does not predefine `||`; use `if a { true } else { b }`"),
                "!" => Some("Spore does not predefine `!`; use `if cond { false } else { true }`"),
                _ => None,
            };
            if let Some(help) = help {
                err = err.with_help(help);
            }
            return Err(err);
        };
        self.dispatch(env, x, choice, args, want)
    }

    fn named_choice(&mut self, env: &Env, x: &Expr) -> Result<Option<Choice>> {
        let Some((q, alias)) = self.member_path(env, x)? else {
            return Ok(None);
        };
        if !self
            .world
            .defs
            .get(&q)
            .is_some_and(|d| d.item.kind == Kind::Overload)
        {
            return Ok(None);
        }
        if !self.world.visible(&q, &env.scope) {
            return Err(error(x.span, "private_member", format!("'{q}' is private")));
        }
        if matches!(&x.node, Term::Specialize(..)) {
            return Err(error(
                x.span,
                "overload_value",
                "sets do not take implicit arguments",
            ));
        }
        let owner = self.applied_owner(env, x, alias)?;
        Ok(Some(self.choices(
            &q,
            owner.as_ref().map(|view| (env, view, x.span)),
        )?))
    }

    pub(super) fn choices(&mut self, q: &str, owner: Option<(&Env, &T, Span)>) -> Result<Choice> {
        let d = self.world.defs[q].clone();
        if !self.resolving.insert(q.into()) {
            return Err(d.error("cyclic_overload", "recursive notation"));
        }
        let mut env = self.enclosing(&d);
        if self
            .world
            .defs
            .get(&d.scope)
            .is_some_and(|p| matches!(p.item.kind, Kind::Type | Kind::Case))
        {
            let h = self.header(&d.scope)?;
            env = h.env;
            env.scope = d.scope.clone();
        }
        let result = self.in_scope(&d.scope, |c| c.check_overload(&env, &d.item));
        self.resolving.remove(q);
        let mut set = result?;
        if let Some((call_env, view, span)) = owner {
            let subst = self.instance_substitution(call_env, q, view, span)?;
            if !subst.is_empty() {
                for v in &mut set.targets {
                    v.ty = self.resolve_levels(&self.resolve_levels(&v.ty).sub(&subst));
                    v.term = self.resolve_levels(&self.resolve_levels(&v.term).sub(&subst));
                }
                self.distinct(&env, &set.targets, d.span())?;
            }
        }
        Ok(set)
    }

    pub(super) fn check_overload(&mut self, env: &Env, d: &Item) -> Result<Choice> {
        let set = if let Some(e) = &d.body {
            if let Some(set) = self.named_choice(env, e)? {
                set
            } else {
                Choice {
                    targets: vec![self.infer(env, e, None)?],
                    overloaded: false,
                }
            }
        } else {
            let mut targets = vec![];
            for e in &d.candidates {
                targets.push(self.infer(env, e, None)?);
            }
            Choice {
                targets,
                overloaded: true,
            }
        };
        for v in &set.targets {
            let Some((xs, _, _)) = v.ty.function() else {
                return Err(error(
                    d.name.span,
                    "invalid_candidate",
                    "a call target must be a function",
                ));
            };
            if let Some((fixity, _)) = &d.fixity
                && xs.len() != if *fixity == ast::Fixity::Prefix { 1 } else { 2 }
            {
                return Err(error(
                    d.name.span,
                    "operator_arity",
                    "operator arity does not match candidate",
                ));
            }
            if set.overloaded {
                let generics = match &*v.ty {
                    Forall(gs, _) => gs.as_slice(),
                    _ => &[],
                };
                for (i, p) in xs.iter().enumerate() {
                    if p.ty.open()
                        || generics
                            .iter()
                            .chain(&xs[..i])
                            .any(|s| s.key != "_" && p.ty.contains(&s.key))
                    {
                        return Err(error(
                            d.name.span,
                            "dependent_candidate",
                            "overload inputs must be fixed at declaration",
                        ));
                    }
                }
            }
        }
        self.distinct(env, &set.targets, d.name.span)?;
        Ok(set)
    }

    fn distinct(&self, env: &Env, targets: &[Value], span: Span) -> Result<()> {
        for (i, v) in targets.iter().enumerate() {
            let (a, _, _) = v.ty.function().unwrap();
            for prev in &targets[..i] {
                let (b, _, _) = prev.ty.function().unwrap();
                if a.len() == b.len() && a.iter().zip(b).all(|(x, y)| self.equal(env, &x.ty, &y.ty))
                {
                    return Err(error(
                        span,
                        "duplicate_candidate",
                        "indistinguishable overload inputs",
                    ));
                }
            }
        }
        Ok(())
    }

    fn dispatch(
        &mut self,
        env: &Env,
        x: &Expr,
        set: Choice,
        args: &[Expr],
        want: Option<&T>,
    ) -> Result<Value> {
        let mut site = CallSite {
            node: x,
            args,
            expected: want,
            explicit: &[],
            principal: vec![],
        };
        if !set.overloaded {
            return self.apply(env, set.targets.into_iter().next().unwrap(), site);
        }
        let mut needs_erasure = vec![];
        for (i, a) in args.iter().enumerate() {
            let v = match self.infer(env, a, None) {
                Err(e) if e.code == "erased_read" => {
                    needs_erasure.push((i, e));
                    self.infer(&env.logic(), a, None)?
                }
                other => other?,
            };
            site.principal.push(v);
        }
        let mut targets = set.targets;
        let mut matches = vec![];
        // Select on whole input groups. Only apply() may ask for evidence.
        for accepts in [Self::equal, Self::compatible, Self::accepts_base] {
            for (i, v) in targets.iter().enumerate() {
                let (xs, _, _) = v.ty.function().unwrap();
                if xs.len() == args.len()
                    && xs
                        .iter()
                        .zip(&site.principal)
                        .all(|(p, a)| accepts(self, env, &a.ty, &p.ty))
                {
                    matches.push(i);
                }
            }
            if !matches.is_empty() {
                break;
            }
        }
        if matches.len() != 1 {
            let mut err = error(
                x.span,
                "ambiguous_overload",
                format!(
                    "{} matching candidates for {:?}",
                    matches.len(),
                    site.principal
                        .iter()
                        .map(|v| v.ty.to_string())
                        .collect::<Vec<_>>()
                ),
            );
            if matches.is_empty() && !targets.is_empty() {
                let mut signatures = vec![];
                for target in &targets {
                    let Some((xs, _, _)) = target.ty.function() else {
                        continue;
                    };
                    let sig = format!(
                        "({})",
                        xs.iter()
                            .map(|p| p.ty.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    if !signatures.contains(&sig) {
                        signatures.push(sig);
                    }
                }
                if !signatures.is_empty() {
                    err = err.with_help(format!(
                        "registered candidate signatures accept: {}",
                        signatures.join(", ")
                    ));
                }
            }
            return Err(err);
        }
        let chosen = targets.swap_remove(matches[0]);
        let (params, _, _) = chosen.ty.function().unwrap();
        for (i, e) in needs_erasure {
            if !params[i].erased {
                return Err(e);
            }
        }
        self.apply(env, chosen, site)
    }
}
