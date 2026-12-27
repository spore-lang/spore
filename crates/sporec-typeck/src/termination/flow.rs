//! Finite, flow-insensitive function-value analysis. Building a closure
//! introduces a value. A call edge arises only at a matching application.
//! Inputs, returned closures and record projections are inclusion constraints,
//! so a callback can flow through several functions before its first use.
use super::*;
use crate::library::CallablePrimitive;
mod safety;

type Point = usize;
type Site = *const core::Form;
type Fields = BTreeMap<String, Point>;

struct Apply {
    caller: String,
    target: Point,
    args: Vec<Point>,
    result: Point,
    pairs: Changes,
    implicit: bool,
}

enum Object {
    Function {
        name: Option<String>,
        params: Vec<Point>,
        result: Point,
    },
    Record(Fields),
    Sign,
}

#[derive(Default)]
struct Graph {
    globals: BTreeMap<String, Point>,
    contextual: BTreeSet<String>,
    context: Option<Site>,
    instances: BTreeMap<(Option<Site>, Site), Point>,
    active: BTreeMap<String, Point>,
    locals: BTreeMap<String, Point>,
    links: BTreeSet<(Point, Point)>,
    values: Vec<BTreeSet<Point>>,
    objects: BTreeMap<Point, Object>,
    projections: Vec<(Point, String, Point)>,
    sites: Vec<Apply>,
    eager: BTreeSet<String>,
    refs: BTreeMap<String, BTreeSet<String>>,
    calls: Calls,
    premises: Vec<(Point, String)>,
    contributes: Vec<(Point, Point)>,
}

pub(super) fn analyze(checker: &Checker) -> Calls {
    let mut graph = Graph::default();
    let defs = &checker.report.image.definitions;
    for (name, d) in defs {
        let outgoing = graph.refs.entry(name.clone()).or_default();
        references(&d.body, outgoing);
    }
    for name in defs.keys() {
        if checker.headers[name]
            .params
            .iter()
            .any(|p| p.ty.function().is_some())
            // Give each use of a higher-order helper its own callback
            // flow. Self references share the active instance. Mutual
            // recursion still needs the named component's shared points.
            && (!graph.refs[name].contains(name)
                || (checker.headers[name].purity.is_pure() && checker.headers[name].result.is_some()))
            && !dependencies(&graph.refs, graph.refs[name].iter().filter(|q| *q != name).cloned()).contains(name)
        {
            graph.contextual.insert(name.clone());
        }
        let decl = &checker.world.defs[name];
        if decl.item.kind == Kind::Static
            && checker.headers[name].generics.is_empty()
            && !checker.captures.contains_key(name)
        {
            graph.eager.insert(name.clone());
        }
    }
    for (name, d) in defs {
        graph.locals.clear();
        let decl = &checker.world.defs[name];
        let h = &checker.headers[name];
        let named = world::callable(decl.item.kind);
        let layers = usize::from(named)
            + usize::from(!h.generics.is_empty())
            + usize::from(world::instance(decl.item.kind))
            + usize::from(checker.captures.contains_key(name));
        let global = graph.global(name);
        graph.calls.owners.insert(name.clone(), name.clone());
        let mut scope = Routine {
            checker,
            name: name.clone(),
            owner: name,
        };
        let mut term = &d.body;
        let mut output = global;
        let mut origins = Locals::default();
        // An applied receiver or implicit group can produce a closure
        // without entering its body. Only the last group enters the routine.
        for layer in 0..layers {
            let Lambda(params, body) = &**term else { break };
            let enters = layer + 1 == layers;
            if enters && named {
                origins.origins.extend(
                    params
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.key != "_")
                        .map(|(i, p)| {
                            (
                                p.key.clone(),
                                Some(Origin::Value(Parameter::Input(i), Change::Same)),
                            )
                        }),
                );
                if decl.item.kind == Kind::Method
                    && let Some(receiver) = &h.env.receiver
                {
                    origins.origins.insert(
                        receiver.term.head().unwrap().to_owned(),
                        Some(Origin::Value(Parameter::Receiver, Change::Same)),
                    );
                }
            }
            output = graph.function(output, enters.then(|| name.clone()), params);
            term = body;
        }
        let result = scope.walk(&mut graph, term, &origins);
        graph.link(result, output);
    }
    graph.solve(checker)
}

pub(super) fn references(term: &T, names: &mut BTreeSet<String>) {
    match &**term {
        Global(q, _) => {
            names.insert(q.clone());
            return;
        }
        Specialized(q, _, body) => {
            names.insert(q.clone());
            references(body, names);
            return;
        }
        _ => {}
    }
    term.map(&mut |t| {
        references(t, names);
        t.clone()
    });
}

pub(super) fn dependencies(
    refs: &BTreeMap<String, BTreeSet<String>>,
    roots: impl Iterator<Item = String>,
) -> BTreeSet<String> {
    let mut pending = roots.collect::<Vec<_>>();
    let mut active = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if active.insert(name.clone())
            && let Some(deps) = refs.get(&name)
        {
            pending.extend(deps.iter().cloned());
        }
    }
    active
}

impl Graph {
    fn point(&mut self) -> Point {
        let p = self.values.len();
        self.values.push(BTreeSet::new());
        p
    }
    fn global(&mut self, n: &str) -> Point {
        if let Some(p) = self.globals.get(n) {
            return *p;
        }
        let p = self.point();
        self.globals.insert(n.to_owned(), p);
        p
    }
    fn local(&mut self, n: &str) -> Point {
        if n == "_" {
            return self.point();
        }
        if let Some(p) = self.locals.get(n) {
            return *p;
        }
        let p = self.point();
        self.locals.insert(n.to_owned(), p);
        p
    }
    fn introduce(&mut self, key: &str) -> Point {
        let p = self.point();
        if key != "_" {
            self.locals.insert(key.to_owned(), p);
        }
        p
    }
    fn object(&mut self, p: Point, o: Object) {
        self.objects.insert(p, o);
        self.values[p].insert(p);
    }
    fn function(&mut self, p: Point, name: Option<String>, params: &[Slot]) -> Point {
        let params = params
            .iter()
            .map(|slot| self.introduce(&slot.key))
            .collect();
        let result = self.point();
        self.object(
            p,
            Object::Function {
                name,
                params,
                result,
            },
        );
        result
    }
    fn primitive(&mut self, prim: CallablePrimitive, h: &Header) -> Point {
        let root = self.point();
        if matches!(prim, CallablePrimitive::Sign) {
            self.object(root, Object::Sign);
            return root;
        }
        let applied = if h.generics.is_empty() {
            root
        } else {
            let result = self.point();
            self.object(
                root,
                Object::Function {
                    name: None,
                    params: vec![],
                    result,
                },
            );
            result
        };
        let inputs: Vec<_> = h.params.iter().map(|_| self.point()).collect();
        let result = self.point();
        match prim {
            CallablePrimitive::Sign => unreachable!(),
            CallablePrimitive::Return(i) => self.link(inputs[i], result),
            CallablePrimitive::ConstantLine(i) => self.object(
                result,
                Object::Function {
                    name: None,
                    params: vec![],
                    result: inputs[i],
                },
            ),
        }
        // The transport proof can affect safety even when the runtime
        // implementation only forwards the stored representation.
        if let CallablePrimitive::Return(payload) = prim {
            self.contributes.extend(
                inputs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| (i != payload).then_some((*p, result))),
            );
        }
        self.object(
            applied,
            Object::Function {
                name: None,
                params: inputs,
                result,
            },
        );
        root
    }

    fn link(&mut self, from: Point, to: Point) {
        if from != to {
            self.links.insert((from, to));
        }
    }
    fn project(&mut self, obj: Point, name: &str) -> Point {
        let p = self.point();
        self.projections.push((obj, name.to_owned(), p));
        p
    }
    fn pattern(&mut self, value: Point, pat: &Pat) {
        match pat {
            Pat::Bind(n) => {
                let p = self.introduce(n);
                self.link(value, p);
            }
            Pat::Record(_, fields) => {
                for (n, pat) in fields {
                    let field = self.project(value, n);
                    self.pattern(field, pat);
                }
            }
            _ => {}
        }
    }

    fn resolve(&self, active: Option<&BTreeSet<String>>) -> Resolution {
        let mut values = self.values.clone();
        let mut links = self.links.clone();
        let mut edges = BTreeSet::new();
        // Active declarations stay fixed during this resolution. Call
        // targets still grow with the values discovered on each pass.
        let sites: Vec<_> = self
            .sites
            .iter()
            .filter(|s| active.is_none_or(|a| a.contains(&self.calls.owners[&s.caller])))
            .collect();
        // Every iteration adds links or objects to finite sets. Newly
        // discovered call targets can in turn return callable values.
        loop {
            for (obj, key, out) in &self.projections {
                for tag in &values[*obj] {
                    if let Object::Record(fields) = &self.objects[tag]
                        && let Some(field) = fields.get(key)
                    {
                        links.insert((*field, *out));
                    }
                }
            }
            for site in &sites {
                for tag in &values[site.target] {
                    if matches!(self.objects[tag], Object::Sign) {
                        // Only the positive or negative branch is called.
                        // The Nat input carries no function. Its result can.
                        for &step in site.args.iter().skip(1).take(2) {
                            for callee in &values[step] {
                                if let Object::Function { name, result, .. } = &self.objects[callee]
                                {
                                    if let Some(to) = name {
                                        edges.insert(Edge {
                                            from: site.caller.clone(),
                                            to: to.clone(),
                                            pairs: BTreeMap::new(),
                                        });
                                    }
                                    links.insert((*result, site.result));
                                }
                            }
                        }
                        continue;
                    }
                    let Object::Function {
                        name,
                        params,
                        result,
                    } = &self.objects[tag]
                    else {
                        continue;
                    };
                    if let Some(to) = name {
                        edges.insert(Edge {
                            from: site.caller.clone(),
                            to: to.clone(),
                            pairs: site
                                .pairs
                                .iter()
                                .filter(|((source, _), _)| {
                                    *source != Parameter::Fold || *to == site.caller
                                })
                                .map(|(k, v)| (*k, *v))
                                .collect(),
                        });
                    }
                    links.extend(site.args.iter().copied().zip(params.iter().copied()));
                    links.insert((*result, site.result));
                }
            }
            let mut changed = false;
            for &(from, to) in &links {
                if from == to {
                    continue;
                }
                let Some([input, output]) = values.get_disjoint_mut([from, to]).ok() else {
                    continue;
                };
                let size = output.len();
                output.extend(input.iter().copied());
                changed |= size != output.len();
            }
            if !changed {
                return Resolution {
                    edges,
                    values,
                    links,
                };
            }
        }
    }

    fn solve(mut self, checker: &Checker) -> Calls {
        let immediate = std::mem::take(&mut self.calls.edges);
        let resolved = self.resolve(None);
        self.calls.unsafe_owner = self.check_premises(checker, &resolved);
        self.calls.edges = resolved.edges;
        self.calls.edges.extend(immediate.iter().cloned());
        // Check recursive groups at their definition site. Unrelated
        // clients may call the same helper with different callbacks.
        // Recompute using just the declarations visible through references
        // from this group, retaining opaque parameters at their contracts.
        let mut scopes = BTreeMap::<_, Vec<_>>::new();
        for group in self.calls.components().groups {
            if group.edges.is_empty() {
                continue;
            }
            let active = dependencies(
                &self.refs,
                group.names.iter().map(|n| self.calls.owners[n].clone()),
            );
            scopes.entry(active).or_default().extend(group.edges);
        }
        // Equal declaration sets select the same sites on this graph. Only
        // the original intra-group edges are candidates for removal.
        for (active, edges) in scopes {
            if self
                .sites
                .iter()
                .all(|s| active.contains(&self.calls.owners[&s.caller]))
            {
                continue;
            }
            let viable = self.resolve(Some(&active)).edges;
            for edge in edges {
                if !immediate.contains(&edge) && !viable.contains(&edge) {
                    self.calls.edges.remove(&edge);
                }
            }
        }
        self.calls
    }
}

struct Resolution {
    edges: BTreeSet<Edge>,
    values: Vec<BTreeSet<Point>>,
    links: BTreeSet<(Point, Point)>,
}

struct Routine<'a> {
    checker: &'a Checker,
    name: String,
    owner: &'a str,
}
impl Routine<'_> {
    fn scope(&self) -> &str {
        self.checker
            .world
            .defs
            .get(self.owner)
            .map_or("", |d| d.scope.as_str())
    }

    fn specialized(&mut self, g: &mut Graph, n: &str, x: &T, env: &Locals) -> Point {
        if matches!(&**x, Global(..)) {
            return self.walk(g, x, env);
        }
        let Some(decl) = self.checker.world.defs.get(n) else {
            return self.walk(g, x, env);
        };
        if decl.item.kind == Kind::Field {
            return self.walk(g, x, env);
        }
        if n != self.owner && g.contextual.contains(n) {
            return self.walk(g, x, env);
        }
        if g.eager.contains(n) {
            g.calls.edges.insert(Edge {
                from: self.name.clone(),
                to: n.to_owned(),
                pairs: BTreeMap::new(),
            });
        }
        let Some(h) = self.checker.headers.get(n) else {
            return self.walk(g, x, env);
        };
        let named = world::callable(decl.item.kind);
        let layers = usize::from(named)
            + usize::from(!h.generics.is_empty())
            + usize::from(world::instance(decl.item.kind));
        if layers == 0 || !matches!(&**x, Lambda(..)) {
            return self.walk(g, x, env);
        }
        let entry = g.point();
        let outer = g.locals.clone();
        let mut term = x;
        let mut output = entry;
        let mut origins = Locals::default();
        for (k, from) in &env.origins {
            if matches!(from, Some(Origin::Inductor(_) | Origin::Hypothesis)) {
                origins.origins.insert(k.clone(), from.clone());
            }
        }
        for layer in 0..layers {
            let Lambda(params, body) = &**term else {
                break;
            };
            let enters = layer + 1 == layers;
            if enters && named {
                origins.origins.extend(
                    params
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.key != "_")
                        .map(|(i, p)| {
                            (
                                p.key.clone(),
                                Some(Origin::Value(Parameter::Input(i), Change::Same)),
                            )
                        }),
                );
                if decl.item.kind == Kind::Method
                    && let Some(receiver) = &h.env.receiver
                {
                    origins.origins.insert(
                        receiver.term.head().unwrap().to_owned(),
                        Some(Origin::Value(Parameter::Receiver, Change::Same)),
                    );
                }
            }
            output = g.function(output, enters.then(|| n.to_owned()), params);
            term = body;
        }
        let mut routine = Routine {
            checker: self.checker,
            name: n.to_owned(),
            owner: n,
        };
        let result = routine.walk(g, term, &origins);
        g.locals = outer;
        g.link(result, output);
        entry
    }

    // Separate callbacks at distinct uses of a higher-order helper. A nested
    // helper shares its inner reference to induct, so include one enclosing
    // site without growing an unbounded call string; recursion shares the
    // active instance.
    fn instance(&self, g: &mut Graph, n: &str, site: &T) -> Point {
        let site = Rc::as_ptr(&site.0);
        if let Some(p) = g.instances.get(&(g.context, site)) {
            return *p;
        }
        let entry = g.point();
        g.instances.insert((g.context, site), entry);
        let context = g.context.replace(site);
        g.active.insert(n.to_owned(), entry);
        let body = &self.checker.report.image.definitions[n].body;
        let outer = std::mem::take(&mut g.locals);
        let mut routine = Routine {
            checker: self.checker,
            name: n.to_owned(),
            owner: n,
        };
        let p = routine.walk(g, body, &Locals::default());
        g.locals = outer;
        g.link(p, entry);
        g.active.remove(n);
        g.context = context;
        entry
    }

    fn walk(&mut self, g: &mut Graph, term: &T, env: &Locals) -> Point {
        descend(|| {
            match &**term {
                Local(n) => g.local(n),
                Global(n, _) => {
                    if let Some(p) = g.active.get(n) {
                        return *p;
                    }
                    if n != self.owner && g.contextual.contains(n) {
                        return self.instance(g, n, term);
                    }
                    if let Some(primitive) = CallablePrimitive::lookup(n)
                        && let Some(h) = self.checker.headers.get(n)
                    {
                        return g.primitive(primitive, h);
                    }
                    if g.eager.contains(n) {
                        g.calls.edges.insert(Edge {
                            from: self.name.clone(),
                            to: n.clone(),
                            pairs: BTreeMap::new(),
                        });
                    }
                    g.global(n)
                }
                Lambda(params, body) => {
                    let p = g.point();
                    let name = format!("#lambda:{p}");
                    g.calls.owners.insert(name.clone(), self.owner.to_owned());
                    if self.checker.partial_lambdas.contains(term) {
                        g.calls.partial.insert(name.clone());
                    }
                    // Specialization can embed the same method body at several
                    // use sites. Each lexical binding has a fresh flow point.
                    let outer = g.locals.clone();
                    let out = g.function(p, Some(name.clone()), params);
                    let mut routine = Routine {
                        name,
                        owner: self.owner,
                        checker: self.checker,
                    };
                    // Captured functions keep their identities, but a parent
                    // routine's input positions are not this lambda's inputs.
                    let mut scope = Locals::default();
                    for (k, from) in &env.origins {
                        if matches!(from, Some(Origin::Inductor(_) | Origin::Hypothesis)) {
                            scope.origins.insert(k.clone(), from.clone());
                        }
                    }
                    for (i, p) in params.iter().enumerate().filter(|(_, p)| p.key != "_") {
                        scope
                            .origins
                            .entry(p.key.clone())
                            .or_insert(Some(Origin::Value(Parameter::Input(i), Change::Same)));
                    }
                    let result = routine.walk(g, body, &scope);
                    g.locals = outer;
                    g.link(result, out);
                    p
                }
                AtLevels(x, _) | Block(x) | Argument { value: x, .. } => self.walk(g, x, env),
                Specialized(n, _, x) => self.specialized(g, n, x, env),
                At(x, coords, _) => {
                    // Projecting a line enters its body. Merely obtaining
                    // the line does not. The returned value might itself
                    // be a function and needs its own flow point.
                    let target = self.walk(g, x, env);
                    let result = g.point();
                    let args = coords
                        .iter()
                        .map(|n| match n.as_str() {
                            "0" | "1" => g.point(),
                            _ => g.local(n),
                        })
                        .collect();
                    g.sites.push(Apply {
                        caller: self.name.clone(),
                        target,
                        args,
                        result,
                        pairs: BTreeMap::new(),
                        implicit: false,
                    });
                    result
                }
                Let(k, x, y) => {
                    let value = self.walk(g, x, env);
                    let outer = g.locals.clone();
                    let local = g.introduce(k);
                    g.link(value, local);
                    let mut scope = env.clone();
                    scope
                        .origins
                        .insert(k.clone(), origin(self.checker, self.scope(), x, env));
                    if self.checker.measures.contains_key(&self.name) {
                        scope.facts.bind(k, x);
                    }
                    let result = self.walk(g, y, &scope);
                    g.locals = outer;
                    result
                }
                Call(f, args) | Instantiate(f, args) => {
                    let mut target = self.walk(g, f, env);
                    let callee = origin(self.checker, self.scope(), f, env);
                    let induction = match (&**term, &callee) {
                        (Call(..), Some(Origin::Inductor(n))) => Some(n),
                        _ => None,
                    };
                    // Two uses of one alias must not feed each other's step
                    // closures into the induction hypothesis. Keep the original
                    // reference for safety dependencies, not callback flow.
                    let head = match &**f {
                        Instantiate(base, _) => base,
                        _ => f,
                    };
                    if let Some(n) = induction
                        && head.head() != Some(n)
                        && n != self.owner
                        && !g.active.contains_key(n)
                        && g.contextual.contains(n)
                    {
                        let original = target;
                        target = self.instance(g, n, term);
                        if !self.checker.headers[n].generics.is_empty() {
                            let result = g.point();
                            g.sites.push(Apply {
                                caller: self.name.clone(),
                                target,
                                args: vec![],
                                result,
                                pairs: Changes::new(),
                                implicit: true,
                            });
                            target = result;
                        }
                        g.contributes.push((original, target));
                    }
                    let out = g.point();
                    let mut pairs: Changes = args
                        .iter()
                        .enumerate()
                        .filter_map(|(j, x)| match origin(self.checker, self.scope(), x, env) {
                            Some(Origin::Value(i, c)) => Some(((i, Parameter::Input(j)), c)),
                            _ => None,
                        })
                        .collect();
                    if let Some(Origin::BoundMethod(i, c)) = callee {
                        pairs.insert((i, Parameter::Receiver), c);
                    }
                    if matches!(&**term, Call(..)) {
                        self.checker
                            .compare_measures(&self.name, f, args, &env.facts, &mut pairs);
                    }
                    // A functional induction hypothesis is a value built
                    // on the strictly smaller tail. In a fold returning
                    // closures, calling it (or a function stored in its
                    // fields) can re-enter the same lambda.
                    if matches!(callee, Some(Origin::Hypothesis)) {
                        pairs.insert((Parameter::Fold, Parameter::Fold), Change::Smaller);
                    }
                    let actuals: Vec<_> = args
                        .iter()
                        .enumerate()
                        .map(|(i, x)| {
                            if induction.is_some()
                                && i == 2
                                && let Lambda(ps, _) = &**x
                                && let Some(ih) = ps.last()
                                && ih.key != "_"
                            {
                                let mut step = env.clone();
                                step.origins
                                    .insert(ih.key.clone(), Some(Origin::Hypothesis));
                                self.walk(g, x, &step)
                            } else {
                                self.walk(g, x, env)
                            }
                        })
                        .collect();
                    g.sites.push(Apply {
                        caller: self.name.clone(),
                        target,
                        args: actuals,
                        result: out,
                        pairs,
                        implicit: matches!(&**term, Instantiate(..)),
                    });
                    out
                }
                Impossible(premises) => {
                    for t in premises {
                        let p = self.walk(g, t, env);
                        g.premises.push((p, self.owner.to_owned()));
                    }
                    g.point()
                }
                Witness(ps) => {
                    let out = g.point();
                    for term in ps {
                        let input = self.walk(g, term, env);
                        g.contributes.push((input, out));
                    }
                    out
                }
                Record(tag, fields) => {
                    let p = g.point();
                    let indices = self.checker.report.image.case_arguments(tag);
                    let fs = fields
                        .iter()
                        .chain(&indices)
                        .map(|(k, v)| (k.clone(), self.walk(g, v, env)))
                        .collect();
                    g.object(p, Object::Record(fs));
                    p
                }
                Select(obj, name) => {
                    let p = self.walk(g, obj, env);
                    g.project(p, name)
                }
                Rebuild {
                    recur,
                    input,
                    body,
                    value,
                } => {
                    let v = self.walk(g, value, env);
                    let outer = g.locals.clone();
                    let param = g.introduce(input);
                    g.link(v, param);
                    let rec = g.introduce(recur);
                    let result = g.point();
                    g.object(
                        rec,
                        Object::Function {
                            name: None,
                            params: vec![param],
                            result,
                        },
                    );
                    let out = self.walk(g, body, env);
                    g.link(out, result);
                    g.locals = outer;
                    result
                }
                Match(x, arms) => {
                    let value = self.walk(g, x, env);
                    let out = g.point();
                    if arms.is_empty() {
                        g.premises.push((value, self.owner.to_owned()));
                    }
                    g.contributes.push((value, out));
                    for (arm, body) in arms {
                        let outer = g.locals.clone();
                        let mut scope = env.clone();
                        for (pat, tested, input) in std::iter::once((&arm.pattern, x, Some(value)))
                            .chain(arm.guards.iter().map(|(pat, t)| (pat, t, None)))
                        {
                            let source = input.unwrap_or_else(|| self.walk(g, tested, &scope));
                            let from = origin(self.checker, self.scope(), tested, &scope);
                            pattern_origins(self.checker, self.scope(), pat, from, &mut scope);
                            if self.checker.measures.contains_key(&self.name) {
                                scope.facts.refine(self.checker, tested, pat);
                            }
                            g.pattern(source, pat);
                            if input.is_none() {
                                g.contributes.push((source, out));
                            }
                        }
                        let r = self.walk(g, body, &scope);
                        g.locals = outer;
                        g.link(r, out);
                    }
                    out
                }
                _ => g.point(),
            }
        })
    }
}
