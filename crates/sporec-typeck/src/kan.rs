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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum CarrierKind {
    Kan,
    Acyclic,
}

#[derive(Default)]
struct Active {
    families: BTreeSet<String>,
    nominals: BTreeMap<String, Vec<T>>,
}

fn embeds(left: &T, right: &T) -> bool {
    let mut memo = BTreeMap::new();
    embeds_in(left, right, &mut memo)
}

fn embeds_in(left: &T, right: &T, memo: &mut BTreeMap<(usize, usize), bool>) -> bool {
    if Rc::ptr_eq(&left.0, &right.0) {
        return true;
    }
    let key = (Rc::as_ptr(&left.0) as usize, Rc::as_ptr(&right.0) as usize);
    if let Some(&cached) = memo.get(&key) {
        return cached;
    }
    let result = descend(|| {
        let right_children = form_children(right);
        if right_children
            .iter()
            .any(|child| embeds_in(left, child, memo))
        {
            return true;
        }
        if !same_head(left, right) {
            return false;
        }
        let left_children = form_children(left);
        let mut right_idx = 0;
        for lc in left_children {
            let mut matched = false;
            while right_idx < right_children.len() {
                let rc = right_children[right_idx];
                right_idx += 1;
                if embeds_in(lc, rc, memo) {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return false;
            }
        }
        true
    });
    memo.insert(key, result);
    result
}

fn same_head(left: &core::Form, right: &core::Form) -> bool {
    match (left, right) {
        (Nominal(a, _), Nominal(b, _))
        | (Global(a, _), Global(b, _))
        | (Specialized(a, ..), Specialized(b, ..)) => a == b,
        (Select(_, a), Select(_, b)) => a.name == b.name,
        (Bool(a), Bool(b)) => a == b,
        (Natural(a), Natural(b)) => a <= b,
        _ => std::mem::discriminant(left) == std::mem::discriminant(right),
    }
}

fn form_children(form: &core::Form) -> Vec<&T> {
    match form {
        Universe(_) | Local(_) | Meta(_) | Integer(_) | Rational(_) | Scalar(_) | MachineInt(_)
        | Float(_) | Text(_) | Bool(_) | Unit | Natural(_) => vec![],
        Nominal(_, args) | Global(_, args) | Witness(args) | Impossible(args) => {
            args.iter().collect()
        }
        Pi(slots, _, out) | Forall(slots, out) | Lambda(slots, out) => slots
            .iter()
            .map(|s| &s.ty)
            .chain(std::iter::once(out))
            .collect(),
        Sigma(slots) => slots.iter().map(|s| &s.ty).collect(),
        Predicate(arms) => arms.iter().map(|(_, t)| t).collect(),
        Argument { value, .. } | Select(value, _) | Block(value) => vec![value],
        Instantiate(f, args) | Call(f, args) => std::iter::once(f).chain(args.iter()).collect(),
        Record(ty, fields) => std::iter::once(ty)
            .chain(fields.iter().map(|(_, v)| v))
            .collect(),
        Match(scrutinee, arms) => std::iter::once(scrutinee)
            .chain(arms.iter().map(|(_, b)| b))
            .collect(),
        Rebuild { body, value, .. } | Let(_, body, value) | At(body, _, value) => {
            vec![body, value]
        }
        AtLevels(base, sub) => std::iter::once(base).chain(sub.values()).collect(),
        Cube(_, body, faces) => std::iter::once(body)
            .chain(faces.iter().map(|(_, t)| t))
            .collect(),
        Specialized(_, args, body) => args.iter().chain(std::iter::once(body)).collect(),
    }
}

#[derive(Default)]
pub(super) struct Obligations {
    carriers: Vec<(Origin, T)>,
    acyclic_carriers: Vec<(Origin, T)>,
    checked: BTreeSet<(CarrierKind, String, Vec<String>, T)>,
    expanded_locals: BTreeSet<(CarrierKind, String)>,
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

    pub(super) fn require_acyclic(&mut self, env: &Env, ty: &T, span: Span) {
        // Enforce acyclic carriers for Ref without blocking forward declarations.
        let ty = self.kan_term(env, ty);
        self.kan.acyclic_carriers.push((Origin::new(env, span), ty));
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
        const REF_OPS: [&str; 3] = ["builtin.Ref.new", "builtin.Ref.get", "builtin.Ref.set"];
        // Dispatch only populates instances. Without a carrier, Ref element,
        // or loaded primitive motive/op there is no consumer, even via forwarding.
        if self.kan.carriers.is_empty()
            && self.kan.acyclic_carriers.is_empty()
            && !MOTIVES.iter().any(|q| self.headers.contains_key(*q))
            && !REF_OPS.iter().any(|q| self.headers.contains_key(*q))
        {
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
                && let Some(sites) = self.kan.instances.get(&p.key).cloned()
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
        for name in REF_OPS {
            if let Some(p) = self.headers.get(name).and_then(|h| h.generics.first())
                && let Some(sites) = self.kan.instances.get(&p.key).cloned()
            {
                let key = p.key.clone();
                self.kan.acyclic_carriers.extend(
                    sites
                        .into_iter()
                        .map(|site| (site.0.clone(), site.1[&key].clone())),
                );
            }
        }
        while let Some((origin, ty)) = self.kan.carriers.pop() {
            self.check_carrier_at(&origin, &ty, CarrierKind::Kan)?;
        }
        while let Some((origin, ty)) = self.kan.acyclic_carriers.pop() {
            self.check_carrier_at(&origin, &ty, CarrierKind::Acyclic)?;
        }
        Ok(())
    }

    fn check_carrier_at(&mut self, origin: &Origin, ty: &T, mode: CarrierKind) -> Result<()> {
        // Local facts were substituted at collection. Delayed reductions still
        // belong to the module that formed the type or supplied the argument.
        let env = Env {
            file: origin.file,
            scope: origin.scope.clone(),
            ..Env::default()
        };
        self.in_scope(&origin.scope, |c| {
            c.check_carrier(&env, ty, origin.span, &mut Active::default(), mode)
        })
        .map_err(|p| p.at(origin.file))
    }

    fn check_carrier(
        &mut self,
        env: &Env,
        input: &T,
        span: Span,
        active: &mut Active,
        mode: CarrierKind,
    ) -> Result<()> {
        let ty = self.reduce(env, input);
        let arbitrary_for_ty: Vec<String> = self
            .kan
            .arbitrary
            .iter()
            .filter(|k| ty.contains(k))
            .cloned()
            .collect();
        // A structurally recursive type family can expose the same neutral
        // match again under a constructor arm, even without a nominal cycle.
        if !self
            .kan
            .checked
            .insert((mode, env.scope.clone(), arbitrary_for_ty, ty.clone()))
        {
            return Ok(());
        }
        // Termination on concrete indices does not imply that unfolding a
        // family at a neutral index generates a finite set of distinct types.
        let family = match spine(input).last() {
            Some(Global(q, _) | Specialized(q, _, _)) => Some(q),
            _ => None,
        };
        if let Some(q) = family
            && !active.families.insert(q.clone())
        {
            let (code, message) = match mode {
                CarrierKind::Kan => (
                    "non_kan_carrier",
                    "cannot establish Kan structure for a changing recursive family",
                ),
                CarrierKind::Acyclic => (
                    "non_acyclic_ref",
                    "cannot establish acyclicity for a changing recursive family",
                ),
            };
            return Err(error(span, code, message));
        }
        let result = descend(|| self.check_carrier_shape(env, &ty, span, active, mode));
        if let Some(q) = family {
            active.families.remove(q);
        }
        result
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

    fn check_carrier_shape(
        &mut self,
        env: &Env,
        ty: &T,
        span: Span,
        active: &mut Active,
        mode: CarrierKind,
    ) -> Result<()> {
        let invalid = || match mode {
            CarrierKind::Kan => error(span, "non_kan_carrier", format!("{ty} is not a Kan type")),
            CarrierKind::Acyclic => error(
                span,
                "non_acyclic_ref",
                format!("{ty} cannot be stored in a Ref (may introduce reference cycles)"),
            ),
        };
        match &**ty {
            Universe(_) | Predicate(_) => {}
            Local(_) | Call(..) | Instantiate(..) | At(..) | Select(..) => {
                let Some(Local(key)) = spine(ty).last() else {
                    return Err(invalid());
                };
                if self.kan.arbitrary.contains(key) {
                    let (code, message) = match mode {
                        CarrierKind::Kan => {
                            ("non_kan_carrier", "an arbitrary type need not be Kan")
                        }
                        CarrierKind::Acyclic => (
                            "non_acyclic_ref",
                            "an arbitrary type cannot be proven acyclic for Ref",
                        ),
                    };
                    return Err(error(span, code, message));
                }
                if self.kan.expanding.contains(key) {
                    return Err(invalid());
                }
                // A wall of p@i may itself return a family. Check the whole
                // fibre (e.g. p@i@j or p@i(x)) under each reachable face.
                for part in spine(ty) {
                    let At(_, coords, view) = part else { continue };
                    for sub in Self::boundary_cases(view, coords) {
                        self.check_carrier(env, &ty.sub(&sub), span, active, mode)?;
                    }
                }
                let Some(sites) = self.kan.instances.get(key).cloned() else {
                    if spine(ty).any(|part| matches!(part, Select(..)))
                        && !self.tuple_parameter(key)
                    {
                        return Err(invalid());
                    }
                    return Ok(());
                };
                if matches!(&**ty, Local(_)) {
                    if self.kan.expanded_locals.insert((mode, key.clone())) {
                        let queue = match mode {
                            CarrierKind::Kan => &mut self.kan.carriers,
                            CarrierKind::Acyclic => &mut self.kan.acyclic_carriers,
                        };
                        queue.extend(
                            sites
                                .into_iter()
                                .map(|site| (site.0.clone(), site.1[key].clone())),
                        );
                    }
                    return Ok(());
                }
                // Distinct uses of the same family can have different fibres.
                // Instantiating F in Box[F(x)] is not recursion on Box.
                self.kan.expanding.insert(key.clone());
                for site in &sites {
                    self.check_carrier_at(&site.0, &ty.sub(&site.1), mode)?;
                }
                self.kan.expanding.remove(key);
            }
            Pi(_, purity, _) if mode == CarrierKind::Kan && !purity.is_pure() => {
                return Err(invalid());
            }
            Pi(..) | Forall(..) if mode == CarrierKind::Acyclic => return Err(invalid()),
            Pi(ps, _, body) | Forall(ps, body) => {
                for p in ps {
                    self.check_carrier(env, &p.ty, span, active, mode)?;
                }
                self.check_carrier(env, body, span, active, mode)?;
            }
            Sigma(ps) => {
                let mut added = vec![];
                let result = (|| {
                    for p in ps {
                        if !(mode == CarrierKind::Acyclic && p.erased) {
                            self.check_carrier(env, &p.ty, span, active, mode)?;
                        }
                        if p.key != "_" && self.kan.arbitrary.insert(p.key.clone()) {
                            added.push(p.key.clone());
                        }
                    }
                    Ok(())
                })();
                for key in added {
                    self.kan.arbitrary.remove(&key);
                }
                result?;
            }
            Cube(..) if mode == CarrierKind::Acyclic => return Err(invalid()),
            Cube(_, body, _) => self.check_carrier(env, body, span, active, mode)?,
            Match(_, arms) => {
                for (arm_head, body) in arms {
                    let mut binders = vec![];
                    arm_head.pattern.binders(&mut binders);
                    let mut added = vec![];
                    for key in binders {
                        if key != "_" && self.kan.arbitrary.insert(key.clone()) {
                            added.push(key);
                        }
                    }
                    let result = self.check_carrier(env, body, span, active, mode);
                    for key in added {
                        self.kan.arbitrary.remove(&key);
                    }
                    result?;
                }
            }
            Nominal(q, args) => {
                match (mode, q.as_str()) {
                    (
                        CarrierKind::Kan,
                        "builtin.Ref" | "builtin.HostHandle" | "builtin.ByteBuffer",
                    ) => {
                        return Err(invalid());
                    }
                    (CarrierKind::Acyclic, "builtin.Ref" | "builtin.Path") => {
                        return Err(invalid());
                    }
                    (
                        CarrierKind::Acyclic,
                        "builtin.Id" | "builtin.ByteBuffer" | "builtin.HostHandle",
                    )
                    | (CarrierKind::Kan, "builtin.Id") => return Ok(()),
                    (CarrierKind::Kan, "builtin.Path") => {
                        return self.check_carrier(env, &args[0], span, active, mode);
                    }
                    _ => {}
                }
                if args.is_empty() {
                    let mut fresh = Active::default();
                    return self.check_nominal_body(env, ty, span, &mut fresh, mode);
                }
                if active
                    .nominals
                    .get(q)
                    .is_some_and(|stack| stack.iter().any(|prev| embeds(prev, ty)))
                {
                    return Err(invalid());
                }
                active
                    .nominals
                    .entry(q.clone())
                    .or_default()
                    .push(ty.clone());
                let result = self.check_nominal_body(env, ty, span, active, mode);
                if let Some(stack) = active.nominals.get_mut(q) {
                    stack.pop();
                    if stack.is_empty() {
                        active.nominals.remove(q);
                    }
                }
                result?;
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }

    fn check_nominal_body(
        &mut self,
        env: &Env,
        ty: &T,
        span: Span,
        active: &mut Active,
        mode: CarrierKind,
    ) -> Result<()> {
        let mut views = vec![ty.clone()];
        while let Some(view) = views.pop() {
            let name = view.head().unwrap();
            if let Some(cases) = self.world.branches.get(name).cloned() {
                for case in cases {
                    if let Some(branch) = self.possible_case(env, &view, &case)? {
                        // An existential may hide any type, including a runtime arrow.
                        for arg in branch.args().iter().skip(self.headers[name].generics.len()) {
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
                if mode == CarrierKind::Acyclic && self.world.defs[&key].item.erased {
                    continue;
                }
                let field =
                    self.member_type_at(env, &key, &owner, &T::local("#kan-self"), &view)?;
                self.check_carrier(env, &field, span, active, mode)?;
            }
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

    #[test]
    fn homeomorphic_embedding_distinguishes_nested_containers_from_growth() {
        let int = T::builtin("Int");
        let bool_ty = T::builtin("Bool");
        let str_ty = T::builtin("Str");
        let entry = T::from(Nominal("Entry".into(), vec![]));
        let list = |elem: T| T::from(Nominal("builtin.List".into(), vec![elem]));
        let group = |elem: T| T::from(Nominal("Group".into(), vec![elem]));
        let nest = |elem: T| T::from(Nominal("Nest".into(), vec![elem]));

        assert!(!embeds(&list(entry), &list(str_ty)));
        assert!(!embeds(&list(group(int.clone())), &list(int.clone())));
        assert!(embeds(&nest(int.clone()), &nest(list(int.clone()))));

        let n1 = T::from(Natural(num_bigint::BigInt::from(1)));
        let n2 = T::from(Natural(num_bigint::BigInt::from(2)));
        assert!(!embeds(&n2, &n1));
        assert!(embeds(&n1, &n2));

        let two = T::from(Sigma(vec![
            Slot::unnamed(int.clone()),
            Slot::unnamed(int.clone()),
        ]));
        let three = T::from(Sigma(vec![
            Slot::unnamed(int.clone()),
            Slot::unnamed(bool_ty),
            Slot::unnamed(int),
        ]));
        assert!(embeds(&two, &three));
    }

    #[test]
    fn erased_sigma_binders_remain_arbitrary_for_later_acyclic_slots() {
        let mut checker = Checker {
            module: "builtin".into(),
            ..Checker::default()
        };
        let env = Env {
            scope: "builtin".into(),
            ..Env::default()
        };
        let mut active = Active::default();
        let bad_sigma = T::from(Sigma(vec![
            Slot {
                key: "T".into(),
                ty: T::universe(0),
                erased: true,
                upper: false,
            },
            Slot::unnamed(T::local("T")),
        ]));
        let err = checker
            .check_carrier(
                &env,
                &bad_sigma,
                Span::new(0, 1),
                &mut active,
                CarrierKind::Acyclic,
            )
            .unwrap_err();
        assert_eq!(err.code, "non_acyclic_ref");

        let ok_sigma = T::from(Sigma(vec![
            Slot {
                key: "hidden".into(),
                ty: T::from(Nominal("builtin.Ref".into(), vec![T::builtin("Int")])),
                erased: true,
                upper: false,
            },
            Slot::unnamed(T::builtin("Int")),
        ]));
        checker
            .check_carrier(
                &env,
                &ok_sigma,
                Span::new(0, 1),
                &mut active,
                CarrierKind::Acyclic,
            )
            .unwrap();
    }
}
