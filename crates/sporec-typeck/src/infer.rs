use super::*;
use world::{instance, join, outer};

fn string(s: &str, span: Span) -> Result<String> {
    if !s.starts_with('"') {
        return Err(error(
            span,
            "unsupported_literal",
            "no string prefix interpretation",
        ));
    }
    if s.starts_with("\"\"\"") {
        return Ok(sporec_parser::block_string(s, |_| {}));
    }
    let mut chars = s[1..s.len() - 1].chars();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        text.push(match chars.next() {
            Some('n') => '\n',
            Some('t') => '\t',
            Some('r') => '\r',
            Some('0') => '\0',
            Some(c @ ('"' | '\\')) => c,
            _ => {
                return Err(error(
                    span,
                    "unsupported_escape",
                    "unresolved string escape",
                ));
            }
        });
    }
    Ok(text)
}

impl Value {
    // Only an independently synthesized literal has one type per
    // component. Keep its execution markers. An executed component's
    // effect is bounded by the tuple's join, which we restore on packing.
    pub(super) fn tuple_components(
        &self,
        arity: usize,
    ) -> Option<impl Iterator<Item = Value> + '_> {
        let (Record(tag, fields), Sigma(types)) = (&*self.term, &*self.ty) else {
            return None;
        };
        if !tag.is("#tuple")
            || arity != fields.len()
            || arity != types.len()
            || types.iter().any(|p| p.key != "_")
        {
            return None;
        }
        Some(fields.iter().zip(types).map(|((_, t), p)| match &**t {
            Argument {
                value,
                execute: true,
                erased: false,
            } => Value::new(value.clone(), p.ty.clone()).with(self.flow.clone()),
            _ => Value::new(t.clone(), p.ty.clone()),
        }))
    }
}

impl Checker {
    // Conversion resolves levels before substituting local facts. Reintroducing
    // solved holes through a binding can make identical recursive calls unfold
    // down to the depth limit. Even an effectful tuple can contribute pure fields.
    pub(super) fn infer_subject(&mut self, env: &Env, x: &Expr, want: Option<&T>) -> Result<Value> {
        let solved = self.level_solutions.len();
        let mut v = self.infer(env, x, want)?;
        if self.level_solutions.len() > solved {
            v.term = self.resolve_levels(&v.term);
        }
        Ok(v)
    }

    pub(super) fn infer(&mut self, env: &Env, x: &Expr, want: Option<&T>) -> Result<Value> {
        descend(|| {
            if let Some(expected) = want
                && let Forall(ps, r) = &*self.reduce(env, expected)
                && !matches!(
                    &x.node,
                    Term::Lambda { implicit: true, .. }
                        | Term::Block(..)
                        | Term::If(..)
                        | Term::Match(..)
                )
            {
                // A polymorphic reference already provides the abstraction.
                if !matches!(&x.node, Term::Lambda { .. })
                    && let Ok(v) = self.synth(env, x, want)
                    && matches!(&*self.whnf(&v.ty), Forall(..))
                {
                    return self.expect(env, v, expected, x);
                }
                let mut ctx = env.clone();
                for p in ps {
                    ctx.insert(core::name(&p.key), p);
                }
                let body = self.infer(&ctx, x, Some(r))?;
                body.flow.pure(x.span)?;
                return Ok(Value::new(body.term.implicit_lambda(ps), expected.clone()));
            }
            // These literals need the input type before they can synthesize a value.
            if matches!(&x.node, Term::List(_) | Term::Lambda { .. })
                && let Some(target) = want.filter(|t| !t.open())
                && let Some(value) = self.convert_record(env, None, &self.reduce(env, target), x)?
            {
                return Ok(value);
            }
            let mut v = self.synth(env, x, want)?;
            v.ty = v.ty.solved(&self.input_kinds);
            if let Some(t) = want
                && let Meta(k) = &*v.ty
                && k.starts_with(":input:")
                && !t.open()
            {
                self.input_kinds.insert(k.clone(), t.clone());
                v.ty = t.clone();
            }
            // An unannotated let has no expected type. Its synthesized
            // type can be the domain of a later dependent application.
            #[cfg(test)]
            if let Some(checks) = &self.world.leaf_checks
                && !env.trusted
                && env.file == 0
            {
                checks(self, env, x.span, want, &v);
            }
            if let Some(t) = want {
                self.expect(env, v, t, x)
            } else {
                Ok(v)
            }
        })
    }
    pub(super) fn synth(&mut self, env: &Env, x: &Expr, want: Option<&T>) -> Result<Value> {
        match &x.node {
            Term::Number(n) => Ok(match numeric::parse_number_literal(n, false, x.span)? {
                numeric::ParsedLiteral::Int(k) => Value::new(Integer(k), T::builtin("Int")),
                numeric::ParsedLiteral::Rat(r) => Value::new(Rational(r), T::builtin("Rat")),
                numeric::ParsedLiteral::MachineInt(m) => {
                    Value::new(MachineInt(m), T::named(m.ty_name()))
                }
                numeric::ParsedLiteral::Float(f) => Value::new(Float(f), T::named(f.ty_name())),
            }),
            Term::Str(s) => Ok(Value::new(Text(string(s, x.span)?), T::builtin("Str"))),
            Term::Hole(false) if want.is_some() => {
                let ty = want.unwrap();
                Ok(Value::new(self.evidence(env, ty, x.span)?, ty.clone()))
            }
            Term::Hole(explicit) => {
                let mut problem = error(
                    x.span,
                    "unsolved_hole",
                    "incomplete term has no executable interpretation",
                );
                if *explicit {
                    problem = problem.at(env.file);
                    let bindings = env
                        .locals
                        .iter()
                        .map(|(name, v)| {
                            let erased = v.term.head().is_some_and(|key| env.erased.contains(key));
                            (name.clone(), v.ty.solved(&self.input_kinds), erased)
                        })
                        .collect();
                    problem.hole = Some(Box::new(HoleContext {
                        expected: want.map(|t| t.solved(&self.input_kinds)),
                        equality_candidate: want.and_then(|ty| self.equality_candidate(env, ty)),
                        bindings,
                        evidence: env.proofs.iter().map(|(ty, _)| ty.clone()).collect(),
                        static_position: env.static_position,
                    }));
                }
                Err(problem)
            }
            Term::Name(n, _)
                if n == "Type"
                    && !env.locals.contains_key(n)
                    && self.world.resolve(&env.scope, n).is_none() =>
            {
                let ty = self.type_term(env, x)?;
                Ok(Value::new(ty.clone(), Universe(self.height(env, &ty))))
            }
            Term::Name(..) | Term::Member(..) | Term::Specialize(..) => {
                self.reference(env, x, want)
            }
            Term::Apply(f, args) => self.application(env, x, f, args, want),
            Term::Operator(op, args) => self.operator(env, x, op, args, want),
            Term::Record(t, fields) => {
                if t.name() == Some("Self") && env.receiver.is_some() {
                    return Err(error(
                        t.span,
                        "open_self",
                        "Self does not supply a constructor",
                    ));
                }
                let ty = if let Some(q) = self.path(env, t)
                    && self
                        .world
                        .defs
                        .get(&q)
                        .is_some_and(|d| d.item.kind == Kind::Case)
                {
                    let target = want.map(|ty| self.reduce(env, ty));
                    self.case_view(&mut env.clone(), t, &q, target.as_ref(), None)?
                } else {
                    self.type_term(env, t)?
                };
                self.construct(env, x, &ty, fields)
            }
            Term::List(xs) => self.list_literal(env, x, xs, want),
            Term::Tuple(xs) if xs.is_empty() => Ok(Value::new(Unit, T::builtin("Unit"))),
            Term::Tuple(xs) => {
                let expected = want.map(|t| self.whnf(t));
                self.tuple_literal(env, xs, expected, std::iter::empty())
            }
            Term::Arrow { .. }
            | Term::TupleType(_)
            | Term::Evidence(_)
            | Term::Refine(..)
            | Term::Dimension { lambda: false, .. } => {
                let t = self.formation(env, x)?;
                let h = self.height(env, &t);
                Ok(Value::new(t, Universe(h)))
            }
            Term::Lambda {
                implicit,
                params,
                body,
            } => self.lambda(env, *implicit, params, body, want),
            Term::Dimension { params, body, .. } => self.dimension_lambda(env, params, body, want),
            Term::Project(p, coords) => self.project(env, p, coords),
            Term::Block(items, result) => self.block(env, items, result.as_ref(), want),
            Term::If(name, cs, yes, no) => {
                self.conditional(env, name.as_deref(), cs, yes, no, want)
            }
            Term::Match(subject, branches) => {
                let s = if branches.is_empty() {
                    // Empty elimination needs a safety premise but no discriminator.
                    let mut s = self.infer(&env.logic(), subject, None)?;
                    let execute = !s.flow.is_pure();
                    if execute && !env.static_position {
                        s = self.infer(env, subject, None)?;
                    }
                    s.term = s.term.argument(execute, true);
                    s
                } else {
                    self.infer_subject(env, subject, None)?
                };
                let subject_name = match &subject.node {
                    Term::Name(name, _) => Some(name.as_str()),
                    _ => None,
                };
                let (arms, ty, flow) =
                    self.branches(env, &s, branches, want, subject.span, subject_name)?;
                Ok(Value::new(Match(s.term, arms), ty).with(s.flow).with(flow))
            }
            Term::Task(body) => self.task(env, body, want),
            Term::Await(_) => Err(error(
                x.span,
                "await_outside_task",
                "await needs an enclosing task body",
            )),
            Term::PurityJoin(_) => Err(error(x.span, "invalid_purity", "purity is a static sort")),
        }
    }
    fn equality_candidate(&self, env: &Env, goal: &T) -> Option<String> {
        let [ty, p, q] = goal.args() else { return None };
        let (owner, evidence) = match (goal.head()?, ty.head()?) {
            ("builtin.Id", "builtin.Id") => ("Id", "builtin.Id.is_set"),
            ("builtin.Path", "builtin.Path") => ("Path", "builtin.is_set"),
            _ => return None,
        };
        if env.locals.contains_key(owner)
            || self.world.resolve(&env.scope, owner)? != format!("builtin.{owner}")
            || !self
                .world
                .defs
                .contains_key(&format!("builtin.{owner}.by_uniqueness"))
        {
            return None;
        }
        let carrier = ty.args().first()?;
        let local = |term: &T| {
            env.locals
                .iter()
                .find(|(_, v)| v.term == *term)
                .map(|(name, _)| name)
        };
        let expected = T::from(Global(
            evidence.to_owned(),
            vec![Universe(self.height(env, carrier)).into()],
        ))
        .call(vec![carrier.clone()]);
        let mut proofs = env
            .locals
            .iter()
            .filter(|(_, v)| self.equal(env, &v.ty, &expected));
        let (name, _) = proofs.next()?;
        if proofs.next().is_some() {
            return None;
        }
        Some(format!(
            "{owner}.by_uniqueness({name}, {}, {})",
            local(p)?,
            local(q)?
        ))
    }

    fn implicit_receiver<'a>(&self, env: &'a Env, name: &str) -> Option<&'a Value> {
        let receiver = env.receiver.as_ref()?;
        let view = env.upper(&receiver.ty);
        let owner = view.head()?;
        // The owner's parameters are outside the receiver scope. New parameters,
        // pattern bindings and block declarations are inside it.
        if let Some(local) = env.locals.get(name)
            && self
                .headers
                .get(owner)?
                .env
                .locals
                .get(name)
                .is_none_or(|outer| outer.term != local.term)
        {
            return None;
        }
        self.lookup_member(view, name)?;
        if let Some(q) = self.world.resolve(&env.scope, name)
            && outer(&q)
                .strip_prefix(owner)
                .is_some_and(|rest| rest.starts_with('.'))
            && self.local_scope(outer(&q))
        {
            return None;
        }
        Some(receiver)
    }

    pub(super) fn path(&self, env: &Env, x: &Expr) -> Option<String> {
        match &x.node {
            Term::Name(n, _) if !env.locals.contains_key(n) && !env.pending.contains(n) => {
                if self.implicit_receiver(env, n).is_some() {
                    return None;
                }
                self.world.resolve(&env.scope, n)
            }
            Term::Member(root, n, _) => {
                let q = self.path(env, root)?;
                if !(self.world.is_file(&q)
                    || self.world.visible(&q, &env.scope)
                        && self
                            .world
                            .defs
                            .get(&q)
                            .is_some_and(|d| world::container(d.item.kind)))
                {
                    return None;
                }
                let member = join(&q, n);
                self.world
                    .defs
                    .get(&member)
                    .filter(|d| !instance(d.item.kind))
                    .map(|d| {
                        if self.world.visible(&member, &env.scope) {
                            self.world.binding(member, d)
                        } else {
                            member
                        }
                    })
            }
            Term::Specialize(t, _) => self.path(env, t),
            _ => None,
        }
    }

    pub(super) fn member_path(
        &mut self,
        env: &Env,
        x: &Expr,
    ) -> Result<Option<(String, Option<T>)>> {
        if let Some(q) = self.path(env, x) {
            return Ok(Some((q, None)));
        }
        let Term::Member(parent, name, _) = &data::split_args(x).0.node else {
            return Ok(None);
        };
        // Only a transparent type binding names a container. Never retry a
        // failed instance selection on the type of the receiver.
        let local_alias = parent
            .name()
            .and_then(|n| env.locals.get(n))
            .is_some_and(|v| matches!(&*v.term, Local(key) if self.let_bindings.contains(key)));
        if !local_alias
            && !self.path(env, parent).is_some_and(|alias| {
                self.world
                    .defs
                    .get(&alias)
                    .is_some_and(|d| d.item.kind == Kind::Static)
            })
        {
            return Ok(None);
        }
        let value = self.infer(env, parent, None)?;
        if !matches!(&*self.whnf(&value.ty), Universe(_)) {
            return Ok(None);
        }
        let view = self.reduce(env, &value.term);
        let Nominal(owner, _) = &*view else {
            return Ok(None);
        };
        let member = join(owner, name);
        Ok(self
            .world
            .defs
            .get(&member)
            .filter(|d| d.item.kind.is_associated_value())
            .map(|_| (member, Some(view))))
    }

    pub(super) fn applied_owner(
        &mut self,
        env: &Env,
        head: &Expr,
        alias: Option<T>,
    ) -> Result<Option<T>> {
        if let Term::Member(parent, _, _) = &head.node
            && alias.is_none()
            && indices::supplied(parent)
        {
            return self.type_term(env, parent).map(Some);
        }
        Ok(alias)
    }

    fn reference(&mut self, env: &Env, x: &Expr, want: Option<&T>) -> Result<Value> {
        if let Term::Name(n, ls) = &x.node {
            if env.pending.contains(n) {
                return Err(error(
                    x.span,
                    "uninitialized_binding",
                    format!("'{n}' needs an initializer before this use"),
                ));
            }
            if let Some(obj) = self.implicit_receiver(env, n) {
                return self.select(env, obj.clone(), n, x.span);
            }
            if let Some(v) = env.locals.get(n) {
                if v.ty.is("Purity") {
                    return Err(error(
                        x.span,
                        "unknown_type",
                        "purity parameters have no term interpretation",
                    ));
                }

                if !env.static_position && v.term.head().is_some_and(|k| env.erased.contains(k)) {
                    return Err(error(
                        x.span,
                        "erased_read",
                        format!("erased parameter '{n}' is required at runtime"),
                    ));
                }
                if let Local(key) = &*v.term {
                    self.unused_evidence.remove(key);
                }
                let names = v
                    .term
                    .head()
                    .and_then(|k| env.local_levels.get(k))
                    .cloned()
                    .unwrap_or_default();
                let sub = self.instantiate_levels(env, names, ls, x.span)?;
                let mut value = v.clone();
                value.ty = value.ty.sub(&sub);
                value.term = value.term.at_levels(sub);
                return Ok(value);
            }
        }
        if let Some((q, alias)) = self.member_path(env, x)? {
            let d = self
                .world
                .defs
                .get(&q)
                .cloned()
                .ok_or_else(|| error(x.span, "not_value", "a module is not a value"))?;
            if !self.world.visible(&q, &env.scope) {
                return Err(error(
                    x.span,
                    "private_member",
                    format!("private declaration '{q}'"),
                ));
            }
            let (head, explicit) = data::split_args(x);
            let ls = match &head.node {
                Term::Name(_, ls) | Term::Member(_, _, ls) => ls.as_slice(),
                _ => &[],
            };

            match d.item.kind {
                Kind::Type | Kind::Case => {
                    let h = self.header(&q)?;
                    let t = if d.item.kind == Kind::Case {
                        self.case_view(&mut env.clone(), x, &q, None, None)?
                    } else {
                        let sub = self.level_instance(env, &q, ls, x.span)?;
                        let args = self.static_args(
                            env,
                            &self.sub_level_slots(&h.generics, &sub),
                            explicit,
                            x.span,
                            true,
                        )?;
                        self.check_premises(env, &h, 0, &args, &sub, x)?;
                        self.nominal(&q, args, &sub)
                    };
                    if q == "builtin.Path" {
                        self.require_kan(env, &t.args()[0], x.span);
                    } else if !d.trusted {
                        self.kan_arguments(env, &h.generics, t.args(), x.span);
                    }
                    let sub = self.member_subst_in(env, &q, &t);
                    let ty = h
                        .result
                        .map(|r| self.resolve_levels(&self.resolve_levels(&r).sub(&sub)))
                        .unwrap_or_else(|| Universe(self.height(env, &t)).into());
                    return Ok(Value::new(t, ty));
                }
                Kind::Fn | Kind::Static => {
                    let ty = self.definition(&q)?;
                    let level_sub = self.level_instance(env, &q, ls, x.span)?;
                    let mut ty = self.resolve_levels(&ty).sub(&level_sub);
                    let levels: Vec<_> = self
                        .level_parameters(&q, &self.headers[&q])
                        .into_iter()
                        .map(|k| level_sub[&k].clone())
                        .collect();
                    let mut t = self.reference_term(&q, levels.clone());
                    let owner_name = outer(&q);
                    if let Some(owner) = self.headers.get(owner_name).cloned() {
                        let owner_levels = self.level_parameters(owner_name, &owner);
                        let parameterized = !owner.generics.is_empty() || !owner_levels.is_empty();
                        let mut instance = None;
                        if let Some(view) = self.applied_owner(env, head, alias)? {
                            self.kan_member(env, &q, view.args(), None, x.span);
                            let sub = self.instance_substitution(env, &q, &view, x.span)?;
                            for (k, v) in &level_sub {
                                if let Some(owner_v) = sub.get(k)
                                    && let (Universe(a), Universe(b)) = (&**v, &**owner_v)
                                {
                                    self.equate_levels(a, b, x.span)?;
                                }
                            }
                            ty = self.resolve_levels(&self.resolve_levels(&ty).sub(&sub));
                            // A plain primitive has no body to specialize. Keep
                            // the same resolved head through a type alias.
                            if parameterized || d.item.source != Source::Primitive {
                                instance = Some((view, sub));
                            }
                        } else if parameterized
                            && self.owner_dependency(
                                &q,
                                &owner.generics,
                                &owner_levels,
                                &mut BTreeSet::new(),
                            )
                        {
                            if env.scope != owner_name {
                                return Err(error(
                                    x.span,
                                    "missing_arguments",
                                    format!("'{q}' requires an applied family"),
                                ));
                            }
                            // A sibling reference must carry the current family arguments
                            // when it escapes through an open body or an exported law.
                            let view = self.generic_view(owner_name, &owner.generics);
                            self.kan_member(env, &q, view.args(), None, x.span);
                            instance = Some((view, Subst::new()));
                        } else if env.scope == owner_name && !owner.generics.is_empty() {
                            let args = owner.generics.iter().map(Slot::term).collect::<Vec<_>>();
                            self.kan_member(env, &q, &args, None, x.span);
                        }
                        if let Some((view, sub)) = instance {
                            let body = if let Some(def) = self.report.image.definitions.get(&q) {
                                self.resolve_levels(
                                    &self
                                        .resolve_levels(self.open_body(&q, &def.body))
                                        .sub(&level_sub)
                                        .sub(&sub),
                                )
                            } else {
                                t
                            };
                            let mut args = vec![view];
                            args.extend(levels);
                            t = Specialized(q.clone(), args, body).into();
                        }
                    }
                    // A primitive bound has no definition to unfold. Resolve it
                    // once, including when an alias supplied the owner view.
                    if d.item.kind == Kind::Static
                        && d.item.source == Source::Primitive
                        && let Some(m) = numeric::static_machine_constant(&q)
                    {
                        t = MachineInt(m).into();
                    }
                    let value = Value::new(t, ty);
                    return if explicit.is_empty() {
                        Ok(value)
                    } else {
                        self.specialize(env, value, explicit, want, x.span)
                    };
                }
                Kind::Overload => {
                    return Err(error(
                        x.span,
                        "overload_value",
                        "an overload set is only valid as a call target",
                    ));
                }
                _ => {
                    return Err(error(
                        x.span,
                        "not_value",
                        format!("'{q}' does not denote a value"),
                    ));
                }
            }
        }
        match &x.node {
            Term::Member(root, n, _) => {
                let v = self.infer(env, root, None)?;
                self.select(env, v, n, x.span)
            }
            Term::Specialize(root, args) => {
                let v = self.infer(env, root, None)?;
                self.specialize(env, v, args, want, x.span)
            }
            Term::Name(n, _) => Err(error(
                x.span,
                if env.static_position {
                    "unknown_type"
                } else {
                    "unknown_value"
                },
                format!("unbound name '{n}'"),
            )),
            _ => Err(error(x.span, "unknown_value", "expected a reference")),
        }
    }

    fn lambda(
        &mut self,
        env: &Env,
        implicit: bool,
        params: &[Param],
        body: &Expr,
        want: Option<&T>,
    ) -> Result<Value> {
        let expected = want.map(|t| self.reduce(env, t));
        let (slots, output) = match expected.as_deref() {
            Some(Pi(ps, _, b)) if !implicit => (ps.as_slice(), Some(b)),
            Some(Forall(ps, b)) if implicit => (ps.as_slice(), Some(b)),
            _ => (&[][..], None),
        };
        if output.is_some() && slots.len() != params.len() {
            return Err(error(
                body.span,
                "arity",
                "lambda parameter count does not match its expected type",
            ));
        }
        let mut ctx = env.clone();
        let mut ps = vec![];
        let mut names = Subst::new();
        let mut seen = BTreeSet::new();
        for (i, p) in params.iter().enumerate() {
            if p.name.node != "_" && !seen.insert(p.name.node.clone()) {
                return Err(error(
                    body.span,
                    "duplicate_parameter",
                    "repeated lambda parameter",
                ));
            }
            let mut slot = if p.ty.is_some() || slots.is_empty() {
                if !implicit && p.ty.is_none() {
                    return Err(error(
                        body.span,
                        "unknown_parameter",
                        "lambda needs parameter types or an expected arrow",
                    ));
                }
                self.params(&mut ctx, std::slice::from_ref(p), implicit)?
                    .remove(0)
            } else {
                self.world
                    .check_local(env.check_scope(), &p.name.node, p.name.span)?;
                Slot::new(self.key(&p.name.node), slots[i].ty.sub(&names))
            };
            if slot.key == "_" && slots.get(i).is_some_and(|p| p.key != "_") {
                // A discarded parameter can still occur in the expected
                // result of a dependent function. Give its index an identity.
                slot.key = self.key("#discard");
            }
            if p.ty.is_none() && implicit && !slots.is_empty() {
                slot.upper = slots[i].upper;
            }
            slot.erased = p.erased || slots.get(i).is_some_and(|p| p.erased);
            if !implicit && !p.name.node.starts_with(['_', '#']) {
                self.track_evidence(&ctx, &slot, p.name.span);
            }
            ctx.insert(&p.name.node, &slot);
            if let Some(formal) = slots.get(i)
                && formal.key != "_"
            {
                names.insert(formal.key.clone(), slot.term());
            }
            ps.push(slot);
        }
        let expected = output.map(|t| t.sub(&names));
        if let [p] = params
            && p.name.node.starts_with("#await")
            && let Some(task) = &expected
            && task.is("task.Task")
            && let [req, reply, ..] = task.args()
            && !req.open()
            && !reply.open()
        {
            ctx.task_protocol = Some([req.clone(), reply.clone()]);
        }
        let v = self.infer(
            &ctx,
            body,
            expected
                .as_ref()
                .filter(|t| !t.any(&|e| matches!(e, Meta(_)))),
        )?;
        let ps = sub_slots(&ps, &self.input_kinds);
        self.kan
            .lambda_inputs
            .extend(ps.iter().filter(|p| p.key != "_").map(|p| p.key.clone()));
        let ty = if implicit {
            v.flow.pure(body.span)?;
            if output.is_none() {
                self.telescope(&ctx, params, &ps, &v.ty, Some(&v.term));
            }
            Forall(ps.clone(), v.ty)
        } else {
            let mut purity = v.flow;
            if v.term.any(&|t|matches!(t,Call(f,_) if matches!(&**f,Call(make,_) if make.head().is_some_and(|n|self.processing.contains(n))))){
                purity = Purity::runtime();
            }
            Pi(ps.clone(), purity, v.ty)
        };
        let term = if implicit {
            v.term.implicit_lambda(&ps)
        } else {
            v.term.lambda(&ps)
        };
        if matches!(&ty,Pi(_,purity,_) if purity.is_runtime()) {
            self.partial_lambdas.insert(term.clone());
        }
        Ok(Value::new(term, ty))
    }

    // A call can determine the tuple's family after synthesizing its
    // elements. Reuse those values and the same left-to-right substitution
    // as for a literal checked against a known family.
    pub(super) fn tuple_literal(
        &mut self,
        env: &Env,
        xs: &[Expr],
        expected: Option<T>,
        mut prepared: impl Iterator<Item = Value>,
    ) -> Result<Value> {
        let ps = match expected.as_deref() {
            Some(Sigma(ps)) if ps.len() == xs.len() => ps.as_slice(),
            _ => &[],
        };
        let mut slots = vec![];
        let mut values = vec![];
        let mut subst = Subst::new();
        let mut flow = Purity::default();
        for (i, e) in xs.iter().enumerate() {
            let expected = ps.get(i).map(|p| p.ty.sub(&subst));
            let v = match (expected.as_ref(), prepared.next()) {
                (Some(ty), Some(value)) => self.expect(env, value, ty, e)?,
                _ => self.infer(env, e, expected.as_ref())?,
            };
            if let Some(p) = ps.get(i) {
                v.bind_argument(&mut subst, p, &ps[i + 1..], None, e.span)?;
            }
            values.push((i.to_string(), v.term.argument(!v.flow.is_pure(), false)));
            slots.push(Slot::unnamed(v.ty));
            flow.merge(v.flow);
        }
        let ty = if ps.is_empty() {
            Sigma(slots).into()
        } else {
            expected.unwrap()
        };
        Ok(Value::new(Record(T::named("#tuple"), values), ty).with(flow))
    }

    fn list_literal(
        &mut self,
        env: &Env,
        x: &Expr,
        xs: &[Expr],
        want: Option<&T>,
    ) -> Result<Value> {
        let expected = want.map(|t| self.reduce(env, t));
        let mut element = expected
            .as_ref()
            .filter(|a| a.is("builtin.List"))
            .and_then(|a| a.args().first())
            .cloned();
        if element.as_ref().is_some_and(T::open) {
            element = None
        }
        let mut found = None;
        if element.is_none() {
            for (i, item) in xs.iter().enumerate() {
                if let Ok(v) = self.infer(env, item, None) {
                    element = Some(v.ty.clone());
                    found = Some((i, v));
                    break;
                }
            }
        }
        let Some(a) = element else {
            return Err(error(
                x.span,
                "ambiguous_list",
                "no unique element type for this list",
            ));
        };
        let mut flow = Purity::default();
        let mut values = vec![];
        for (i, item) in xs.iter().enumerate() {
            let v = if let Some((_, v)) = found.take_if(|(j, _)| *j == i) {
                v
            } else {
                self.infer(env, item, Some(&a))?
            };
            values.push((v.term, !v.flow.is_pure()));
            flow.merge(v.flow);
        }
        let list = |n: &str| T::from(Nominal(format!("builtin.List{n}"), vec![a.clone()]));
        let mut result = T::from(Record(list(".Empty"), vec![]));
        let mut strict_tail = false;
        for (v, strict) in values.into_iter().rev() {
            result = Record(
                list(".Item"),
                vec![
                    ("value".into(), v.argument(strict, false)),
                    ("rest".into(), result.argument(strict_tail, false)),
                ],
            )
            .into();
            strict_tail |= strict;
        }
        Ok(Value::new(result, list("")).with(flow))
    }
}
