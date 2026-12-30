use super::*;
use world::{callable, container, instance};

impl Checker {
    pub(super) fn finish(&mut self, session: Option<&mut CheckSession>) -> Result<Report> {
        let keys = self.world.defs.keys().cloned().collect::<Vec<_>>();
        self.declarations(keys)?;
        for (q, h) in &self.headers {
            let d = &self.world.defs[q];
            if !d.trusted
                && h.generics
                    .iter()
                    .any(|p| p.ty.solved(&self.input_kinds).open())
            {
                return Err(d.error(
                    "ambiguous_input",
                    "cannot infer the constraint of an implicit parameter",
                ));
            }
        }
        self.check_variance()?;
        self.check_positivity()?;
        for d in std::mem::take(&mut self.world.assertions) {
            self.in_scope(&d.scope, |c| c.assertion(&d))
                .map_err(|e| e.at(d.file))?;
        }
        self.analyze(session)?;
        self.check_carriers()?;
        self.quantities()?;
        self.implicit_warnings();
        self.report
            .warnings
            .extend(std::mem::take(&mut self.unused_evidence).into_values());
        self.report.warnings.sort_by_key(|p| (p.file, p.span.start));
        self.report
            .warnings
            .dedup_by(|a, b| a.file == b.file && a.span == b.span && a.code == b.code);
        let mut report = std::mem::take(&mut self.report);
        self.close_levels(&mut report)?;
        Ok(report)
    }

    fn assertion(&mut self, d: &Decl) -> Result<()> {
        let mut env = self.enclosing(d).logic();
        for n in &d.item.levels {
            env.levels.insert(n.clone(), Height::variable(n));
        }
        self.params(&mut env, &d.item.generics, true)?;
        let ty = self.type_term(&env, d.item.annotation.as_ref().unwrap())?;
        let t = d.item.body.as_ref().unwrap();
        let v = self.infer(&env, t, None)?;
        self.unify_levels(&env, &v.ty, &ty, t.span)
            .map_err(|e| e.at(d.file))?;
        if !self.compatible(&env, &v.ty, &ty) {
            return Err(self.problem(t, &ty, &v.ty).at(d.file));
        }
        Ok(())
    }

    pub(super) fn declarations(&mut self, mut keys: Vec<String>) -> Result<()> {
        keys.sort_by_key(|n| {
            let d = &self.world.defs[n];
            (d.file, d.span().start)
        });
        // Check data before consumers. Forward references use the same table
        // and trigger lazy header formation, never a placeholder definition.
        // A header may query a later type's parents or projections. Nested
        // declarations share the queue until the outer layouts are ready.
        let outermost = self.layout_bounds.is_none();
        self.layout_bounds.get_or_insert_default();
        for q in &keys {
            let d = &self.world.defs[q];
            if matches!(d.item.kind, Kind::Type | Kind::Case) {
                self.header(q)?;
            }
        }
        for q in &keys {
            let d = &self.world.defs[q];
            // The interpreter needs the standard constructors' layout too.
            // Literal sugar can build them without a member lookup.
            if matches!(d.item.kind, Kind::Type | Kind::Case) {
                let file = d.file;
                self.layout(q).map_err(|e| e.at(file))?;
            }
        }
        if outermost && let Some(bounds) = self.layout_bounds.take() {
            for (env, from, to, span) in bounds {
                self.in_scope(&env.scope, |c| c.require_bound(&env, &from, &to, span))
                    .map_err(|e| e.at(env.file))?;
            }
        }
        for q in &keys {
            let d = &self.world.defs[q];
            if !d.trusted && matches!(d.item.kind, Kind::Type | Kind::Case) {
                let file = d.file;
                self.in_scope(q, |c| c.validate_layout(q))
                    .map_err(|e| e.at(file))?;
            }
        }
        for q in &keys {
            let d = self.world.defs[q].clone();
            if d.trusted {
                continue;
            }
            if instance(d.item.kind) {
                self.record_instance_member(d.file, d.span(), q);
            }
            let r = match d.item.kind {
                Kind::Fn
                | Kind::Method
                | Kind::Static
                | Kind::Property
                | Kind::Field
                | Kind::AsType
                | Kind::AsFn => self.definition(q).map(|_| ()),
                Kind::Operator | Kind::Overload => self.choices(q, None).map(|_| ()),
                _ => Ok(()),
            };
            r.map_err(|e| e.at(d.file))?;
        }
        Ok(())
    }

    pub(super) fn header(&mut self, q: &str) -> Result<Header> {
        if let Some(h) = self.headers.get_mut(q) {
            if h.generics.iter().any(|p| p.ty.open()) {
                h.generics = sub_slots(&h.generics, &self.input_kinds);
            }
            return Ok(h.clone());
        }
        let d = self.world.defs[q].clone();
        if !self.declaring.insert(q.into()) {
            return Err(d.error("recursive_signature", format!("cyclic signature of {q}")));
        }
        self.capture_frame(q, &d);
        let result = self.in_scope(&d.scope, |c| c.complete_header(q, &d));
        self.declaring.remove(q);
        let header = result?;
        if container(d.item.kind) {
            self.image_mut()
                .types
                .insert(q.into(), header.generics.clone());
        }
        self.headers.insert(q.into(), header.clone());
        Ok(header)
    }

    /// A forward declaration and its implementation may use different
    /// binder names or the equivalent fn/static spelling. Elaborate each
    /// in its own scope, then compare both full telescopes. Reusing the
    /// declaration's locals for the body would silently drop annotations.
    fn complete_header(&mut self, q: &str, d: &Decl) -> Result<Header> {
        let signature = self
            .make_header(q, d)
            .map_err(|e| e.at(d.contract_file()))?;
        let Some((_, declared)) = &d.signature else {
            return Ok(signature);
        };
        let mismatch = || {
            d.error(
                "incompatible_signature",
                format!("definition of '{q}' disagrees with its signature"),
            )
        };
        let levels = declared
            .levels
            .iter()
            .zip(&d.item.levels)
            .map(|(a, b)| (a.clone(), Universe(Height::variable(b)).into()))
            .collect();
        let expected = signature
            .ty(callable(declared.kind))
            .ok_or_else(mismatch)?
            .sub(&levels);
        let mut definition = d.clone();
        definition.signature = None;
        let mut h = self.make_header(q, &definition).map_err(|e| e.at(d.file))?;
        let function = callable(d.item.kind);
        if h.result.is_none() {
            let mut result = self.whnf(&expected);
            if !h.generics.is_empty() {
                let Forall(ps, out) = &*result else {
                    return Err(mismatch());
                };
                if ps.len() != h.generics.len() {
                    return Err(mismatch());
                }
                result = out.sub(&bind(
                    ps,
                    &h.generics.iter().map(Slot::term).collect::<Vec<_>>(),
                ));
            }
            if function {
                let arrow = self.whnf(&result);
                let Pi(ps, purity, out) = &*arrow else {
                    return Err(mismatch());
                };
                if ps.len() != h.params.len() {
                    return Err(mismatch());
                }
                let names = bind(ps, &h.params.iter().map(Slot::term).collect::<Vec<_>>());
                h.purity = purity.iter().map(|t| t.sub(&names)).collect();
                result = out.sub(&names);
            }
            h.result = Some(result);
        }
        let actual = h.ty(function).ok_or_else(mismatch)?;
        self.unify_levels(&h.env, &actual, &expected, d.span())
            .map_err(|_| mismatch())?;
        if !self.directly_compatible(&h.env, &actual, &expected)
            || !self.directly_compatible(&h.env, &expected, &actual)
        {
            return Err(mismatch());
        }
        Ok(h)
    }

    fn make_header(&mut self, q: &str, d: &Decl) -> Result<Header> {
        let item = d.contract();
        let mut env = self.enclosing(d);
        let mut generics = vec![];
        if instance(item.kind)
            || item.kind == Kind::Case
            || self
                .world
                .defs
                .get(&d.scope)
                .is_some_and(|p| matches!(p.item.kind, Kind::Type | Kind::Case))
        {
            let parent = self.header(&d.scope)?;
            env = parent.env;
            env.scope = d.scope.clone();
            env.owner = None;
            env.file = d.file;
            if !matches!(item.kind, Kind::Case | Kind::Field | Kind::Type) {
                // A member can use a path without requiring it of every instance of its owner.
                for p in &parent.generics {
                    env.kan_binders
                        .insert(p.key.clone(), T::local(&self.key("kan")));
                }
            }
            if item.kind == Kind::Case {
                generics = parent.generics;
            } else if instance(item.kind) {
                let owner = self.generic_view(&d.scope, &parent.generics);
                // Open Self carries the declaring view as an upper bound.
                // A constructor for the bound cannot manufacture a subtype.
                let ty = if matches!(item.kind, Kind::Property | Kind::Method) {
                    let key = format!("{}#Self", d.scope);
                    env.kan_binders
                        .insert(key.clone(), T::local(&self.key("kan")));
                    let level = self.height(&env, &owner);
                    env.bounds.insert(key.clone(), owner);
                    let ty = T::local(&key);
                    Rc::make_mut(&mut env.locals)
                        .insert("Self".into(), Value::new(ty.clone(), Universe(level)));
                    ty
                } else {
                    owner
                };
                let receiver = Value::new(T::local(&format!("{}#self", d.scope)), ty);
                if item.kind != Kind::Field {
                    Rc::make_mut(&mut env.locals).insert("self".into(), receiver.clone());
                }
                env.receiver = Some(receiver);
            }
        }
        env.file = d.contract_file();
        for n in &item.levels {
            if env.levels.insert(n.clone(), Height::variable(n)).is_some() {
                return Err(d.error("duplicate_level", "repeated level binder"));
            }
        }
        if matches!(item.kind, Kind::Type | Kind::Case) {
            env.owner = Some(q.to_owned());
        }
        generics.extend(self.constrained_params(
            &mut env,
            &item.generics,
            true,
            &item.constraints,
        )?);
        let params = self.params(&mut env, &item.params, false)?;
        if item.body.is_some() {
            for (i, (param, slot)) in item.params.iter().zip(&params).enumerate() {
                if !params[i + 1..]
                    .iter()
                    .any(|later| later.ty.contains(&slot.key))
                {
                    self.track_evidence(&env, slot, param.name.span);
                }
            }
        }
        let purity = self.purity(&env, &item.purity)?;
        let mut result = item
            .annotation
            .as_ref()
            .map(|t| self.type_term(&env, t))
            .transpose()?;
        if item.source == Source::Axiom
            && let Some(ty) = &result
        {
            self.check_axiom_result(d, ty)?;
        }
        if matches!(item.kind, Kind::Type | Kind::Case) {
            if let Some(r) = &result
                && !matches!(&**r, Universe(_))
            {
                return Err(d.error("E_TYPE_UNIVERSE", "a type header requires a universe"));
            }
            for (s, upper, t) in &item.constraints {
                if !upper && data::split_args(s).0.name() == Some(item.name.node.as_str()) {
                    let r = self.type_term(&env, t)?;
                    if !matches!(&*r, Universe(_)) {
                        return Err(d.error("E_TYPE_UNIVERSE", "a type requires a universe"));
                    }
                    if let (Some(Universe(previous)), Universe(level)) = (result.as_deref(), &*r) {
                        self.equate_levels(previous, level, t.span)?;
                    }
                    result = Some(r);
                }
            }
        }
        let generics = sub_slots(&generics, &self.input_kinds);
        Ok(Header {
            env,
            generics,
            params,
            purity,
            result,
        })
    }

    fn check_axiom_result(&self, d: &Decl, ty: &T) -> Result<()> {
        // Only returned functions are supplied by the axiom, not its inputs.
        let mut result = ty.clone();
        // Recursive type computations have not yet passed termination checking.
        for _ in 0..4096 {
            match &*self.whnf(&result) {
                Pi(_, p, _) if !p.is_pure() => {
                    return Err(d.error(
                        "E_AXIOM_PURITY",
                        "an axiom cannot supply a non-pure callable",
                    ));
                }
                Pi(_, _, out) | Forall(_, out) => result = out.clone(),
                _ => return Ok(()),
            }
        }
        Err(d.error(
            "E_AXIOM_PURITY",
            "cannot establish purity of the axiom result",
        ))
    }

    pub(super) fn definition(&mut self, q: &str) -> Result<T> {
        if let Some(def) = self.report.image.definitions.get(q) {
            return Ok(def.ty.clone());
        }
        self.in_scope(world::outer(q), |c| c.check_definition(q))
    }

    fn check_definition(&mut self, q: &str) -> Result<T> {
        let d = self.world.defs[q].clone();
        let mut h = self.header(q)?;
        let callable = callable(d.item.kind);
        if callable {
            self.report.image.functions.insert(q.to_owned());
        }
        let declared = h.ty(callable);
        if !self.resolving.is_empty()
            && callable
            && let Some(ty) = declared.clone()
        {
            return Ok(ty);
        }
        if self.processing.contains(q) {
            if let Some(ty) = declared {
                return Ok(ty);
            }
            if let Some(ty) = self.report.signatures.get(q) {
                return Ok(ty.clone());
            }
            return Err(d.error(
                "recursive_result",
                format!("recursive definition '{q}' needs a result type"),
            ));
        }
        if d.item.source == Source::Axiom {
            self.report.image.assumptions.insert(q.to_owned());
        }
        if d.item.body.is_none() {
            let ty = declared
                .ok_or_else(|| d.error("missing_type", format!("missing type for '{q}'")))?;
            if d.item.source == Source::Axiom
                || (!d.trusted && d.item.kind == Kind::Fn && !self.local_scope(&d.scope))
            {
                self.report.image.trust.insert(
                    q.into(),
                    core::TrustSite {
                        file: d.file,
                        span: d.span(),
                        source: d.item.source,
                        ty: ty.clone(),
                    },
                );
            }
            if !d.trusted && !self.local_scope(&d.scope) {
                self.report.signatures.insert(q.into(), ty.clone());
            }
            return Ok(ty);
        }
        let predicted = self
            .inferred
            .get(q)
            .map(|(old, purity)| {
                let sub = bind(old, &h.generics.iter().map(Slot::term).collect::<Vec<_>>());
                purity.sub(&sub)
            })
            .unwrap_or_default();
        if declared.is_none()
            && callable
            && let Some(ty) = result_constraint(d.item.body.as_ref().unwrap())
        {
            self.report.signatures.insert(
                q.into(),
                T::from(Pi(h.params.clone(), predicted.clone(), ty)).abstract_over(&h.generics),
            );
        }
        self.processing.insert(q.to_owned());
        let v = self.body(q, &d, &h);
        self.processing.remove(q);
        let mut v = v.map_err(|e| e.at(d.file))?;
        v.flow.merge(predicted);
        let inferred_signature = d.item.kind == Kind::Static
            && h.result.is_none()
            && matches!(&*v.ty, Pi(..) | Forall(..));
        if inferred_signature || h.generics.iter().any(|p| p.ty.open()) {
            h.generics = sub_slots(&h.generics, &self.input_kinds);
            if inferred_signature {
                h.result = Some(v.ty.clone());
            }
            self.headers.insert(q.into(), h.clone());
        }
        let mut ty = if callable {
            let purity = if h.result.is_some() {
                h.purity.clone()
            } else {
                v.flow.clone()
            };
            T::from(Pi(h.params.clone(), purity, v.ty.clone()))
        } else {
            v.ty.clone()
        };
        ty = ty.abstract_over(&h.generics);
        let mut body = if callable {
            v.term.lambda(&h.params)
        } else {
            v.term
        };
        if !h.generics.is_empty() {
            body = body.implicit_lambda(&h.generics)
        }
        if instance(d.item.kind) {
            body = body.lambda(&[h.receiver_slot()]);
            if d.item.kind != Kind::Field {
                self.image_mut()
                    .methods
                    .insert((d.scope.clone(), world::local_name(&d.item)), q.to_owned());
            }
        }
        let body = self.close_body(q, body)?;
        if !d.trusted && !self.local_scope(&d.scope) {
            self.report.signatures.insert(q.into(), self.whnf(&ty));
        }
        self.summaries.insert(q.into(), v.flow);
        let definition = core::Definition {
            levels: self.level_parameters(q, &h),
            ty: ty.clone(),
            // Conversion can instantiate this body before close_levels.
            // Expose inferred references to the definition's level binders first.
            body: self.resolve_levels(&body),
        };
        self.image_mut().definitions.insert(q.into(), definition);
        Ok(ty)
    }

    pub(super) fn body(&mut self, q: &str, d: &Decl, h: &Header) -> Result<Value> {
        let item = &d.item;
        let x = item.body.as_ref().unwrap();
        let mut ctx = h.env.clone();
        ctx.file = d.file;
        if item.erased || item.kind == Kind::AsType {
            ctx.static_position = true;
        }
        if item.kind == Kind::Field {
            ctx.receiver = None;
        }
        let val = self.with_fact_heads(|c| c.result_body(&ctx, x, h.result.as_ref(), &h.purity))?;
        if item.kind == Kind::AsType && !matches!(&*val.ty, Universe(_)) {
            return Err(d.error("E_AS_BODY", "as type must select a type"));
        }
        if item.kind == Kind::AsFn && self.whnf(&val.ty).function().is_none() {
            return Err(d.error("E_AS_BODY", "as fn must select a function"));
        }
        if val.ty.open() || val.term.open() {
            return Err(d.error(
                "unsolved_hole",
                format!("cannot determine all implicit arguments of '{q}'"),
            ));
        }
        if !callable(item.kind) || h.result.is_some() {
            self.check_purity(q, &val.flow, &h.purity)?;
        }
        Ok(val)
    }
    pub(super) fn result_body(
        &mut self,
        env: &Env,
        x: &Expr,
        result: Option<&T>,
        purity: &Purity,
    ) -> Result<Value> {
        if purity.is_pure() && result.is_some_and(|r| matches!(&*self.whnf(r), Predicate(_))) {
            // A successful decision has the unique computational value ().
            // Keep the full checked proof for termination and safety. No
            // logical read of an erased premise is a runtime projection.
            let mut v = self.infer(&env.logic(), x, result)?;
            v.flow.pure(x.span)?;
            v.term = Witness(vec![v.term]).into();
            return Ok(v);
        }
        self.infer(env, x, result)
    }

    pub(super) fn check_purity(&self, q: &str, needed: &Purity, bound: &Purity) -> Result<()> {
        if !needed.is_subset(bound) {
            return Err(self.world.defs[q].error(
                "purity_mismatch",
                format!("{q} requires {}, declared {}", needed.term(), bound.term()),
            ));
        }
        Ok(())
    }
}
fn result_constraint(x: &Expr) -> Option<T> {
    match &x.node {
        Term::Block(_, Some(b)) => result_constraint(b),
        Term::Number(_) => Some(T::builtin("Int")),
        Term::Str(_) => Some(T::builtin("Str")),
        Term::If(_, _, a, b) => result_constraint(a).or_else(|| result_constraint(b)),
        Term::Match(_, arms) => arms.iter().find_map(|arm| result_constraint(&arm.body)),
        _ => None,
    }
}
