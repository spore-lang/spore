//! Elaborate view changes while both source and target types are known.
//! No runtime search for a matching subtype, method or conversion.
use super::*;

struct Conversion<'a> {
    env: &'a Env,
    span: Span,
    maps: BTreeMap<(T, T), String>,
}

impl Checker {
    pub(super) fn require_bound(&self, env: &Env, ty: &T, to: &T, span: Span) -> Result<()> {
        if !self.compatible(env, ty, to) {
            return Err(error(
                span,
                "invalid_bound",
                format!("{ty} is outside the bound {to}"),
            ));
        }
        Ok(())
    }

    /// A bounded type parameter carries a proof-relevant conversion.
    /// The callee cannot guess how the caller represents the bound.
    pub(super) fn coercion_arguments(
        &mut self,
        env: &Env,
        ps: &[Slot],
        args: &[T],
        span: Span,
    ) -> Result<Subst> {
        let subst = bind(ps, args);
        let mut witnesses = Subst::new();
        for (p, ty) in ps.iter().zip(args).filter(|(p, _)| p.upper) {
            let to = p.ty.sub(&subst);
            witnesses.insert(p.coercion_key(), self.bound_witness(env, ty, &to, span)?);
        }
        Ok(witnesses)
    }

    pub(super) fn bound_witness(&mut self, env: &Env, ty: &T, to: &T, span: Span) -> Result<T> {
        self.require_bound(env, ty, to, span)?;
        let arg = Slot::new(self.key("input"), ty.clone());
        let v = Value::new(arg.term(), ty.clone());
        Ok(self.restrict_view(env, &v, ty, to, span)?.lambda(&[arg]))
    }

    pub(super) fn instantiate(
        &mut self,
        env: &Env,
        target: &T,
        ps: &[Slot],
        mut args: Vec<T>,
        span: Span,
    ) -> Result<T> {
        if ps.iter().any(|p| p.upper) {
            let witnesses = self.coercion_arguments(env, ps, &args, span)?;
            args.extend(
                ps.iter()
                    .filter(|p| p.upper)
                    .map(|p| witnesses[&p.coercion_key()].clone()),
            );
        }
        self.kan_call(env, target, true, ps, &args, span);
        self.quantity_inputs(env, ps, &mut args, span)?;
        Ok(target.instantiate(args))
    }

    pub(super) fn restrict_view(
        &mut self,
        env: &Env,
        v: &Value,
        from: &T,
        to: &T,
        span: Span,
    ) -> Result<T> {
        if from == to {
            return Ok(v.term.clone());
        }
        let mut c = Conversion {
            env,
            span,
            maps: BTreeMap::new(),
        };
        c.translate(self, &v.term, from, to, !v.flow.is_pure())
    }
}

impl Conversion<'_> {
    fn translate(
        &mut self,
        c: &mut Checker,
        value: &T,
        from: &T,
        to: &T,
        execute: bool,
    ) -> Result<T> {
        if from == to || c.equal(self.env, from, to) {
            return Ok(value.clone());
        }
        let source = c.reduce(self.env, from);
        let a = self.env.upper(&source).clone();
        let b = c.reduce(self.env, to);
        if let Local(n) = &*source
            && let Some(upper) = self.env.bounds.get(n)
            && self.env.receiver.as_ref().is_none_or(|r| r.ty != source)
        {
            if c.directly_compatible(self.env, upper, &b) {
                let coerced = T::local(&format!("{n}#coerce")).call(vec![value.clone()]);
                return self.translate(c, &coerced, upper, &b, execute);
            }
            if let Some((key, bound)) = self
                .env
                .other_bounds(n)
                .iter()
                .find(|(_, ty)| c.directly_compatible(self.env, ty, &b))
            {
                let coerced = T::local(key).call(vec![value.clone()]);
                return self.translate(c, &coerced, bound, &b, execute);
            }
            if c.compatible(self.env, upper, &b) {
                let coerced = T::local(&format!("{n}#coerce")).call(vec![value.clone()]);
                return self.translate(c, &coerced, upper, &b, execute);
            }
            if let Some((key, bound)) = self
                .env
                .other_bounds(n)
                .iter()
                .find(|(_, ty)| c.compatible(self.env, ty, &b))
            {
                let coerced = T::local(key).call(vec![value.clone()]);
                return self.translate(c, &coerced, bound, &b, execute);
            }
            let coerced = T::local(&format!("{n}#coerce")).call(vec![value.clone()]);
            return self.translate(c, &coerced, upper, &b, execute);
        }
        if !c.directly_compatible(self.env, &a, &b)
            && let Some(path) = c.project_to(self.env, &a, &b)
        {
            let saved = path.fields.iter().fold(value.clone(), |v, n| v.select(n));
            return self.translate(c, &saved, &path.target, &b, execute);
        }
        if let Some(rec) = self.maps.get(&(a.clone(), b.clone())) {
            return Ok(T::local(rec).call(vec![value.clone()]));
        }
        if self.maps.len() >= 64 {
            return Err(error(
                self.span,
                "E_PATH_COHERENCE",
                "non-uniform recursive view cannot be synthesized",
            ));
        }
        let key = c.key("view");
        let local = T::local(&key);
        let body = match (&*a, &*b) {
            (Pi(xs, _, r), Pi(ys, _, s)) | (Forall(xs, r), Forall(ys, s))
                if xs.len() == ys.len() =>
            {
                let mut original = Subst::new();
                let mut target = Subst::new();
                let mut params = vec![];
                let mut args = vec![];
                for (x, y) in xs.iter().zip(ys) {
                    let param = Slot {
                        key: c.key("argument"),
                        ty: y.ty.sub(&target),
                        ..y.clone()
                    };
                    let ty = x.ty.sub(&original);
                    let v = self.translate(c, &param.term(), &param.ty, &ty, false)?;
                    args.push(v.argument(false, x.erased));
                    if x.key != "_" {
                        original.insert(x.key.clone(), v);
                    }
                    if y.key != "_" {
                        target.insert(y.key.clone(), param.term());
                    }
                    params.push(param);
                }
                let implicit = matches!(&*a, Forall(..));
                let out = if implicit {
                    args.extend(
                        params
                            .iter()
                            .filter(|p| p.upper)
                            .map(|p| p.coercion_slot().term()),
                    );
                    local.instantiate(args)
                } else {
                    local.call(args)
                };
                let effectful = matches!(&*a,Pi(_,purity,_) if !purity.is_pure());
                let body =
                    self.translate(c, &out, &r.sub(&original), &s.sub(&target), effectful)?;
                if implicit {
                    body.implicit_lambda(&params)
                } else {
                    body.lambda(&params)
                }
            }
            (Sigma(xs), Sigma(ys)) if xs.len() == ys.len() => {
                let mut original = Subst::new();
                let mut target = Subst::new();
                let mut fields = vec![];
                for (i, (x, y)) in xs.iter().zip(ys).enumerate() {
                    let n = i.to_string();
                    let u = local.select(&n);
                    let v =
                        self.translate(c, &u, &x.ty.sub(&original), &y.ty.sub(&target), false)?;
                    if x.key != "_" {
                        original.insert(x.key.clone(), u);
                    }
                    if y.key != "_" {
                        target.insert(y.key.clone(), v.clone());
                    }
                    fields.push((n, v.argument(false, y.erased)));
                }
                Record(T::named("#tuple"), fields).into()
            }
            (Nominal(n, xs), Nominal(m, ys))
                if n == m
                    && matches!(n.as_str(), "builtin.Id" | "builtin.Path")
                    && xs.len() == 3
                    && ys.len() == 3 =>
            {
                if c.equal(self.env, &xs[0], &ys[0]) {
                    return Ok(value.clone());
                }
                let p = Slot::new(c.key("endpoint"), xs[0].clone());
                let f = self
                    .translate(c, &p.term(), &xs[0], &ys[0], false)?
                    .lambda(&[p]);
                let name = if n == "builtin.Id" {
                    "builtin.Id.map"
                } else {
                    "builtin.Path.map"
                };
                c.definition(name)?;
                T::global(name)
                    .instantiate(vec![
                        xs[0].clone(),
                        ys[0].clone(),
                        xs[1].clone(),
                        xs[2].clone(),
                    ])
                    .call(vec![f, local])
            }
            (Nominal(n, _), Nominal(m, _)) if c.world.branches.contains_key(m) => {
                if a == b {
                    return Ok(value.clone());
                }
                if n != m
                    && let Some(tag) = Self::branch(c, &a, m)
                {
                    // Restrict an external subtype to its declared case
                    // first. The injection into the family is then free.
                    // A subsequent change of instance still maps fields.
                    let family = &c.parents(&tag)[0];
                    let v = self.translate(c, value, &a, &tag, execute)?;
                    return self.translate(c, &v, family, &b, execute);
                }
                let Some(tags) = c.world.branches.get(n).cloned() else {
                    return Err(error(
                        self.span,
                        "unmapped_case",
                        format!("{a} does not select a branch of {b}"),
                    ));
                };
                let recur = c.key("map");
                self.maps.insert((a.clone(), b.clone()), recur.clone());
                let mut arms = vec![];
                for q in tags {
                    c.layout(&q)?;
                    let mut pattern = vec![];
                    let mut indices = vec![];
                    let mut env = self.env.clone();
                    let h = c.header(&q)?;
                    let mut sub = c.member_subst(n, &a);
                    for (i, p) in h
                        .generics
                        .iter()
                        .skip(c.headers[n].generics.len())
                        .enumerate()
                    {
                        let value = c.open_index(
                            &mut env,
                            core::index_name(&q, i),
                            p,
                            h.env.premises.get(&p.key),
                            |t| t.sub(&sub),
                            &mut pattern,
                        );
                        sub.insert(p.key.clone(), value.clone());
                        indices.push(value);
                    }
                    let instance = |root: &T| {
                        let mut args = root.args()[..c.headers[n].generics.len()].to_vec();
                        args.extend(indices.iter().cloned());
                        c.nominal(&q, args, &c.member_subst(n, root))
                    };
                    let input = instance(&a);
                    let output = if n == m { instance(&b) } else { b.clone() };
                    let v = Conversion {
                        env: &env,
                        span: self.span,
                        maps: self.maps.clone(),
                    }
                    .translate(c, &local, &input, &output, false)?;
                    arms.push(plain_arm(Pat::Record(q, pattern), v));
                }
                self.maps.remove(&(a, b));
                return Ok(Rebuild {
                    recur,
                    input: key,
                    body: Match(local, arms).into(),
                    value: value.clone(),
                }
                .into());
            }
            (Nominal(_, _), Nominal(dest, _))
                if c.world.defs.get(dest).is_some_and(|d| {
                    matches!(d.item.kind, Kind::Type | Kind::Case)
                        && d.item.source == Source::Ordinary
                }) =>
            {
                let recur = c.key("map");
                self.maps.insert((a.clone(), b.clone()), recur.clone());
                let rebuilt = self.record(c, &local, &a, &b)?;
                self.maps.remove(&(a, b));
                if rebuilt.contains(&recur) {
                    return Ok(Rebuild {
                        recur,
                        input: key,
                        body: rebuilt,
                        value: value.clone(),
                    }
                    .into());
                }
                rebuilt
            }
            _ => return Ok(value.clone()),
        };
        Ok(Let(key, value.argument(execute, false), body).into())
    }

    // Layout validation checks disjointness and coherence for all paths.
    fn branch(c: &Checker, source: &T, root: &str) -> Option<T> {
        let mut todo = vec![source.clone()];
        let mut visited = BTreeSet::new();
        while let Some(ty) = todo.pop() {
            let Some(name) = ty.head() else { continue };
            if !visited.insert(ty.clone()) {
                continue;
            }
            if c.world
                .defs
                .get(name)
                .is_some_and(|d| d.item.kind == Kind::Case && d.scope == root)
            {
                return Some(ty);
            }
            todo.extend(c.parents(&ty));
        }
        None
    }

    fn record(&mut self, c: &mut Checker, receiver: &T, from: &T, to: &T) -> Result<T> {
        let mut fields = vec![];
        for (name, field, view) in c.fields(to) {
            let Some((q, owner)) = c.lookup_member(from, &name) else {
                return Err(error(
                    self.span,
                    "missing_field",
                    format!("cannot construct {to} without {name}"),
                ));
            };
            let actual = c.member_type_at(self.env, &q, &owner, receiver, from)?;
            let partial = T::from(Record(to.clone(), fields.clone()));
            let target = c.member_type_at(self.env, &field, &view, &partial, to)?;
            let source = if c.world.defs[&q].item.kind == Kind::Field {
                receiver.field(world::outer(&q), &name)
            } else {
                c.bind_member(self.env, &q, &owner, receiver, from, self.span)?
            };
            let v = self.translate(c, &source, &actual, &target, false)?;
            fields.push((name, v.argument(false, c.world.defs[&field].item.erased)));
        }
        c.indexed_record(self.env, to, fields, self.span)
    }
}
