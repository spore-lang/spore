//! Nominal families, static views, records and instance members.
use super::*;
use world::{instance, join, outer};

impl Checker {
    pub(super) fn parents(&self, ty: &T) -> Vec<T> {
        let Some(q) = ty.head() else { return vec![] };
        let subst = self.member_subst(q, ty);
        self.bases
            .get(q)
            .into_iter()
            .flatten()
            .map(|p| p.sub(&subst))
            .collect()
    }

    pub(super) fn layout(&mut self, q: &str) -> Result<()> {
        self.in_scope(q, |c| c.check_layout(q))
    }

    fn check_layout(&mut self, q: &str) -> Result<()> {
        descend(|| {
            if self.bases.contains_key(q) {
                return Ok(());
            }
            let d = self.world.defs[q].clone();
            // A parent may validate a default pattern that mentions this
            // branch. Install its layout before entering the child.
            if d.item.kind == Kind::Case && !self.rebuilding.contains(&d.scope) {
                self.layout(&d.scope)?;
                if self.bases.contains_key(q) {
                    return Ok(());
                }
            }
            if !self.rebuilding.insert(q.into()) {
                return Err(d.error("cyclic_parent", "cyclic type hierarchy"));
            }
            let h = self.header(q)?;
            let env = &h.env;
            let mut bases = vec![];
            let mut explicit = vec![];
            if let Some(x) = &d.item.parent {
                explicit.push(x.clone())
            }
            for (subject, upper, target) in &d.item.constraints {
                let (obj, args) = split_args(subject);
                if let Term::Name(name, levels) = &obj.node
                    && name == &d.item.name.node
                {
                    let levels_ok = levels.is_empty()
                        || levels.len() == d.item.levels.len()
                            && levels
                                .iter()
                                .zip(&d.item.levels)
                                .all(|(l, expected)| matches!(l, ast::Level::Var(v) if v == expected));
                    let args_ok = args.len() == d.item.generics.len()
                        && args.iter().zip(&d.item.generics).all(|(a, p)| {
                            matches!(&a.node, Term::Name(n, ls) if ls.is_empty() && n == &p.name.node)
                        });
                    if !levels_ok || !args_ok {
                        return Err(error(
                            subject.span,
                            "where_subject",
                            "expected the declaration applied to its parameters in order",
                        ));
                    }
                    if *upper {
                        explicit.push(target.clone());
                    }
                } else if !d.item.generics.iter().any(|g| {
                    matches!(&subject.node, Term::Name(n, ls) if ls.is_empty() && n == &g.name.node)
                }) {
                    return Err(error(
                        subject.span,
                        "where_subject",
                        "unrelated where subject",
                    ));
                }
            }
            if d.item.kind == Kind::Case {
                let count = self.headers[&d.scope].generics.len();
                bases.push(self.generic_view(&d.scope, &h.generics[..count]));
            }
            let mut assigned = false;
            for target in explicit {
                let p = self.type_term(env, &target)?;
                let p = self.whnf(&p);
                if let Nominal(n, _) = &*p {
                    if d.item.kind == Kind::Case && n == &d.scope {
                        if assigned && !self.equal(env, &bases[0], &p) {
                            return Err(d.error(
                                "case_index",
                                "a branch cannot inject into incompatible family instances",
                            ));
                        }
                        assigned = true;
                        bases[0] = p;
                        continue;
                    }
                    if self.world.branches.contains_key(n) && !self.world.branches.contains_key(q) {
                        return Err(d.error(
                            "closed_family",
                            "an external declaration must select an existing branch",
                        ));
                    }
                    if self.world.defs.contains_key(n) {
                        self.layout(n)?;
                    }
                }
                if !matches!(&*p,Nominal(n,_) if self.world.defs.get(n).is_some_and(|d|
                        matches!(d.item.kind,Kind::Type|Kind::Case) && d.item.source==Source::Ordinary))
                {
                    return Err(d.error(
                        "E_RELATION_INCOMPLETE",
                        "the declared parent has no inheritable instance layout",
                    ));
                }
                bases.push(p)
            }
            let mut hierarchy = vec![];
            for base in &bases {
                if let Some(name) = base.head() {
                    hierarchy.push(name.to_owned());
                    if let Some(ancestors) = self.report.image.parents.get(name) {
                        hierarchy.extend(ancestors.iter().cloned());
                    }
                }
            }
            self.image_mut().parents.insert(q.into(), hierarchy);
            self.bases.insert(q.into(), bases);
            self.rebuilding.remove(q);
            let target = self.generic_view(q, &h.generics);
            self.register_indices(q, &target)?;
            let members = self.world.children_of(q).cloned().collect::<Vec<_>>();
            for name in &members {
                let m = self.world.defs[name].clone();
                if !instance(m.item.kind) {
                    continue;
                }
                if m.item.kind == Kind::Field {
                    self.header(name)?;
                }
            }
            if let Some(a) = self.world.field_rules.get(q).cloned() {
                if self.world.branches.contains_key(q) || d.item.source != Source::Ordinary {
                    return Err(a.error("invalid_projection", "field rules require a leaf record"));
                }
                let Some(body) = a.item.body.as_ref() else {
                    return Err(a.error(
                        "invalid_projection",
                        "a super projection names one independent field",
                    ));
                };
                let Term::Name(field, levels) = &body.node else {
                    return Err(a.error(
                        "invalid_projection",
                        "a super projection names one independent field",
                    ));
                };
                let Some((key, base)) = self.lookup_member(&target, field) else {
                    return Err(a.error("invalid_projection", "unknown field"));
                };
                if !a.trusted {
                    self.record_instance_member(a.file, body.span, &key);
                }
                let slot = &self.world.defs[&key];
                if !levels.is_empty()
                    || slot.item.kind != Kind::Field
                    || slot.item.erased
                    || slot.item.public.as_deref() != Some("")
                    || !slot.item.levels.is_empty()
                {
                    return Err(a.error(
                        "invalid_projection",
                        "the projection must be a retained field",
                    ));
                }
                let ty = self.member_type(env, &key, &base, &T::local("self"))?;
                if ty.contains("self") || ty.head() == Some(q) {
                    return Err(a.error("invalid_projection", "dependent or recursive projection"));
                }
                if let Some(annotation) = &a.item.annotation {
                    let expected = self.type_term(env, annotation)?;
                    if !self.equal(env, &ty, &expected) {
                        return Err(a.error(
                            "invalid_projection",
                            "the projection annotation must equal the stored field type",
                        ));
                    }
                }
                if a.item.kind == Kind::Refines
                    && self
                        .fields(&target)
                        .iter()
                        .any(|(n, k, _)| n != field && !self.world.defs[k].item.erased)
                {
                    return Err(a.error(
                        "invalid_projection",
                        "refines requires a single retained field",
                    ));
                }
                self.projections.insert(q.into(), (field.clone(), ty));
            }
            if let Some(rule) = self.world.defs.get(&join(q, "match")).cloned() {
                let p = rule.item.pattern.as_ref().unwrap();
                let mut owner = &d;
                while owner.item.kind == Kind::Case {
                    if self.world.defs.contains_key(&join(&owner.scope, "match")) {
                        return Err(
                            rule.error("default_match", "a case inherits its family's default")
                        );
                    }
                    owner = &self.world.defs[&owner.scope];
                }
                self.default_pattern(env, p, &target, rule.span())?;
            }
            Ok(())
        })
    }

    pub(super) fn fields(&self, ty: &T) -> Vec<(String, String, T)> {
        let mut fields = vec![];
        for p in self.parents(ty) {
            for f in self.fields(&p) {
                if self
                    .lookup_member(ty, &f.0)
                    .is_some_and(|(m, _)| self.world.defs[&m].item.kind != Kind::Field)
                {
                    continue;
                }
                if !fields.iter().any(|old: &(String, String, T)| old.0 == f.0) {
                    fields.push(f)
                }
            }
        }
        if let Some(q) = ty.head() {
            for name in self.world.children_of(q) {
                let item = &self.world.defs[name].item;
                if !matches!(item.kind, Kind::Field | Kind::Property | Kind::Method) {
                    continue;
                }
                let k = &item.name.node;
                fields.retain(|(n, _, _)| n != k);
                if item.kind == Kind::Field {
                    fields.push((k.clone(), name.clone(), ty.clone()));
                }
            }
        }
        fields
    }
    pub(super) fn lookup_member(&self, ty: &T, n: &str) -> Option<(String, T)> {
        self.resolve_member::<false>(ty, n)
            .map(|(key, owner, _)| (key, owner))
    }

    fn resolve_member<const TRACE: bool>(&self, ty: &T, n: &str) -> Option<(String, T, Vec<T>)> {
        let owner = ty.head()?;
        let q = join(owner, n);
        let alt = join(owner, &format!("#instance:{n}"));
        let (key, owner, mut path) = if self.world.defs.contains_key(&alt) {
            (alt, ty.clone(), Vec::new())
        } else if self
            .world
            .defs
            .get(&q)
            .is_some_and(|d| instance(d.item.kind))
        {
            (q, ty.clone(), Vec::new())
        } else {
            // A second path to an open slot cannot undo a fixed member.
            self.parents(ty)
                .into_iter()
                .filter_map(|p| self.resolve_member::<TRACE>(&p, n))
                .max_by_key(|(member, ..)| self.world.defs[member].item.kind != Kind::Field)?
        };
        // Unwind only along the winning path. No second search through parents.
        if TRACE {
            path.push(ty.clone());
        }
        Some((key, owner, path))
    }
    pub(super) fn ensure_layout(&mut self, ty: &T) -> Result<()> {
        if let Some(q) = ty.head()
            && self
                .world
                .defs
                .get(q)
                .is_some_and(|d| matches!(d.item.kind, Kind::Type | Kind::Case))
            && !self.rebuilding.contains(q)
        {
            self.layout(q)?;
        }
        Ok(())
    }
    pub(super) fn member_type(
        &mut self,
        env: &Env,
        key: &str,
        view: &T,
        receiver: &T,
    ) -> Result<T> {
        self.member_type_at(env, key, view, receiver, view)
    }
    pub(super) fn member_type_at(
        &mut self,
        env: &Env,
        key: &str,
        view: &T,
        receiver: &T,
        complete: &T,
    ) -> Result<T> {
        self.member_signature(env, key, view, receiver, complete, complete)
    }
    fn member_signature(
        &mut self,
        env: &Env,
        key: &str,
        view: &T,
        receiver: &T,
        complete: &T,
        upper: &T,
    ) -> Result<T> {
        let header = self.header(key)?;
        let k = self.world.defs[key].item.kind;
        let ty = match header.ty(k == Kind::Method) {
            Some(t) => t,
            None => self.definition(key)?,
        };
        let owner = outer(key);
        // Substitute a specialization into dependent slots even when the
        // receiver is a neutral variable. Unfolding a concrete constructor
        // is insufficient for parameters, proofs and open definitions.
        let receiver_key = format!("{owner}#self");
        let mut ty = ty;
        if upper != view && ty.contains(&receiver_key) {
            let mut names = BTreeSet::new();
            ty.for_each(|node| {
                if let Select(x, core::Projection { name: n, .. }) = node
                    && matches!(&**x,Local(k) if k == &receiver_key)
                {
                    names.insert(n.clone());
                }
            });
            let mut replacements = Subst::new();
            let span = self.world.defs[key].span();
            for name in names {
                if let Some((m, base)) = self.lookup_member(upper, &name)
                    && matches!(self.world.defs[&m].item.kind, Kind::Property | Kind::Method)
                {
                    let value =
                        self.bind_member(env, &m, &base, &T::local(&receiver_key), complete, span)?;
                    replacements.insert(name, value);
                }
            }
            fn specialize(t: &T, receiver: &str, slots: &Subst) -> T {
                if let Select(x, core::Projection { name: n, .. }) = &**t
                    && matches!(&**x,Local(k) if k==receiver)
                    && let Some(term) = slots.get(n)
                {
                    return term.clone();
                }
                t.map(&mut |x| specialize(x, receiver, slots))
            }
            if !replacements.is_empty() {
                ty = specialize(&ty, &receiver_key, &replacements);
            }
        }
        let mut subst = self.member_subst_in(env, owner, view);
        subst.insert(format!("{owner}#self"), receiver.clone());
        subst.insert(format!("{owner}#Self"), complete.clone());
        Ok(self.resolve_levels(&self.resolve_levels(&ty).sub(&subst)))
    }
    pub(super) fn select(&mut self, env: &Env, obj: Value, n: &str, span: Span) -> Result<Value> {
        let complete = self.whnf(&obj.ty);
        let mut view = env.upper(&complete).clone();
        if matches!(&*complete, Local(_)) {
            let candidates = env.all_bounds(&complete);
            if candidates.len() > 1 {
                let mut selected: Option<(String, T)> = None;
                let mut chosen: Option<T> = None;
                for candidate in candidates {
                    self.ensure_layout(&candidate)?;
                    if let Some(member) = self.lookup_member(&candidate, n) {
                        if let Some(existing) = &selected
                            && *existing != member
                        {
                            let prev = chosen.as_ref().unwrap();
                            if self.compatible(env, &candidate, prev)
                                && !self.compatible(env, prev, &candidate)
                            {
                                selected = Some(member);
                                chosen = Some(candidate);
                                continue;
                            }
                            if self.compatible(env, prev, &candidate)
                                && !self.compatible(env, &candidate, prev)
                            {
                                continue;
                            }
                            return Err(error(
                                span,
                                "ambiguous_member",
                                format!("multiple bounds provide '{n}'"),
                            ));
                        }
                        if selected.is_none() {
                            selected = Some(member);
                            chosen = Some(candidate);
                        }
                    }
                }
                if let Some(candidate) = chosen {
                    view = candidate;
                }
            } else if let Some(candidate) = candidates.into_iter().next() {
                view = candidate;
            }
        }
        // An abstract upper bound may be supplied by a stored
        // projection. Only its converted view has the owner's members.
        if view != complete && env.receiver.as_ref().is_none_or(|r| r.ty != complete) {
            let receiver = self.restrict_view(env, &obj, &complete, &view, span)?;
            return self.select(env, Value::new(receiver, view).with(obj.flow), n, span);
        }
        if let Sigma(fields) = &*view {
            let i = n
                .parse::<usize>()
                .ok()
                .or_else(|| fields.iter().position(|p| core::name(&p.key) == n))
                .ok_or_else(|| error(span, "unknown_member", "unknown tuple member"))?;
            let ty = obj
                .term
                .tuple_field_type(fields, i)
                .ok_or_else(|| error(span, "unknown_member", "tuple index outside its arity"))?;
            return Ok(Value::new(obj.term.select(&i.to_string()), ty).with(obj.flow));
        }
        self.ensure_layout(&view)?;
        let resolved = if self.selections.is_some() && !env.trusted {
            self.resolve_member::<true>(&view, n)
        } else {
            self.resolve_member::<false>(&view, n)
        };
        let Some((key, owner, mut path)) = resolved else {
            return Err(error(
                span,
                "unknown_member",
                format!("'{view}' has no instance member '{n}'"),
            ));
        };
        let decl = self.world.defs[&key].clone();
        if !self.world.visible(&key, &env.scope) && env.scope != decl.scope && !n.starts_with("as ")
        {
            return Err(error(span, "private_member", format!("'{key}' is private")));
        }
        if decl.item.erased && !env.static_position {
            return Err(error(
                span,
                "erased_read",
                format!("cannot read erased field '{key}'"),
            ));
        }
        if !env.trusted {
            self.record_instance_member(env.file, span, &key);
        }
        let ty = self.member_signature(env, &key, &owner, &obj.term, &complete, &view)?;
        let term = if decl.item.kind == Kind::Field {
            obj.term.field(outer(&key), n)
        } else {
            self.kan_member(env, &key, owner.args(), Some(&complete), span);
            self.bind_member(env, &key, &owner, &obj.term, &complete, span)?
        };
        if decl.item.erased {
            self.erased_reads.insert(term.clone());
        }
        if let Some(selections) = &mut self.selections
            && !env.trusted
        {
            path.reverse();
            let site = SelectionSite {
                file: env.file,
                start: span.start,
                end: span.end,
                interpretation: matches!(decl.item.kind, Kind::AsType | Kind::AsFn),
            };
            selections.insert(
                site,
                MemberSelection {
                    file: env.file,
                    span,
                    key: core::unqualify(&key).to_owned(),
                    kind: decl.item.kind,
                    path,
                    self_type: complete,
                    ty: ty.clone(),
                },
            );
        }
        Ok(Value::new(term, ty).with(obj.flow))
    }
    pub(super) fn instance_substitution(
        &mut self,
        env: &Env,
        key: &str,
        view: &T,
        span: Span,
    ) -> Result<Subst> {
        let base = outer(key);
        let mut sub = self.member_subst_in(env, base, view);
        if let Some(h) = self.headers.get(base)
            && h.generics.iter().any(|p| p.upper)
        {
            let h = h.clone();
            let ps = self.sub_level_slots(&h.generics, &sub);
            sub.extend(self.coercion_arguments(env, &ps, view.args(), span)?);
            for (p, ty) in ps.iter().zip(view.args()) {
                for (key, bound) in h.env.other_bounds(&p.key) {
                    let bound = self.resolve_levels(bound).sub(&sub);
                    let witness = self.bound_witness(env, ty, &bound, span)?;
                    sub.insert(key.clone(), witness);
                }
            }
        }
        Ok(sub)
    }
    pub(super) fn bind_member(
        &mut self,
        env: &Env,
        key: &str,
        owner: &T,
        receiver: &T,
        complete: &T,
        span: Span,
    ) -> Result<T> {
        self.definition(key)?;
        let scope = outer(key);
        let self_type = format!("{scope}#Self");
        let function = if let Some(def) = self.report.image.definitions.get(key).cloned()
            && (!owner.args().is_empty()
                || def.body.contains(&self_type) && complete.head() != Some(self_type.as_str()))
        {
            let mut sub = self.instance_substitution(env, key, owner, span)?;
            sub.insert(self_type, complete.clone());
            let body = self.resolve_levels(
                &self
                    .resolve_levels(self.open_body(key, &def.body))
                    .sub(&sub),
            );
            T::from(Specialized(
                key.into(),
                vec![owner.clone(), complete.clone()],
                body,
            ))
        } else if !owner.args().is_empty() {
            let body = self.reference_term(key, vec![]);
            T::from(Specialized(
                key.into(),
                vec![owner.clone(), complete.clone()],
                body,
            ))
        } else {
            self.reference_term(key, vec![])
        };
        Ok(function.call(vec![receiver.clone()]))
    }
    pub(super) fn interpret(
        &mut self,
        env: &Env,
        obj: &Value,
        kind: Kind,
        span: Span,
    ) -> Result<Option<Value>> {
        let name = world::special(kind);
        let view = self.whnf(&obj.ty);
        if self
            .lookup_member(&view, name)
            .is_none_or(|(_, v)| v.head() != view.head())
        {
            return Ok(None);
        }
        let selected = self.select(env, obj.clone(), name, span)?;
        if self.conflicts_with(env, &view, &selected.ty) {
            return Err(error(
                span,
                "ambiguous_interpretation",
                "a projection already supplies this interpretation",
            ));
        }
        Ok(Some(selected))
    }
    pub(super) fn record_instance_member(&mut self, file: usize, span: Span, key: &str) {
        let Some(decl) = self.world.defs.get(key) else {
            return;
        };
        if !instance(decl.item.kind) || matches!(decl.item.kind, Kind::AsType | Kind::AsFn) {
            return;
        }
        let target = (!decl.trusted).then_some((decl.file, decl.span()));
        self.report.instance_members.insert(
            (file, span.end),
            InstanceMember {
                key: core::unqualify(key).to_owned(),
                target,
            },
        );
    }

    pub(super) fn construct(
        &mut self,
        env: &Env,
        x: &Expr,
        ty: &T,
        fields: &[(ast::Located<String>, Expr)],
    ) -> Result<Value> {
        let ty = self.whnf(ty);
        let Some(q) = ty.head() else {
            return Err(error(
                x.span,
                "invalid_constructor",
                "expected a nominal constructor",
            ));
        };
        let Some(d) = self.world.defs.get(q).cloned() else {
            return Err(error(
                x.span,
                "invalid_constructor",
                format!("unknown constructor {q}"),
            ));
        };
        if !matches!(d.item.kind, Kind::Type | Kind::Case)
            || d.item.source == Source::Primitive
            || self.world.branches.contains_key(q)
        {
            return Err(error(
                x.span,
                "invalid_constructor",
                format!("'{q}' is not a record constructor"),
            ));
        }
        self.layout(q)?;
        if !env.static_position {
            for (key, value) in self.report.image.case_arguments(&ty) {
                if self.reads_erased(env, &value) {
                    self.erased_indices.insert(key, (env.file, x.span));
                }
            }
        }
        let mut pending = self.fields(&ty);
        let mut inputs = vec![];
        for (field, y) in fields {
            let n = &field.node;
            let Some(i) = pending.iter().position(|(name, _, _)| name == n) else {
                return Err(error(
                    y.span,
                    "unknown_field",
                    format!("invalid or repeated field '{n}'"),
                ));
            };
            let (_, key, view) = pending.remove(i);
            if !self.world.visible(&key, &env.scope) {
                return Err(error(
                    y.span,
                    "private_member",
                    format!("'{key}' is private"),
                ));
            }
            if !env.trusted {
                self.record_instance_member(env.file, field.span, &key);
            }
            inputs.push((n.clone(), key, view, Some(y)));
        }
        for (n, key, view) in pending {
            if self.world.defs[&key].item.body.is_none() {
                return Err(error(
                    x.span,
                    "missing_field",
                    format!("missing '{n}' in {ty}"),
                ));
            }
            inputs.push((n, key, view, None));
        }

        // Solve the telescope in dependency order, but emit the original
        // evaluation order. A missing slot has an opaque local identity,
        // never the default of an ancestor or an invented proof.
        let keys = inputs.iter().map(|(n, ..)| self.key(n)).collect::<Vec<_>>();
        let mut unknown = keys.iter().cloned().collect::<BTreeSet<_>>();
        let snapshot = T::from(Record(
            ty.clone(),
            inputs
                .iter()
                .zip(&keys)
                .map(|((n, ..), k)| (n.clone(), T::local(k)))
                .collect(),
        ));
        let mut values = vec![None; inputs.len()];
        let mut flow = Purity::default();
        let mut known = Subst::new();
        while !unknown.is_empty() {
            let count = unknown.len();
            for (i, (_, key, view, y)) in inputs.iter().enumerate() {
                if !unknown.contains(&keys[i]) {
                    continue;
                }
                let field = self.world.defs[key].clone();
                let erased = field.item.erased;
                let value = if let Some(y) = y {
                    let member = self.member_type_at(env, key, view, &snapshot, &ty)?;
                    let want = completion::project_fields(&member, &snapshot).sub(&known);
                    let want = self.reduce(env, &want);
                    if want.any(&|f| matches!(f,Local(k) if unknown.contains(k))) {
                        continue;
                    }
                    let mut ctx = env.clone();
                    ctx.static_position |= erased;
                    let v = self.infer(&ctx, y, Some(&want))?;
                    let execute = !v.flow.is_pure();
                    if erased && execute && !env.static_position {
                        self.infer(env, y, Some(&want))?;
                    }
                    flow.merge(v.flow);
                    if !execute {
                        known.insert(keys[i].clone(), v.term.clone());
                    }
                    v.term.argument(execute, erased)
                } else {
                    let term = self.default_value(env, key, view, x.span)?;
                    known.insert(keys[i].clone(), term.clone());
                    term.argument(false, erased)
                };
                unknown.remove(&keys[i]);
                values[i] = Some(value);
            }
            if count == unknown.len() {
                return Err(error(
                    x.span,
                    "construction_cycle",
                    "cyclic or unresolved dependencies between record inputs",
                ));
            }
        }
        let values = inputs
            .into_iter()
            .zip(values)
            .map(|((n, ..), v)| (n, v.unwrap()))
            .collect();
        let term = match constructor(&ty, values) {
            Record(_, values) => self.indexed_record(env, &ty, values, x.span)?,
            form => form.into(),
        };
        Ok(Value::new(term, ty).with(flow))
    }
}

pub(super) fn constructor(ty: &T, fields: Vec<(String, T)>) -> core::Form {
    match ty.head() {
        Some("builtin.Bool.True") => Bool(true),
        Some("builtin.Bool.False") => Bool(false),
        Some("builtin.Unit") => Unit,
        _ => Record(ty.clone(), fields),
    }
}

pub(super) fn split_args(e: &Expr) -> (&Expr, &[Expr]) {
    if let Term::Specialize(f, args) = &e.node {
        (f, args)
    } else {
        (e, &[])
    }
}
