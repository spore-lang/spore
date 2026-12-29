//! A result block introduces a private container. Collect names before
//! resolving bodies, and close each declaration over the lexical bindings
//! in scope at its definition. The extra argument group is internal: it
//! never participates in source arity or implicit parameter inference.
use super::*;

const UNAVAILABLE: &str = "#out-of-scope";

impl Checker {
    fn frame(&self, mut scope: &str) -> Option<&Env> {
        while !scope.is_empty() {
            if let Some(frame) = self.frames.get(scope) {
                return Some(frame);
            }
            scope = world::outer(scope);
        }
        None
    }
    pub(super) fn local_scope(&self, scope: &str) -> bool {
        self.frame(scope).is_some()
    }

    pub(super) fn enclosing(&self, d: &Decl) -> Env {
        let q = world::join(&d.scope, &world::local_name(&d.item));
        let Some(frame) = self.frame(&q) else {
            return Env::at(d);
        };
        let mut ctx = frame.clone();
        ctx.scope = d.scope.clone();
        ctx.owner = None;
        ctx.file = d.file;
        ctx.static_position = false;
        ctx
    }

    pub(super) fn start_block(
        &mut self,
        ctx: &mut Env,
        items: &[Statement],
    ) -> Result<Vec<String>> {
        let declarations = items
            .iter()
            .filter_map(|item| match item {
                Statement::Decl(d) => Some((**d).clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if declarations.is_empty() {
            return Ok(vec![]);
        }
        let scope = world::join(&ctx.scope, &self.key("#block"));
        self.invalidate_fact_heads();
        self.world
            .collect_scope(&scope, &declarations, ctx.file, false)?;
        let keys = self.world.children_of(&scope).cloned().collect::<Vec<_>>();
        for q in &keys {
            self.world.validate(q)?;
            let d = &self.world.defs[q];
            let name = world::local_name(&d.item);
            self.world.check_local(ctx.check_scope(), &name, d.span())?;
            Rc::make_mut(&mut ctx.locals).remove(&name);
            ctx.pending.remove(&name);
        }
        ctx.scope = scope.clone();
        self.frames.insert(scope, ctx.clone());
        Ok(keys)
    }

    pub(super) fn declare_local(&mut self, ctx: &Env, item: &Item) {
        let q = world::join(&ctx.scope, &world::local_name(item));
        self.frames.insert(q, ctx.clone());
    }

    pub(super) fn capture_frame(&mut self, q: &str, d: &Decl) {
        if d.item.body.is_none() || d.item.source != Source::Ordinary {
            return;
        }
        let Some(env) = self.frame(q) else { return };
        let mut slots = BTreeMap::new();
        for v in env
            .locals
            .values()
            .chain(env.shadowed.values())
            .chain(env.receiver.iter())
        {
            let Local(k) = &*v.term else { continue };
            let mut p = Slot::new(k, v.ty.clone());
            p.erased = env.erased.contains(k);
            if let Some(bound) = env.bounds.get(k)
                && env.receiver.as_ref().is_none_or(|r| r.ty != p.term())
            {
                let dictionary = Slot::new(k, bound.clone()).coercion_slot();
                slots.insert(dictionary.key.clone(), dictionary);
                for (key, ty) in env.other_bounds(k) {
                    let mut witness = Slot::new(k, ty.clone()).coercion_slot();
                    witness.key = key.clone();
                    slots.insert(key.clone(), witness);
                }
            }
            slots.insert(k.clone(), p);
        }
        for k in env.dimensions.values() {
            slots.insert(k.clone(), Slot::new(k, T::named("#dimension")));
        }
        if !slots.is_empty() {
            self.captures
                .insert(q.into(), slots.into_values().collect());
        }
    }

    fn referenced_lets(&self, body: &T) -> Option<Subst> {
        if self.let_bindings.is_empty() {
            return None;
        }
        // A shadowing binder can force substitution to copy the map. Only
        // include keys referenced here, regardless of earlier declarations.
        // As before, a local triggers the check. Once triggered, substitution
        // also handles metas and dimension coordinates with the same keys.
        let mut used = Subst::new();
        let mut has_local = false;
        body.for_each(|node| {
            for key in node.local_names() {
                if self.let_bindings.contains(key) {
                    has_local |= matches!(node, Local(_));
                    used.entry(key.clone())
                        .or_insert_with(|| T::local(UNAVAILABLE));
                }
            }
        });
        has_local.then_some(used)
    }

    pub(super) fn close_body(&mut self, q: &str, mut body: T) -> Result<T> {
        // A forward reference can fix the closure arity before its body
        // has been checked. Otherwise close over just the free inputs.
        if let Some(slots) = self.captures.get_mut(q) {
            if !self.fixed_captures.contains(q) {
                slots.retain(|p| body.contains(&p.key));
            }
            if slots.is_empty() {
                self.captures.remove(q);
            } else {
                body = body.lambda(slots);
            }
        }
        // Only a free occurrence changes under capture-avoiding
        // substitution. A reference through another declaration also
        // carries its environment explicitly, including shadowed lets.
        if let Some(used) = self.referenced_lets(&body)
            && body.sub(&used).contains(UNAVAILABLE)
        {
            return Err(self.world.defs[q].error(
                "uninitialized_capture",
                "a referenced declaration depends on a later local binding",
            ));
        }
        Ok(body)
    }

    pub(super) fn reference_term(&mut self, q: &str, levels: Vec<T>) -> T {
        if !self.report.image.definitions.contains_key(q) && self.captures.contains_key(q) {
            self.fixed_captures.insert(q.to_owned());
        }
        let args = self
            .captures
            .get(q)
            .into_iter()
            .flatten()
            .map(|s| s.term().argument(false, s.erased))
            .collect();
        T::from(Global(q.into(), levels)).instantiate(args)
    }
    pub(super) fn open_body<'t>(&self, q: &str, body: &'t T) -> &'t T {
        if self.captures.contains_key(q)
            && let Lambda(_, t) = &**body
        {
            return t;
        }
        body
    }
    pub(super) fn direct_name<'t>(&self, term: &'t T) -> Option<&'t str> {
        match &**term {
            Global(q, _) | Specialized(q, _, _) => Some(q),
            Instantiate(f, _) if matches!(&**f,Global(q, _) if self.captures.contains_key(q)) => {
                f.head()
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_referenced_lets_participate_in_capture_substitution() {
        let mut checker = Checker::default();
        checker
            .let_bindings
            .extend(["earlier", "x", "i", "m"].map(String::from));
        let at: T = At(T::named("p"), vec!["i".into()], Unit.into()).into();
        let meta: T = Meta("m".into()).into();
        let indices: T = Witness(vec![at, meta]).into();
        assert!(checker.referenced_lets(&indices).is_none());

        let bound: T = Let("x".into(), Unit.into(), T::local("x")).into();
        let body: T = Witness(vec![bound.clone(), indices]).into();
        let used = checker.referenced_lets(&body).unwrap();
        assert_eq!(
            used.keys().map(String::as_str).collect::<Vec<_>>(),
            ["i", "m", "x"]
        );
        assert!(!bound.sub(&used).contains(UNAVAILABLE));
        assert!(body.sub(&used).contains(UNAVAILABLE));
    }
}
