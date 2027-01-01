//! Explicit `rec { ... }` blocks, conservative initialization safety, and cyclic SCC checking.
use super::*;

#[derive(Clone, Debug)]
pub(super) struct RecBinding {
    pub file: usize,
    pub scope: String,
    pub span: Span,
    pub name: String,
    pub ty: T,
}

#[derive(Clone)]
enum AbsVal {
    Unknown,
    Opaque(String),
    Defined(String),
    Cell(usize),
    Record {
        owner: Option<String>,
        fields: Vec<(String, AbsVal)>,
    },
    Closure {
        id: usize,
        params: Vec<String>,
        body: T,
        env: BTreeMap<String, AbsVal>,
    },
    Choice(Vec<AbsVal>),
}

struct InitState<'a> {
    checker: &'a Checker,
    steps: usize,
    next_cell: usize,
    next_group: usize,
    cells: Vec<AbsCell>,
    groups_sealed: Vec<bool>,
    visited_recs: BTreeSet<*const core::Form>,
    outside_globals: BTreeMap<String, AbsVal>,
    active_globals: BTreeSet<String>,
    active_calls: BTreeSet<usize>,
    closure_ids: BTreeMap<*const core::Form, usize>,
    next_closure: usize,
    current_site: Option<(usize, Span)>,
}

impl<'a> InitState<'a> {
    fn new(checker: &'a Checker) -> Self {
        Self {
            checker,
            steps: 0,
            next_cell: 0,
            next_group: 0,
            cells: Vec::new(),
            groups_sealed: Vec::new(),
            visited_recs: BTreeSet::new(),
            outside_globals: BTreeMap::new(),
            active_globals: BTreeSet::new(),
            active_calls: BTreeSet::new(),
            closure_ids: BTreeMap::new(),
            next_closure: 0,
            current_site: None,
        }
    }
}

struct AbsCell {
    name: String,
    group: usize,
    value: Option<AbsVal>,
    scalar: bool,
    file: usize,
    span: Span,
}

const INIT_STEP_LIMIT: usize = 200_000;

impl Checker {
    pub(super) fn rec_block(&mut self, env: &Env, body: &Expr, want: Option<&T>) -> Result<Value> {
        let Term::Block(items, last) = &body.node else {
            return Err(error(body.span, "rec_body", "rec expects a block"));
        };
        let Some(tail) = last else {
            return Err(error(
                body.span,
                "rec_result",
                "rec block must end with a result expression",
            ));
        };
        if let Some(await_span) = find_bare_await(tail) {
            return Err(error(
                await_span,
                "await_outside_task",
                "await needs an enclosing task body",
            ));
        }

        struct PendingBinding<'a> {
            name: String,
            key: String,
            span: Span,
            pattern_span: Span,
            init: &'a Expr,
            annotated: bool,
        }

        let mut parsed = Vec::with_capacity(items.len());
        let mut seen = BTreeSet::new();
        let mut hints: Vec<Option<T>> = Vec::with_capacity(items.len());

        for item in items {
            let Statement::Let {
                levels,
                pattern,
                annotation,
                initializer,
            } = item
            else {
                let span = match item {
                    Statement::Decl(d) => d.name.span,
                    Statement::Do(e) => e.span,
                    Statement::Let { .. } => unreachable!(),
                };
                return Err(error(
                    span,
                    "rec_statement",
                    "rec blocks may only contain let bindings",
                ));
            };
            let span = initializer
                .as_ref()
                .or(annotation.as_ref())
                .map_or(pattern.span, |e| e.span);
            if !levels.is_empty() {
                return Err(error(
                    span,
                    "rec_levels",
                    "rec bindings cannot declare local universe levels",
                ));
            }
            let Some(init) = initializer.as_ref() else {
                return Err(error(
                    span,
                    "missing_definition",
                    "rec bindings require an initializer",
                ));
            };
            if let Some(await_span) = find_bare_await(init) {
                return Err(error(
                    await_span,
                    "await_outside_task",
                    "await needs an enclosing task body",
                ));
            }
            let Pattern::Bind(name) = &pattern.node else {
                return Err(error(
                    pattern.span,
                    "rec_pattern",
                    "rec bindings must bind a single variable name",
                ));
            };
            self.world.check_local(env.check_scope(), name, span)?;
            if !seen.insert(name.clone()) {
                return Err(error(
                    pattern.span,
                    "duplicate_name",
                    format!("repeated declaration of '{name}' in rec block"),
                ));
            }
            let ann_ty = annotation
                .as_ref()
                .map(|t| self.type_term(env, t))
                .transpose()?;
            let key = self.key(name);
            parsed.push(PendingBinding {
                name: name.clone(),
                key,
                span,
                pattern_span: pattern.span,
                init,
                annotated: ann_ty.is_some(),
            });
            hints.push(ann_ty);
        }

        let name_to_idx: BTreeMap<String, usize> = parsed
            .iter()
            .enumerate()
            .map(|(i, b)| (b.name.clone(), i))
            .collect();

        for _ in 0..=parsed.len() {
            let mut changed = false;
            let mut hint_env = env.clone();
            let locals = Rc::make_mut(&mut hint_env.locals);
            for b in &parsed {
                locals.remove(&b.name);
            }
            for (b, hint) in parsed.iter().zip(&hints) {
                if let Some(ty) = hint {
                    hint_env.insert(&b.name, &Slot::new(b.key.clone(), ty.clone()));
                }
            }
            for i in 0..parsed.len() {
                if hints[i].is_some() {
                    continue;
                }
                if let Some(ty) =
                    self.rec_hint_expr(&hint_env, parsed[i].init, &name_to_idx, &hints)
                {
                    hints[i] = Some(ty);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let mut resolved_types = Vec::with_capacity(parsed.len());
        for (b, hint) in parsed.iter().zip(hints) {
            let Some(ty) = hint else {
                return Err(error(
                    b.init.span,
                    "rec_annotation",
                    format!(
                        "cannot infer a finite type for recursive binding '{}'; add a type annotation",
                        b.name
                    ),
                ));
            };
            resolved_types.push(ty);
        }

        let mut ctx = env.clone();
        for (b, ty) in parsed.iter().zip(&resolved_types) {
            let slot = Slot::new(b.key.clone(), ty.clone());
            self.track_evidence(&ctx, &slot, b.pattern_span);
            ctx.insert(&b.name, &slot);
            self.let_bindings.insert(b.key.clone());
        }

        let mut flow = Purity::default();
        let mut checked_bindings = Vec::with_capacity(parsed.len());
        for (b, ty) in parsed.iter().zip(&resolved_types) {
            let expected = if b.annotated || !matches!(b.init.node, Term::Lambda { .. }) {
                Some(ty)
            } else {
                None
            };
            let v = self.infer_subject(&ctx, b.init, expected)?;
            if !b.annotated
                && matches!(b.init.node, Term::Lambda { .. })
                && !self.compatible(&ctx, &v.ty, ty)
            {
                return Err(self.problem(b.init, ty, &v.ty));
            }
            if v.flow.is_pure() {
                let slot = Slot::new(b.key.clone(), v.ty.clone());
                self.kan_arguments(
                    &ctx,
                    std::slice::from_ref(&slot),
                    std::slice::from_ref(&v.term),
                    b.init.span,
                );
            }
            self.rec_bindings.insert(
                b.key.clone(),
                RecBinding {
                    file: env.file,
                    scope: env.scope.clone(),
                    span: b.span,
                    name: b.name.clone(),
                    ty: self.reduce(&ctx, &v.ty),
                },
            );
            checked_bindings.push((b.key.clone(), v.term.argument(!v.flow.is_pure(), false)));
            flow.merge(v.flow);
        }

        let mut tail_val = self.infer(&ctx, tail, want)?;
        tail_val.flow.merge(flow);
        for b in &parsed {
            if tail_val.ty.free(&b.key) || tail_val.flow.iter().any(|x| x.free(&b.key)) {
                return Err(error(
                    b.span,
                    "escaping_index",
                    format!(
                        "recursive binding '{}' escapes into the rec result type",
                        b.name
                    ),
                ));
            }
        }
        Ok(Value::new(Rec(checked_bindings, tail_val.term), tail_val.ty).with(tail_val.flow))
    }

    fn rec_hint_expr(
        &mut self,
        env: &Env,
        x: &Expr,
        rec_names: &BTreeMap<String, usize>,
        hints: &[Option<T>],
    ) -> Option<T> {
        match &x.node {
            Term::Number(n) => Some(
                match numeric::parse_number_literal(n, false, x.span).ok()? {
                    numeric::ParsedLiteral::Int(_) => T::builtin("Int"),
                    numeric::ParsedLiteral::Rat(_) => T::builtin("Rat"),
                    numeric::ParsedLiteral::MachineInt(m) => T::named(m.ty_name()),
                    numeric::ParsedLiteral::Float(f) => T::named(f.ty_name()),
                },
            ),
            Term::Str(_) => Some(T::builtin("Str")),
            Term::Name(n, _) => {
                if let Some(&idx) = rec_names.get(n) {
                    return hints[idx].clone();
                }
                if let Some(v) = env.locals.get(n) {
                    return Some(v.ty.clone());
                }
                if let Some(q) = self.world.resolve(&env.scope, n) {
                    return self.definition(&q).ok();
                }
                None
            }
            Term::Record(head, _) => {
                if expr_mentions_unresolved(head, rec_names, hints) {
                    return None;
                }
                if let Some(q) = self.path(env, head)
                    && self
                        .world
                        .defs
                        .get(&q)
                        .is_some_and(|d| d.item.kind == Kind::Case)
                {
                    self.case_view(&mut env.clone(), head, &q, None, None).ok()
                } else {
                    self.type_term(env, head).ok()
                }
            }
            Term::Apply(callee, _) => {
                if expr_mentions_unresolved(callee, rec_names, hints) {
                    return None;
                }
                let ty = self.rec_hint_expr(env, callee, rec_names, hints)?;
                let mut cur = self.whnf(&ty);
                while let Forall(_, inner) = &*cur {
                    cur = self.whnf(inner);
                }
                if let Pi(ps, _, ret) = &*cur
                    && ps.iter().all(|p| p.key == "_" || !ret.free(&p.key))
                {
                    Some(ret.clone())
                } else {
                    None
                }
            }
            Term::Specialize(callee, _) => {
                if expr_mentions_unresolved(callee, rec_names, hints) {
                    return None;
                }
                let ty = self.rec_hint_expr(env, callee, rec_names, hints)?;
                let mut cur = self.whnf(&ty);
                if let Forall(ps, inner) = &*cur
                    && ps.iter().all(|p| p.key == "_" || !inner.free(&p.key))
                {
                    cur = inner.clone();
                }
                Some(cur)
            }
            Term::Member(root, field, _) => {
                if let Some(q) = self.path(env, x) {
                    return self.definition(&q).ok();
                }
                let recv = self.rec_hint_expr(env, root, rec_names, hints)?;
                let recv = self.reduce(env, &recv);
                if let Sigma(slots) = &*recv
                    && let Ok(i) = field.parse::<usize>()
                    && i < slots.len()
                    && !slots[i].ty.open()
                {
                    return Some(slots[i].ty.clone());
                }
                let (key, owner) = self.lookup_member(&recv, field)?;
                self.member_type(env, &key, &owner, &T::local("#hint")).ok()
            }
            Term::Tuple(xs) if xs.is_empty() => Some(T::builtin("Unit")),
            Term::Tuple(xs) => {
                let mut slots = Vec::with_capacity(xs.len());
                for item in xs {
                    slots.push(Slot::unnamed(
                        self.rec_hint_expr(env, item, rec_names, hints)?,
                    ));
                }
                Some(Sigma(slots).into())
            }
            Term::List(xs) => {
                for item in xs {
                    if let Some(elem) = self.rec_hint_expr(env, item, rec_names, hints) {
                        return Some(Nominal("builtin.List".into(), vec![elem]).into());
                    }
                }
                None
            }
            Term::Block(_, Some(tail)) | Term::Rec(tail) => {
                self.rec_hint_expr(env, tail, rec_names, hints)
            }
            Term::If(_, _, yes, no) => self
                .rec_hint_expr(env, yes, rec_names, hints)
                .or_else(|| self.rec_hint_expr(env, no, rec_names, hints)),
            Term::Match(_, arms) => arms
                .iter()
                .find_map(|arm| self.rec_hint_expr(env, &arm.body, rec_names, hints)),
            Term::Lambda { params, body, .. } => {
                if params.iter().any(|p| {
                    p.ty.as_ref()
                        .is_some_and(|t| expr_mentions_unresolved(t, rec_names, hints))
                }) {
                    return None;
                }
                let mut inner_env = env.clone();
                let mut slots = Vec::with_capacity(params.len());
                for p in params {
                    let ty = self.type_term(&inner_env, p.ty.as_ref()?).ok()?;
                    let key = self.key(&p.name.node);
                    let mut slot = Slot::new(key, ty);
                    slot.erased = p.erased;
                    inner_env.insert(&p.name.node, &slot);
                    slots.push(slot);
                }
                let ret = self.rec_hint_expr(&inner_env, body, rec_names, hints)?;
                Some(Pi(slots, Purity::default(), ret).into())
            }
            _ => None,
        }
    }

    pub(super) fn check_rec_init(&mut self) -> Result<()> {
        let recs = self.collect_all_recs();
        if recs.is_empty() {
            return Ok(());
        }

        // Step 1: Run conservative abstract initialization checks BEFORE non_cyclic_rec.
        let mut init = InitState::new(self);
        let def_names: Vec<String> = self.report.image.definitions.keys().cloned().collect();
        for name in &def_names {
            if let Some(d) = self.world.defs.get(name)
                && d.trusted
            {
                continue;
            }
            init.current_site = self.world.defs.get(name).map(|d| (d.file, d.span()));
            let body = self.report.image.definitions[name].body.clone();
            init.eval(&body, &BTreeMap::new())?;
        }
        for rec in &recs {
            if !init.visited_recs.contains(&Rc::as_ptr(&rec.0)) {
                init.current_site = self.rec_site(rec);
                init.eval(rec, &BTreeMap::new())?;
            }
        }

        // Step 2: Check Tarjan dependency SCCs on each rec block against `cyclic type`.
        for rec in &recs {
            self.check_rec_sccs(rec)?;
        }
        Ok(())
    }

    fn collect_all_recs(&self) -> Vec<T> {
        let mut found = Vec::new();
        let mut seen = BTreeSet::new();
        for (q, def) in &self.report.image.definitions {
            if self.world.defs.get(q).is_some_and(|d| d.trusted) {
                continue;
            }
            collect_recs_in(&def.body, &mut seen, &mut found);
        }
        found
    }

    fn rec_site(&self, rec: &T) -> Option<(usize, Span)> {
        let Rec(bindings, _) = &**rec else {
            return None;
        };
        bindings
            .first()
            .and_then(|(k, _)| self.rec_bindings.get(k))
            .map(|m| (m.file, m.span))
    }

    fn check_rec_sccs(&self, rec: &T) -> Result<()> {
        let Rec(bindings, _) = &**rec else {
            return Ok(());
        };
        if bindings.is_empty() {
            return Ok(());
        }
        let n = bindings.len();
        let mut adj = vec![Vec::new(); n];
        for (i, (_, init)) in bindings.iter().enumerate() {
            for (j, (key_j, _)) in bindings.iter().enumerate() {
                if init.free(key_j) {
                    adj[i].push(j);
                }
            }
        }
        for comp in tarjan_sccs(&adj) {
            let cyclic = comp.len() > 1 || adj[comp[0]].contains(&comp[0]);
            if !cyclic {
                continue;
            }
            let mut has_cyclic_node = false;
            let mut first_meta: Option<&RecBinding> = None;
            for &idx in &comp {
                let meta = &self.rec_bindings[&bindings[idx].0];
                if first_meta.is_none_or(|m| meta.span.start < m.span.start) {
                    first_meta = Some(meta);
                }
                let ty = self.whnf_in(&meta.scope, &meta.ty, &Subst::new());
                if matches!(&*ty, Pi(..) | Forall(..)) {
                    continue;
                }
                if ty.head().is_some_and(|q| self.is_cyclic_type(q)) {
                    has_cyclic_node = true;
                } else {
                    return Err(error(
                        meta.span,
                        "non_cyclic_rec",
                        format!(
                            "'{}' has non-cyclic type {ty} and cannot form a cycle in rec",
                            meta.name
                        ),
                    )
                    .at(meta.file));
                }
            }
            if !has_cyclic_node && let Some(meta) = first_meta {
                return Err(error(
                    meta.span,
                    "non_cyclic_rec",
                    "a rec cycle must contain at least one cyclic type",
                )
                .at(meta.file));
            }
        }
        Ok(())
    }
}

fn find_bare_await(x: &Expr) -> Option<Span> {
    match &x.node {
        Term::Await(_) => Some(x.span),
        Term::Task(_) => None,
        Term::Member(r, _, _) | Term::Project(r, _) | Term::Rec(r) => find_bare_await(r),
        Term::Apply(f, xs) | Term::Specialize(f, xs) => {
            find_bare_await(f).or_else(|| xs.iter().find_map(find_bare_await))
        }
        Term::Record(h, fs) => {
            find_bare_await(h).or_else(|| fs.iter().find_map(|(_, v)| find_bare_await(v)))
        }
        Term::List(xs) | Term::Tuple(xs) | Term::Operator(_, xs) | Term::PurityJoin(xs) => {
            xs.iter().find_map(find_bare_await)
        }
        Term::Lambda { body, .. } => find_bare_await(body),
        Term::Refine(e, t) => find_bare_await(e).or_else(|| find_bare_await(&t.subject)),
        Term::Evidence(t) => find_bare_await(&t.subject),
        Term::If(_, cond, a, b) => find_bare_await(&cond.subject)
            .or_else(|| find_bare_await(a))
            .or_else(|| find_bare_await(b)),
        Term::Match(subj, arms) => find_bare_await(subj).or_else(|| {
            arms.iter().find_map(|arm| {
                arm.guard
                    .as_ref()
                    .and_then(|g| find_bare_await(&g.subject))
                    .or_else(|| find_bare_await(&arm.body))
            })
        }),
        Term::Block(stmts, tail) => stmts
            .iter()
            .find_map(|s| match s {
                Statement::Let {
                    initializer: Some(e),
                    ..
                }
                | Statement::Do(e) => find_bare_await(e),
                _ => None,
            })
            .or_else(|| tail.as_ref().and_then(find_bare_await)),
        _ => None,
    }
}

fn expr_mentions_unresolved(
    x: &Expr,
    rec_names: &BTreeMap<String, usize>,
    hints: &[Option<T>],
) -> bool {
    let unresolved = |n: &str| rec_names.get(n).is_some_and(|&i| hints[i].is_none());
    match &x.node {
        Term::Name(n, _) => unresolved(n),
        Term::Member(r, _, _)
        | Term::Project(r, _)
        | Term::Task(r)
        | Term::Rec(r)
        | Term::Await(r) => expr_mentions_unresolved(r, rec_names, hints),
        Term::Apply(f, xs) | Term::Specialize(f, xs) => {
            expr_mentions_unresolved(f, rec_names, hints)
                || xs
                    .iter()
                    .any(|a| expr_mentions_unresolved(a, rec_names, hints))
        }
        Term::Record(h, fs) => {
            expr_mentions_unresolved(h, rec_names, hints)
                || fs
                    .iter()
                    .any(|(_, v)| expr_mentions_unresolved(v, rec_names, hints))
        }
        Term::List(xs) | Term::Tuple(xs) | Term::Operator(_, xs) | Term::PurityJoin(xs) => xs
            .iter()
            .any(|a| expr_mentions_unresolved(a, rec_names, hints)),
        _ => false,
    }
}

fn collect_recs_in(t: &T, seen: &mut BTreeSet<*const core::Form>, out: &mut Vec<T>) {
    descend(|| {
        let ptr = Rc::as_ptr(&t.0);
        if !seen.insert(ptr) {
            return;
        }
        t.for_each_child(|c| collect_recs_in(c, seen, out));
        if matches!(&**t, Rec(..)) {
            out.push(t.clone());
        }
    });
}

fn tarjan_sccs(adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    struct State<'a> {
        adj: &'a [Vec<usize>],
        index: usize,
        indices: Vec<Option<usize>>,
        lowlink: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        out: Vec<Vec<usize>>,
    }
    fn visit(v: usize, s: &mut State<'_>) {
        s.indices[v] = Some(s.index);
        s.lowlink[v] = s.index;
        s.index += 1;
        s.stack.push(v);
        s.on_stack[v] = true;
        for &w in &s.adj[v] {
            if s.indices[w].is_none() {
                visit(w, s);
                s.lowlink[v] = s.lowlink[v].min(s.lowlink[w]);
            } else if s.on_stack[w] {
                s.lowlink[v] = s.lowlink[v].min(s.indices[w].unwrap());
            }
        }
        if s.lowlink[v] == s.indices[v].unwrap() {
            let mut comp = Vec::new();
            while let Some(w) = s.stack.pop() {
                s.on_stack[w] = false;
                comp.push(w);
                if w == v {
                    break;
                }
            }
            s.out.push(comp);
        }
    }
    let n = adj.len();
    let mut state = State {
        adj,
        index: 0,
        indices: vec![None; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        out: Vec::new(),
    };
    for v in 0..n {
        if state.indices[v].is_none() {
            visit(v, &mut state);
        }
    }
    state.out
}

impl<'a> InitState<'a> {
    fn tick(&mut self) -> Result<()> {
        if self.steps >= INIT_STEP_LIMIT {
            return Err(self.err(
                "rec_check_budget",
                "initialization check exceeded step budget",
            ));
        }
        self.steps += 1;
        Ok(())
    }

    fn err(&self, code: &'static str, msg: impl Into<String>) -> Problem {
        let (file, span) = self.current_site.unwrap_or((0, Span::new(0, 0)));
        error(span, code, msg).at(file)
    }

    fn err_cell(&self, cell: usize, code: &'static str, msg: impl Into<String>) -> Problem {
        let c = &self.cells[cell];
        error(c.span, code, msg).at(c.file)
    }

    fn closure_id(&mut self, term: &T) -> usize {
        let ptr = Rc::as_ptr(&term.0);
        *self.closure_ids.entry(ptr).or_insert_with(|| {
            let id = self.next_closure;
            self.next_closure += 1;
            id
        })
    }

    fn lookup_global(&mut self, q: &str) -> Result<AbsVal> {
        if let Some(val) = self.outside_globals.get(q) {
            return Ok(val.clone());
        }
        if self.checker.world.defs.get(q).is_some_and(|d| d.trusted) {
            return Ok(AbsVal::Opaque(q.to_owned()));
        }
        let Some(def) = self.checker.report.image.definitions.get(q) else {
            return Ok(AbsVal::Opaque(q.to_owned()));
        };
        if matches!(&*def.body, Lambda(..)) {
            let val = AbsVal::Defined(q.to_owned());
            self.outside_globals.insert(q.to_owned(), val.clone());
            return Ok(val);
        }
        if !self.active_globals.insert(q.to_owned()) {
            return Ok(AbsVal::Unknown);
        }
        let prev_site = self.current_site;
        if let Some(d) = self.checker.world.defs.get(q) {
            self.current_site = Some((d.file, d.span()));
        }
        let body = def.body.clone();
        let val = self.eval(&body, &BTreeMap::new())?;
        self.current_site = prev_site;
        self.active_globals.remove(q);
        self.outside_globals.insert(q.to_owned(), val.clone());
        Ok(val)
    }

    fn resolve(&mut self, val: &AbsVal, trail: &mut Vec<usize>) -> Result<AbsVal> {
        self.tick()?;
        match val {
            AbsVal::Cell(id) => {
                if trail.contains(id) {
                    return Err(self.err_cell(
                        *id,
                        "rec_alias_cycle",
                        format!(
                            "alias cycle on '{}' has no constructed value",
                            self.cells[*id].name
                        ),
                    ));
                }
                let Some(inner) = self.cells[*id].value.clone() else {
                    return Err(self.err_cell(
                        *id,
                        "rec_early_read",
                        format!(
                            "'{}' is read before it has finished constructing",
                            self.cells[*id].name
                        ),
                    ));
                };
                trail.push(*id);
                let out = self.resolve(&inner, trail)?;
                trail.pop();
                Ok(out)
            }
            AbsVal::Choice(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.resolve(item, trail)?);
                }
                Ok(AbsVal::Choice(out))
            }
            _ => Ok(val.clone()),
        }
    }

    fn pending_name(&mut self, root: &AbsVal, captures: bool) -> Result<Option<String>> {
        let mut stack = vec![root.clone()];
        let mut seen_cells = BTreeSet::new();
        while let Some(cur) = stack.pop() {
            self.tick()?;
            match cur {
                AbsVal::Cell(id) => {
                    if !seen_cells.insert(id) {
                        continue;
                    }
                    let cell = &self.cells[id];
                    if cell.value.is_none() || (!self.groups_sealed[cell.group] && !cell.scalar) {
                        return Ok(Some(cell.name.clone()));
                    }
                    if let Some(v) = &cell.value {
                        stack.push(v.clone());
                    }
                }
                AbsVal::Record { fields, .. } => {
                    for (_, f) in fields {
                        stack.push(f);
                    }
                }
                AbsVal::Closure { env, .. } if captures => {
                    for v in env.values() {
                        stack.push(v.clone());
                    }
                }
                AbsVal::Choice(vs) => stack.extend(vs),
                _ => {}
            }
        }
        Ok(None)
    }

    fn observe(&mut self, val: &AbsVal) -> Result<AbsVal> {
        if let Some(name) = self.pending_name(val, false)? {
            return Err(self.err(
                "rec_early_read",
                format!("cannot observe '{name}' before the enclosing rec block finishes"),
            ));
        }
        self.resolve(val, &mut Vec::new())
    }

    fn check_publish(&mut self, cells: &[usize], group: usize) -> Result<()> {
        let mut stack: Vec<AbsVal> = cells.iter().map(|&id| AbsVal::Cell(id)).collect();
        let mut seen_cells = BTreeSet::new();
        while let Some(cur) = stack.pop() {
            self.tick()?;
            match cur {
                AbsVal::Cell(id) => {
                    let cell = &self.cells[id];
                    if cell.group != group && !self.groups_sealed[cell.group] {
                        return Err(self.err_cell(
                            id,
                            "rec_escape",
                            format!(
                                "inner rec cannot publish unfinished outer binding '{}'",
                                cell.name
                            ),
                        ));
                    }
                    if !seen_cells.insert(id) {
                        continue;
                    }
                    let resolved = self.resolve(&AbsVal::Cell(id), &mut Vec::new())?;
                    if let Some(inner) = self.cells[id].value.clone() {
                        stack.push(inner);
                    }
                    if !matches!(resolved, AbsVal::Choice(_)) {
                        stack.push(resolved);
                    }
                }
                AbsVal::Record { fields, .. } => {
                    for (_, v) in fields {
                        stack.push(v);
                    }
                }
                AbsVal::Closure { env, .. } => {
                    stack.extend(env.into_values());
                }
                AbsVal::Choice(vs) => stack.extend(vs),
                _ => {}
            }
        }
        Ok(())
    }

    fn eval(&mut self, term: &T, env: &BTreeMap<String, AbsVal>) -> Result<AbsVal> {
        descend(|| {
            self.tick()?;
            match &**term {
                Local(k) => Ok(env.get(k).cloned().unwrap_or(AbsVal::Unknown)),
                Global(q, _) => self.lookup_global(q),
                Argument {
                    erased: true,
                    execute: false,
                    ..
                }
                | Witness(_) => Ok(AbsVal::Unknown),
                Argument { value, .. }
                | Block(value)
                | AtLevels(value, _)
                | Specialized(_, _, value) => self.eval(value, env),
                Lambda(ps, body) => Ok(AbsVal::Closure {
                    id: self.closure_id(term),
                    params: ps.iter().map(|p| p.key.clone()).collect(),
                    body: body.clone(),
                    env: env.clone(),
                }),
                Record(tag, fields) => {
                    let mut out = Vec::with_capacity(fields.len());
                    for (k, v) in fields {
                        out.push((k.clone(), self.eval(v, env)?));
                    }
                    Ok(AbsVal::Record {
                        owner: tag.head().map(str::to_owned),
                        fields: out,
                    })
                }
                Let(k, x, y) => {
                    let val = self.eval(x, env)?;
                    let mut next = env.clone();
                    if k != "_" {
                        next.insert(k.clone(), val);
                    }
                    self.eval(y, &next)
                }
                Rec(bindings, body) => {
                    let ptr = Rc::as_ptr(&term.0);
                    self.visited_recs.insert(ptr);
                    let prev_site = self.current_site;
                    if let Some(site) = self.checker.rec_site(term) {
                        self.current_site = Some(site);
                    }
                    let group = self.next_group;
                    self.next_group += 1;
                    self.groups_sealed.push(false);
                    let mut local = env.clone();
                    let mut group_cells = Vec::with_capacity(bindings.len());
                    for (k, _) in bindings {
                        let meta = &self.checker.rec_bindings[k];
                        let ty = self.checker.whnf_in(&meta.scope, &meta.ty, &Subst::new());
                        let scalar = matches!(
                            ty.head(),
                            Some(
                                "builtin.Int"
                                    | "builtin.Bool"
                                    | "builtin.Str"
                                    | "builtin.Unit"
                                    | "builtin.Nat"
                                    | "builtin.Rat"
                                    | "builtin.Scalar"
                                    | "numeric.U8"
                                    | "numeric.U16"
                                    | "numeric.U32"
                                    | "numeric.U64"
                                    | "numeric.I8"
                                    | "numeric.I16"
                                    | "numeric.I32"
                                    | "numeric.I64"
                                    | "numeric.F32"
                                    | "numeric.F64"
                            )
                        );
                        let id = self.next_cell;
                        self.next_cell += 1;
                        self.cells.push(AbsCell {
                            name: meta.name.clone(),
                            group,
                            value: None,
                            scalar,
                            file: meta.file,
                            span: meta.span,
                        });
                        local.insert(k.clone(), AbsVal::Cell(id));
                        group_cells.push((id, k));
                    }
                    for (&(id, _), (_, init)) in group_cells.iter().zip(bindings) {
                        self.current_site = Some((self.cells[id].file, self.cells[id].span));
                        let val = self.eval(init, &local)?;
                        self.cells[id].value = Some(val);
                    }
                    self.current_site = prev_site;
                    let ids: Vec<usize> = group_cells.iter().map(|&(id, _)| id).collect();
                    self.check_publish(&ids, group)?;
                    self.groups_sealed[group] = true;
                    let out = self.eval(body, &local)?;
                    self.current_site = prev_site;
                    Ok(out)
                }
                Select(obj, proj) => {
                    let recv = self.eval(obj, env)?;
                    let observed = self.observe(&recv)?;
                    self.select_val(&observed, &proj.name)
                }
                Match(scrut, arms) => {
                    let raw = self.eval(scrut, env)?;
                    let subj = self.observe(&raw)?;
                    let mut choices = Vec::with_capacity(arms.len());
                    for (head, body) in arms {
                        let mut arm_env = env.clone();
                        self.bind_pattern(&head.pattern, &subj, &mut arm_env)?;
                        for (gpat, gexpr) in &head.guards {
                            let gv = self.eval(gexpr, &arm_env)?;
                            if !matches!(gpat, Pat::Any | Pat::Bind(_)) {
                                self.observe(&gv)?;
                            }
                            self.bind_pattern(gpat, &gv, &mut arm_env)?;
                        }
                        choices.push(self.eval(body, &arm_env)?);
                    }
                    Ok(if choices.is_empty() {
                        AbsVal::Unknown
                    } else {
                        AbsVal::Choice(choices)
                    })
                }
                Call(f, args) | Instantiate(f, args) => {
                    let target = self.eval(f, env)?;
                    let mut arg_vals = Vec::with_capacity(args.len());
                    for a in args {
                        arg_vals.push(self.eval(a, env)?);
                    }
                    let observed = self.observe(&target)?;
                    self.call_val(&observed, &arg_vals, matches!(&**term, Instantiate(..)))
                }
                Rebuild {
                    recur: _,
                    input,
                    body,
                    value,
                } => {
                    let val = self.eval(value, env)?;
                    let observed = self.observe(&val)?;
                    if self.pending_name(&observed, true)?.is_none() {
                        return Ok(AbsVal::Unknown);
                    }
                    let mut next = env.clone();
                    next.insert(input.clone(), AbsVal::Unknown);
                    self.eval(body, &next)
                }
                At(p, coords, _) => {
                    let val = self.eval(p, env)?;
                    let observed = self.observe(&val)?;
                    let args = vec![AbsVal::Unknown; coords.len()];
                    self.call_val(&observed, &args, false)
                }
                _ => Ok(AbsVal::Unknown),
            }
        })
    }

    fn select_val(&mut self, val: &AbsVal, name: &str) -> Result<AbsVal> {
        match val {
            AbsVal::Choice(vs) => {
                let mut out = Vec::with_capacity(vs.len());
                for v in vs {
                    out.push(self.select_val(v, name)?);
                }
                Ok(AbsVal::Choice(out))
            }
            AbsVal::Record { owner, fields } => {
                if let Some((_, v)) = fields.iter().find(|(k, _)| k == name) {
                    return Ok(v.clone());
                }
                if let Some(tag) = owner.as_deref()
                    && let Some(method) = self.checker.report.image.method(tag, name)
                    && let Some(def) = self.checker.report.image.definitions.get(method)
                {
                    let recv = val.clone();
                    let body = def.body.clone();
                    let cid = self.closure_id(&body);
                    let Lambda(ps, inner) = &*body else {
                        return Ok(AbsVal::Unknown);
                    };
                    if let [p] = ps.as_slice() {
                        let mut env = BTreeMap::new();
                        if p.key != "_" {
                            env.insert(p.key.clone(), recv);
                        }
                        return self.eval(inner, &env);
                    }
                    let _ = cid;
                }
                Ok(AbsVal::Unknown)
            }
            _ => Ok(AbsVal::Unknown),
        }
    }

    fn bind_pattern(
        &mut self,
        pat: &Pat,
        val: &AbsVal,
        env: &mut BTreeMap<String, AbsVal>,
    ) -> Result<()> {
        match pat {
            Pat::Any | Pat::Never => Ok(()),
            Pat::Bind(k) => {
                if k != "_" {
                    env.insert(k.clone(), val.clone());
                }
                Ok(())
            }
            Pat::Integer(_) | Pat::MachineInt(_) | Pat::Bool(_) => {
                self.observe(val)?;
                Ok(())
            }
            Pat::Record(_, fields) => {
                let observed = self.observe(val)?;
                for (name, sub_pat) in fields {
                    let sub_val = self.pattern_field(&observed, name)?;
                    self.bind_pattern(sub_pat, &sub_val, env)?;
                }
                Ok(())
            }
        }
    }

    fn pattern_field(&mut self, val: &AbsVal, name: &str) -> Result<AbsVal> {
        let resolved = self.resolve(val, &mut Vec::new())?;
        match resolved {
            AbsVal::Choice(vs) => {
                let mut out = Vec::with_capacity(vs.len());
                for v in vs {
                    out.push(self.pattern_field(&v, name)?);
                }
                Ok(AbsVal::Choice(out))
            }
            AbsVal::Record { fields, .. } => Ok(fields
                .iter()
                .find(|(k, _)| k == name)
                .map_or(AbsVal::Unknown, |(_, v)| v.clone())),
            _ => Ok(AbsVal::Unknown),
        }
    }

    fn call_val(&mut self, target: &AbsVal, args: &[AbsVal], implicit: bool) -> Result<AbsVal> {
        match target {
            AbsVal::Choice(vs) => {
                let mut out = Vec::with_capacity(vs.len());
                for v in vs {
                    out.push(self.call_val(v, args, implicit)?);
                }
                Ok(AbsVal::Choice(out))
            }
            AbsVal::Defined(q) => {
                let Some(def) = self.checker.report.image.definitions.get(q) else {
                    return Ok(AbsVal::Unknown);
                };
                let body = def.body.clone();
                let closure = self.eval(&body, &BTreeMap::new())?;
                self.call_val(&closure, args, implicit)
            }
            AbsVal::Closure {
                id,
                params,
                body,
                env,
            } => {
                if !implicit {
                    let mut unfinished = self.pending_name(target, true)?;
                    if unfinished.is_none() {
                        for a in args {
                            if let Some(name) = self.pending_name(a, true)? {
                                unfinished = Some(name);
                                break;
                            }
                        }
                    }
                    if unfinished.is_none() {
                        return Ok(AbsVal::Unknown);
                    }
                }
                if !self.active_calls.insert(*id) {
                    return Err(self.err(
                        "rec_recursive_call",
                        "initialization check does not allow calling a recursive function with unfinished rec bindings",
                    ));
                }
                let mut local = env.clone();
                for (idx, p) in params.iter().enumerate() {
                    if p != "_" {
                        let arg = args.get(idx).cloned().unwrap_or(AbsVal::Unknown);
                        local.insert(p.clone(), arg);
                    }
                }
                let res = self.eval(body, &local);
                self.active_calls.remove(id);
                res
            }
            AbsVal::Opaque(q) if q.starts_with("builtin.") || q.starts_with("numeric.") => {
                for a in args {
                    self.observe(a)?;
                }
                let mut unfinished = self.pending_name(target, true)?;
                if unfinished.is_none() {
                    for a in args {
                        if let Some(name) = self.pending_name(a, true)? {
                            unfinished = Some(name);
                            break;
                        }
                    }
                }
                if let Some(name) = unfinished {
                    return Err(self.err(
                        "rec_unknown_call",
                        format!("cannot verify unknown call on unfinished binding '{name}'"),
                    ));
                }
                Ok(AbsVal::Unknown)
            }
            _ => {
                let mut unfinished = self.pending_name(target, true)?;
                if unfinished.is_none() {
                    for a in args {
                        if let Some(name) = self.pending_name(a, true)? {
                            unfinished = Some(name);
                            break;
                        }
                    }
                }
                if let Some(name) = unfinished {
                    return Err(self.err(
                        "rec_unknown_call",
                        format!("cannot verify unknown call on unfinished binding '{name}'"),
                    ));
                }
                Ok(AbsVal::Unknown)
            }
        }
    }
}
