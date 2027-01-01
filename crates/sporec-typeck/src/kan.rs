//! Path formation constrains the carrier, not its endpoints. In particular
//! ordinary identity and its eliminator remain available at every type.
use super::*;

#[derive(Clone)]
struct Origin {
    file: usize,
    span: Span,
    scope: String,
}

impl Origin {
    fn new(env: &Env, span: Span) -> Self {
        Self {
            file: env.file,
            span,
            scope: env.scope.clone(),
        }
    }
}

type Site = Rc<(Origin, Subst)>;

struct Callback {
    target: T,
    implicit: bool,
    params: Rc<[Slot]>,
    args: Vec<T>,
    origin: Origin,
}

fn local_root(mut t: &T) -> Option<&str> {
    loop {
        match spine(t).last()? {
            Local(key) => return Some(key),
            Select(base, _) | AtLevels(base, _) => t = base,
            _ => return None,
        }
    }
}

fn spine(t: &T) -> impl Iterator<Item = &core::Form> {
    std::iter::successors(Some(&**t), |part| match part {
        Call(f, _) | Instantiate(f, _) | At(f, ..) => Some(&**f),
        // Only tuple inputs are tracked as aggregates. A nominal field
        // can hide an arbitrary type and cannot be followed this way.
        Select(f, field)
            if matches!(&**f, Local(_) | Select(..))
                && field.owner.is_none()
                && field.name.parse::<usize>().is_ok() =>
        {
            Some(&**f)
        }
        _ => None,
    })
}

#[derive(Default)]
pub(super) struct Obligations {
    carriers: Vec<(Origin, T)>,
    checked: BTreeSet<(String, T)>,
    instances: BTreeMap<String, Vec<Site>>,
    callbacks: Vec<Callback>,
    pub(super) lambda_inputs: BTreeSet<String>,
    tuple_aliases: BTreeSet<String>,
    arbitrary: BTreeSet<String>,
    expanding: BTreeSet<String>,
}

impl Obligations {
    fn record(&mut self, origin: Origin, sub: Subst) -> Site {
        let site = Rc::new((origin, sub));
        for key in site.1.keys() {
            self.instances
                .entry(key.clone())
                .or_default()
                .push(site.clone());
        }
        site
    }
}

impl Checker {
    pub(super) fn require_kan(&mut self, env: &Env, ty: &T, span: Span) {
        // A signature can refer to records whose fields have not been checked yet.
        let ty = self.kan_term(env, ty);
        self.kan.carriers.push((Origin::new(env, span), ty));
    }

    pub(super) fn kan_member(
        &mut self,
        env: &Env,
        key: &str,
        args: &[T],
        receiver: Option<&T>,
        span: Span,
    ) {
        let binders = &self.headers[key].env.kan_binders;
        if binders.is_empty() {
            return;
        }
        let owner = world::outer(key);
        let mut sub = Subst::new();
        for (p, arg) in self.headers[owner].generics.iter().zip(args) {
            let key = binders[&p.key].head().unwrap();
            sub.insert(key.into(), self.kan_term(env, arg));
        }
        if let Some(ty) = receiver
            && let Some(slot) = binders.get(&format!("{owner}#Self"))
        {
            sub.insert(slot.head().unwrap().into(), ty.sub(&env.kan_binders));
        }
        self.kan.record(Origin::new(env, span), sub);
    }

    pub(super) fn kan_input(&self, p: &Slot) -> bool {
        let ty = self.whnf(&p.ty);
        // A tuple can supply both a callback and its carrier. Keep the
        // whole argument so both projections use the same call site.
        p.upper
            || matches!(
                &*ty,
                Universe(_) | Pi(..) | Forall(..) | Cube(..) | Sigma(..)
            )
            || ty.is("builtin.Path")
    }

    // A body can consume a path without mentioning it in its result. Keep
    // each family together with its indices, rather than mixing call sites.
    pub(super) fn kan_arguments(&mut self, env: &Env, ps: &[Slot], args: &[T], span: Span) {
        if !ps.iter().any(|p| p.key != "_" && self.kan_input(p)) {
            return;
        }
        let sub = self.kan_bind(env, ps, args);
        self.kan.record(Origin::new(env, span), sub);
    }

    fn kan_term(&self, env: &Env, term: &T) -> T {
        let mut value = self.reduce(env, term);
        // A pattern binder can project from an earlier pure let. Substitution
        // is simultaneous, so that let may still be present after reduction.
        for (lhs, rhs) in env.facts.iter().rev() {
            let Some(key) = local_root(&value) else { break };
            if matches!(&**lhs, Local(k) if k == key) {
                value = self.whnf_in(
                    &env.scope,
                    &value.sub(&Subst::from([(key.into(), rhs.clone())])),
                    &Subst::new(),
                );
            }
        }
        value.sub(&env.kan_binders)
    }

    fn kan_bind(&self, env: &Env, ps: &[Slot], args: &[T]) -> Subst {
        let mut sub = bind(ps, args);
        for arg in sub.values_mut() {
            *arg = self.kan_term(env, arg);
        }
        sub
    }

    // Unrelated callbacks can share an arrow alias. Follow a chain of
    // named statics to the implementation's binders, without exposing
    // any of these definitions to conversion.
    fn kan_params<'a>(&'a self, mut target: &'a T, implicit: bool) -> Option<&'a [Slot]> {
        let mut seen = BTreeSet::new();
        while let Global(q, _) | Specialized(q, _, _) = &**target {
            let h = self.headers.get(q)?;
            if self.world.defs[q].item.kind == Kind::Fn {
                return Some(if implicit { &h.generics } else { &h.params });
            }
            if !seen.insert(q) {
                return None;
            }
            target = &self.report.image.definitions.get(q)?.body;
        }
        if let Lambda(ps, _) = &**target {
            Some(ps)
        } else {
            None
        }
    }

    pub(super) fn kan_call(
        &mut self,
        env: &Env,
        target: &T,
        implicit: bool,
        ps: &[Slot],
        args: &[T],
        span: Span,
    ) {
        if !ps.iter().any(|p| self.kan_input(p)) {
            return;
        }
        let target = self.kan_term(env, target);
        if local_root(&target).is_some() {
            let args = args.iter().map(|a| self.kan_term(env, a)).collect();
            self.kan.callbacks.push(Callback {
                target,
                implicit,
                params: ps.into(),
                args,
                origin: Origin::new(env, span),
            });
        } else {
            let params = self.kan_params(&target, implicit).unwrap_or(ps);
            let sub = self.kan_bind(env, params, args);
            self.kan.record(Origin::new(env, span), sub);
        }
    }

    // Ascribing a function type renames binders even in a returned function.
    pub(super) fn kan_alias(&mut self, env: &Env, actual: &T, expected: &T, span: Span) {
        if actual == expected {
            return;
        }
        let actual = self.reduce(env, actual);
        let expected = self.reduce(env, expected);
        if actual == expected {
            return;
        }
        match (&*actual, &*expected) {
            (Forall(ps, a), Forall(qs, b)) | (Pi(ps, _, a), Pi(qs, _, b)) => {
                let args = qs.iter().map(Slot::term).collect::<Vec<_>>();
                self.kan_arguments(env, ps, &args, span);
                for (p, q) in ps.iter().zip(qs) {
                    if q.key != "_" && matches!(&*self.whnf(&q.ty), Sigma(..)) {
                        self.kan.tuple_aliases.insert(q.key.clone());
                    }
                    self.kan_alias(env, &q.ty, &p.ty, span);
                }
                self.kan_alias(env, &a.sub(&bind(ps, &args)), b, span);
            }
            (Sigma(ps), Sigma(qs)) => {
                for (p, q) in ps.iter().zip(qs) {
                    self.kan_alias(env, &p.ty, &q.ty, span);
                }
            }
            _ => {}
        }
    }

    // Forwarding a callback can discover both new calls and new bindings.
    // Pair them in either order, using the formal arrow on recursive edges.
    fn kan_callback(&mut self, calls: &mut BTreeMap<String, Vec<Rc<Callback>>>, call: Callback) {
        // For `x => f(x)`, resolve the lambda input before the captured f.
        // Its argument may be an index supplied alongside f in the outer call.
        let key = local_root(&call.target).map(|f| {
            call.args
                .iter()
                .filter_map(local_root)
                .find(|k| self.kan.lambda_inputs.contains(*k))
                .unwrap_or(f)
        });
        if let Some(key) = key
            && !self.kan.expanding.contains(key)
        {
            if let Some(sites) = self.kan.instances.get(key).cloned() {
                // Repeated forwarding edges can double the pending calls at
                // every level. Share only within this expansion: recursive
                // edges depend on the active binders, and reduction on scope.
                let mut seen = BTreeSet::new();
                for site in &sites {
                    if seen.insert((&site.0.scope, &site.1)) {
                        self.kan_dispatch(calls, key, &call, site);
                    }
                }
            }
            calls.entry(key.into()).or_default().push(Rc::new(call));
        } else {
            let ps = self
                .kan_params(&call.target, call.implicit)
                .unwrap_or(&call.params);
            let site = self.kan.record(call.origin, bind(ps, &call.args));
            for key in site.1.keys() {
                if let Some(uses) = calls.get(key).cloned() {
                    for use_site in uses {
                        self.kan_dispatch(calls, key, &use_site, &site);
                    }
                }
            }
        }
    }

    fn kan_dispatch(
        &mut self,
        calls: &mut BTreeMap<String, Vec<Rc<Callback>>>,
        key: &str,
        call: &Callback,
        (origin, sub): &(Origin, Subst),
    ) {
        if !self.kan.expanding.insert(key.into()) {
            self.kan
                .record(call.origin.clone(), bind(&call.params, &call.args));
            return;
        }
        let next = Callback {
            target: self.whnf_in(&origin.scope, &call.target.sub(sub), &Subst::new()),
            implicit: call.implicit,
            params: call.params.clone(),
            args: call.args.iter().map(|arg| arg.sub(sub)).collect(),
            origin: origin.clone(),
        };
        descend(|| self.kan_callback(calls, next));
        self.kan.expanding.remove(key);
    }

    pub(super) fn check_carriers(&mut self) -> Result<()> {
        const MOTIVES: [&str; 4] = [
            "builtin.Path.transport",
            "builtin.Path.transport_refl",
            "builtin.Path.induct",
            "builtin.Path.induct_refl",
        ];
        // Dispatch only populates instances. Without a carrier or a loaded
        // primitive motive there is no consumer, even via a forwarded call.
        if self.kan.carriers.is_empty() && !MOTIVES.iter().any(|q| self.headers.contains_key(*q)) {
            return Ok(());
        }
        let mut calls = BTreeMap::new();
        for call in std::mem::take(&mut self.kan.callbacks) {
            self.kan_callback(&mut calls, call);
        }
        for (key, uses) in calls {
            if !self.kan.instances.contains_key(&key) {
                for call in uses {
                    self.kan
                        .record(call.origin.clone(), bind(&call.params, &call.args));
                }
            }
        }
        // Primitive motives must be Kan at neutral arguments even if the two
        // endpoints coincide. Only traverse the finite primitive telescope.
        for name in MOTIVES {
            if let Some(p) = self.headers.get(name).and_then(|h| h.params.first())
                && let Some(sites) = self.kan.instances.remove(&p.key)
            {
                let signature = p.ty.clone();
                let key = p.key.clone();
                for site in sites {
                    let mut motive = site.1[&key].clone();
                    let mut ty = &signature;
                    while let Pi(xs, _, body) | Forall(xs, body) = &**ty {
                        let args = xs
                            .iter()
                            .map(|_| {
                                let key = self.key("kan");
                                let arg = T::local(&key);
                                self.kan.arbitrary.insert(key);
                                arg
                            })
                            .collect();
                        motive = if matches!(&**ty, Forall(..)) {
                            motive.instantiate(args)
                        } else {
                            motive.call(args)
                        };
                        ty = body;
                    }
                    self.kan.carriers.push((site.0.clone(), motive));
                }
            }
        }
        while let Some((origin, ty)) = self.kan.carriers.pop() {
            self.kan_at(&origin, &ty)?;
        }
        Ok(())
    }

    fn kan_at(&mut self, origin: &Origin, ty: &T) -> Result<()> {
        // Local facts were substituted at collection. Delayed reductions still
        // belong to the module that formed the type or supplied the argument.
        let env = Env {
            file: origin.file,
            scope: origin.scope.clone(),
            ..Env::default()
        };
        self.in_scope(&origin.scope, |c| {
            c.kan(&env, ty, origin.span, &mut BTreeMap::new())
        })
        .map_err(|p| p.at(origin.file))
    }

    fn kan(
        &mut self,
        env: &Env,
        input: &T,
        span: Span,
        active: &mut BTreeMap<String, T>,
    ) -> Result<()> {
        let ty = self.reduce(env, input);
        // A structurally recursive type family can expose the same neutral
        // match again under a constructor arm, even without a nominal cycle.
        if !self.kan.checked.insert((env.scope.clone(), ty.clone())) {
            return Ok(());
        }
        // Termination on concrete indices does not imply that unfolding a
        // family at a neutral index generates a finite set of distinct types.
        let family = match spine(input).last() {
            Some(Global(q, _) | Specialized(q, _, _)) => Some(q),
            _ => None,
        };
        if let Some(q) = family
            && active.insert(q.clone(), ty.clone()).is_some()
        {
            return Err(error(
                span,
                "non_kan_carrier",
                "cannot establish Kan structure for a changing recursive family",
            ));
        }
        descend(|| self.kan_shape(env, &ty, span, active))?;
        if let Some(q) = family {
            active.remove(q);
        }
        Ok(())
    }

    // Only formal inputs can defer a projected constraint to their callers.
    // A local tuple returned by a runtime action has no such guarantee.
    fn tuple_parameter(&self, key: &str) -> bool {
        self.kan.tuple_aliases.contains(key)
            || self.kan.lambda_inputs.contains(key)
            || self.headers.values().any(|h| {
                h.params
                    .iter()
                    .chain(&h.generics)
                    .any(|p| p.key == key && self.kan_input(p))
            })
    }

    fn kan_shape(
        &mut self,
        env: &Env,
        ty: &T,
        span: Span,
        active: &mut BTreeMap<String, T>,
    ) -> Result<()> {
        let invalid = || error(span, "non_kan_carrier", format!("{ty} is not a Kan type"));
        match &**ty {
            Universe(_) | Predicate(_) => {}
            Local(_) | Call(..) | Instantiate(..) | At(..) | Select(..) => {
                let Some(Local(key)) = spine(ty).last() else {
                    return Err(invalid());
                };
                if self.kan.arbitrary.contains(key) {
                    return Err(error(
                        span,
                        "non_kan_carrier",
                        "an arbitrary type need not be Kan",
                    ));
                }
                if self.kan.expanding.contains(key) {
                    return Err(invalid());
                }
                // A wall of p@i may itself return a family. Check the whole
                // fibre (e.g. p@i@j or p@i(x)) under each reachable face.
                for part in spine(ty) {
                    let At(_, coords, view) = part else { continue };
                    for sub in Self::boundary_cases(view, coords) {
                        self.kan(env, &ty.sub(&sub), span, active)?;
                    }
                }
                let Some(sites) = self.kan.instances.remove(key) else {
                    if spine(ty).any(|part| matches!(part, Select(..)))
                        && !self.tuple_parameter(key)
                    {
                        return Err(invalid());
                    }
                    return Ok(());
                };
                if matches!(&**ty, Local(_)) {
                    self.kan.carriers.extend(
                        sites
                            .into_iter()
                            .map(|site| (site.0.clone(), site.1[key].clone())),
                    );
                    return Ok(());
                }
                // Distinct uses of the same family can have different fibres.
                // Instantiating F in Box[F(x)] is not recursion on Box.
                self.kan.expanding.insert(key.clone());
                for site in &sites {
                    self.kan_at(&site.0, &ty.sub(&site.1))?;
                }
                self.kan.expanding.remove(key);
                self.kan.instances.insert(key.clone(), sites);
            }
            Pi(_, purity, _) if !purity.is_pure() => return Err(invalid()),
            Pi(ps, _, body) | Forall(ps, body) => {
                for p in ps {
                    self.kan(env, &p.ty, span, active)?;
                }
                self.kan(env, body, span, active)?;
            }
            Sigma(ps) => {
                for p in ps {
                    self.kan(env, &p.ty, span, active)?;
                }
            }
            Cube(_, body, _) => self.kan(env, body, span, active)?,
            Match(_, arms) => {
                for (_, body) in arms {
                    self.kan(env, body, span, active)?;
                }
            }
            Nominal(q, args) => {
                match q.as_str() {
                    "builtin.Ref" | "builtin.HostHandle" | "builtin.ByteBuffer" => {
                        return Err(invalid());
                    }
                    "builtin.Id" => return Ok(()),
                    "builtin.Path" => return self.kan(env, &args[0], span, active),
                    _ => {}
                }
                if let Some(previous) = active.get(q)
                    && !self.descending(env, previous, ty)
                {
                    return Err(invalid());
                }
                let previous = active.insert(q.clone(), ty.clone());
                let mut views = vec![ty.clone()];
                while let Some(view) = views.pop() {
                    let name = view.head().unwrap();
                    if let Some(cases) = self.world.branches.get(name).cloned() {
                        for case in cases {
                            if let Some(branch) = self.possible_case(env, &view, &case)? {
                                // An existential may hide any type, including a runtime arrow.
                                for arg in
                                    branch.args().iter().skip(self.headers[name].generics.len())
                                {
                                    if let Local(k) = &**arg
                                        && !view.contains(k)
                                    {
                                        self.kan.arbitrary.insert(k.clone());
                                    }
                                }
                                views.push(branch);
                            }
                        }
                    }
                    for (_, key, owner) in self.fields(&view) {
                        let field =
                            self.member_type_at(env, &key, &owner, &T::local("#kan-self"), &view)?;
                        self.kan(env, &field, span, active)?;
                    }
                }
                if let Some(old) = previous {
                    active.insert(q.clone(), old);
                } else {
                    active.remove(q);
                }
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_forwarding_keeps_one_pending_call_per_level() {
        let mut checker = Checker::default();
        let origin = |i| Origin {
            scope: "builtin".into(),
            file: 0,
            span: Span::new(i, i + 1),
        };
        for i in 0..10 {
            let site = Subst::from([(format!("f{i}"), T::local(&format!("f{}", i + 1)))]);
            checker.kan.record(origin(2 * i), site.clone());
            checker.kan.record(origin(2 * i + 1), site);
        }
        let mut calls = BTreeMap::new();
        checker.kan_callback(
            &mut calls,
            Callback {
                target: T::local("f0"),
                implicit: false,
                params: Rc::new([Slot::new("A", T::universe(0))]),
                args: vec![T::builtin("Int")],
                origin: origin(20),
            },
        );
        assert_eq!(calls.len(), 11);
        assert!(calls.values().all(|uses| uses.len() == 1));
    }
}
