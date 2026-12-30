//! Finite, flow-insensitive function-value analysis. Building a closure
//! introduces a value. A call edge arises only at a matching application.
//! Inputs, returned closures and record projections are inclusion constraints,
//! so a callback can flow through several functions before its first use.
use super::*;
use crate::library::CallablePrimitive;
mod cache;
pub use cache::CheckSession;
mod propagate;
mod safety;

type Point = usize;
type Site = *const core::Form;
type Fields = BTreeMap<String, Point>;

#[derive(serde::Serialize)]
struct Apply {
    caller: String,
    target: Point,
    args: Vec<Point>,
    result: Point,
    pairs: Changes,
    implicit: bool,
}

#[derive(serde::Serialize)]
enum Object {
    Function {
        name: Option<String>,
        params: Vec<Point>,
        result: Point,
    },
    Record(Fields),
    Sign,
}

// Serialize every input to solve. Skip only construction state and
// the source positions restored after solving.
#[derive(Default, serde::Serialize)]
struct Graph {
    #[serde(skip)]
    layout: Option<cache::Layout>,
    #[serde(skip)]
    probe: Option<cache::Probe>,
    #[serde(skip)]
    skipped: Vec<Point>,
    globals: BTreeMap<String, Point>,
    #[serde(skip)]
    contextual: BTreeSet<String>,
    #[serde(skip)]
    context: Option<Site>,
    #[serde(skip)]
    instances: BTreeMap<(Option<Site>, Site), Point>,
    #[serde(skip)]
    active: BTreeMap<String, Point>,
    #[serde(skip)]
    locals: BTreeMap<String, Point>,
    links: BTreeSet<(Point, Point)>,
    points: usize,
    objects: BTreeMap<Point, Object>,
    projections: Vec<(Point, String, Point)>,
    sites: Vec<Apply>,
    #[serde(skip)]
    eager: BTreeSet<String>,
    refs: BTreeMap<String, BTreeSet<String>>,
    calls: Calls,
    premises: Vec<(Point, String)>,
    contributes: Vec<(Point, Point)>,
}

pub(super) fn analyze(checker: &Checker, session: Option<&mut CheckSession>) -> Calls {
    let mut graph = prepare(checker);
    if let Some(session) = session {
        let result = session.analyze(checker, graph);
        #[cfg(test)]
        assert_eq!(result, analyze(checker, None));
        return result;
    }
    graph.expand(checker);
    graph.solve(checker)
}

// Keep all explicit slots of each direct call in the replayed group.
// Missing entries, including padding at smaller arities, are unknown.
#[cfg(test)]
type InputMatrix = Vec<Vec<Option<bool>>>;

#[cfg(test)]
pub(crate) struct InputGraph {
    pub(crate) width: usize,
    pub(crate) calls: BTreeSet<(usize, usize, InputMatrix)>,
    pub(crate) rejected: BTreeSet<(usize, InputMatrix)>,
}

// A higher-order instance has a synthetic entry routine. Only the
// function linked into its entry by expand_instance stands for the
// declaration. Nested closures also have owners but different inputs.
#[cfg(test)]
pub(crate) fn structural_inputs(
    checker: &Checker,
    names: &[String],
    arities: &[usize],
) -> Option<InputGraph> {
    let width = *arities.iter().max()?;
    let mut graph = prepare(checker);
    graph.expand(checker);
    let entries: BTreeSet<_> = graph.instances.values().copied().collect();
    let mut positions: BTreeMap<_, _> = names.iter().cloned().zip(0..).collect();
    for &(point, entry) in &graph.links {
        if entries.contains(&entry)
            && let Some(Object::Function {
                name: Some(name), ..
            }) = graph.objects.get(&point)
            && let Some(&i) = positions.get(&graph.calls.owners[name])
        {
            positions.insert(name.clone(), i);
        }
    }
    let matrix = |from: usize, to: usize, edge: &Edge| {
        let mut rows = vec![vec![None; width]; width];
        for (&(i, j), &c) in &edge.pairs {
            let (Parameter::Input(i), Parameter::Input(j)) = (i, j) else {
                return None;
            };
            if i >= *arities.get(from)? || j >= *arities.get(to)? {
                return None;
            }
            rows[i][j] = Some(c == Change::Smaller);
        }
        Some(rows)
    };
    let mut calls = BTreeSet::new();
    for edge in graph.solve(checker).edges {
        if let (Some(&from), Some(&to)) = (positions.get(&edge.from), positions.get(&edge.to)) {
            calls.insert((from, to, matrix(from, to, &edge)?));
        }
    }
    let mut rejected = BTreeSet::new();
    for edge in checker.rejected_loops.0.borrow().iter() {
        if let Some(&i) = positions.get(&edge.from) {
            rejected.insert((i, matrix(i, i, edge)?));
        }
    }
    Some(InputGraph {
        width,
        calls,
        rejected,
    })
}

fn prepare(checker: &Checker) -> Graph {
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
    graph
}

impl Graph {
    fn expand(&mut self, checker: &Checker) {
        for (name, d) in &checker.report.image.definitions {
            let start = self.points;
            definition(self, checker, name, &d.body);
            if let Some(layout) = &mut self.layout {
                layout.roots.insert(name.clone(), start..self.points);
            }
        }
    }
}

fn definition(graph: &mut Graph, checker: &Checker, name: &str, body: &T) {
    graph.locals.clear();
    let decl = &checker.world.defs[name];
    let h = &checker.headers[name];
    let named = world::callable(decl.item.kind);
    let layers = usize::from(named)
        + usize::from(!h.generics.is_empty())
        + usize::from(world::instance(decl.item.kind))
        + usize::from(checker.captures.contains_key(name));
    let global = graph.global(name);
    graph.calls.owners.insert(name.to_owned(), name.to_owned());
    let mut scope = Routine {
        checker,
        name: name.to_owned(),
        owner: name,
    };
    let mut term = body;
    let mut output = global;
    let mut origins = Locals::default();
    // An applied receiver or implicit group can produce a closure
    // without entering its body. Only the last group enters the routine.
    for layer in 0..layers {
        let Lambda(params, body) = &**term else { break };
        let enters = layer + 1 == layers;
        if enters && named {
            origins
                .origins
                .extend(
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
        output = graph.function(output, enters.then(|| name.to_owned()), params);
        term = body;
    }
    let result = scope.walk(graph, term, &origins);
    graph.link(result, output);
}

pub(super) fn references(term: &T, names: &mut BTreeSet<String>) {
    descend(|| match &**term {
        Global(q, _) => {
            names.insert(q.clone());
        }
        Specialized(q, _, body) => {
            names.insert(q.clone());
            references(body, names);
        }
        _ => term.for_each_child(|child| references(child, names)),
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
        let p = self.points;
        self.points += 1;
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
        if let Some(probe) = &mut g.probe {
            // The enclosing body sees one placeholder. A nested expansion
            // can insert work into each of the ordered constraint lists.
            probe.children.push((
                site,
                n.to_owned(),
                [
                    g.points,
                    g.projections.len(),
                    g.sites.len(),
                    g.premises.len(),
                    g.contributes.len(),
                ],
            ));
            return g.point();
        }
        if let Some(p) = g.instances.get(&(g.context, site)) {
            return *p;
        }
        let entry = g.point();
        g.instances.insert((g.context, site), entry);
        let context = g.context.replace(site);
        self.expand_instance(g, n, entry);
        if let Some(layout) = &mut g.layout {
            layout
                .instances
                .entry(n.to_owned())
                .or_default()
                .push(entry..g.points);
        }
        g.context = context;
        entry
    }
    fn expand_instance(&self, g: &mut Graph, n: &str, entry: Point) {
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
    }

    // Only the exact forwarding of a captured pure input has the
    // input's flow point. Keeping a separate point for x => f(x)
    // can give it a spurious self-edge when passed around a loop.
    // Do not rewrite the lambda, change purity, or drop the application
    // at the eventual caller: it must still reach every target of f.
    fn forwarded(&self, g: &Graph, params: &[Slot], body: &T) -> Option<Point> {
        let [x] = params else { return None };
        let Call(f, args) = &**body.unblock() else {
            return None;
        };
        let (Local(k), [arg]) = (&**f, args.as_slice()) else {
            return None;
        };
        if x.erased
            || x.upper
            || x.key == "_"
            || k == &x.key
            || !matches!(&**arg, Local(a) if *a == x.key)
        {
            return None;
        }
        // An instance may enter the declaration through a synthetic
        // lambda. The owner still has the original parameter keys.
        let slot = self
            .checker
            .headers
            .get(self.owner)?
            .params
            .iter()
            .find(|p| &p.key == k)?;
        let Pi(inputs, purity, _) = &*slot.ty else {
            return None;
        };
        let [input] = inputs.as_slice() else {
            return None;
        };
        (!slot.erased && !slot.upper && !input.erased && !input.upper && purity.is_pure())
            .then_some(())?;
        g.locals.get(k).copied()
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
                    let partial = self.checker.partial_lambdas.contains(term);
                    if !partial && let Some(target) = self.forwarded(g, params, body) {
                        return target;
                    }
                    let p = g.point();
                    let name = format!("#lambda:{p}");
                    g.calls.owners.insert(name.clone(), self.owner.to_owned());
                    if partial {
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
                    // A lexical forwarding point has exactly one input.
                    // Keep its source position for anonymous routine names.
                    if (g.layout.is_some() || g.probe.is_some())
                        && self.checker.report.image.assumptions.is_empty()
                    {
                        g.skipped.push(g.points);
                        if k != "_" {
                            g.locals.insert(k.clone(), value);
                        }
                    } else {
                        let local = g.introduce(k);
                        g.link(value, local);
                    }
                    let mut scope = env.clone();
                    scope.origins.insert(
                        k.clone(),
                        origin(self.checker, self.scope(), x, env, Access::Fields),
                    );
                    if self.checker.measures.contains_key(&self.name) {
                        scope.facts.bind(k, x);
                    }
                    let result = self.walk(g, y, &scope);
                    g.locals = outer;
                    result
                }
                Call(f, args) | Instantiate(f, args) => {
                    let mut target = self.walk(g, f, env);
                    let callee = origin(self.checker, self.scope(), f, env, Access::Whole);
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
                        .filter_map(|(j, x)| {
                            match origin(self.checker, self.scope(), x, env, Access::Whole) {
                                Some(Origin::Value(i, c)) => Some(((i, Parameter::Input(j)), c)),
                                _ => None,
                            }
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
                    let mut fs: Fields = fields
                        .iter()
                        .map(|(k, v)| (k.clone(), self.walk(g, v, env)))
                        .collect();
                    let before = g.probe.as_ref().map(|probe| probe.children.len());
                    fs.extend(
                        indices
                            .iter()
                            .map(|(k, v)| (k.clone(), self.walk(g, v, env))),
                    );
                    if let Some(probe) = &mut g.probe
                        && before != Some(probe.children.len())
                    {
                        // Generated index terms need not outlive this traversal.
                        probe.generated = true;
                    }
                    g.object(p, Object::Record(fs));
                    p
                }
                Select(obj, core::Projection { name, .. }) => {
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
                            let from =
                                origin(self.checker, self.scope(), tested, &scope, Access::Fields);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_long_field_path_preserves_its_shared_tail() {
        let field = |child| Rc::new(FieldOrigins(BTreeMap::from([("item".into(), child)])));
        let tail = field(Origin::Value(Parameter::Input(0), Change::Same));
        let mut node = tail.clone();
        for _ in 0..8192 {
            node = field(Origin::Fields(node));
        }
        let head = Rc::downgrade(&node);
        drop(node);
        assert!(head.upgrade().is_none());
        assert_eq!(Rc::strong_count(&tail), 1);
        assert!(matches!(
            tail.0["item"],
            Origin::Value(Parameter::Input(0), Change::Same)
        ));
    }

    #[test]
    fn a_packed_argument_preserves_the_original_change_only_on_projection() {
        let checker = Checker::default();
        let mut locals = Locals::default();
        let packed = T::from(Record(
            T::named("Box"),
            vec![("item".into(), T::local("x"))],
        ));
        let arg = T::from(Block(packed.argument(true, false)));
        for change in [Change::Same, Change::Smaller] {
            let input = Origin::Value(Parameter::Input(0), change);
            locals.origins.insert("x".into(), Some(input));
            let trace = |x| origin(&checker, "#root", x, &locals, Access::Whole);
            assert!(trace(&arg).is_none());
            let selected = arg.select("item");
            assert!(matches!(trace(&selected),
                Some(Origin::Value(Parameter::Input(0), c)) if c == change));
        }
    }

    #[test]
    fn references_follow_guards_and_specialized_bodies_but_skip_type_arguments() {
        let head = ArmHead {
            pattern: Pat::Any,
            guards: vec![(Pat::Bool(true), T::global("guard"))],
        };
        let subject = Global("subject".into(), vec![T::global("level")]);
        let result = Specialized("callee".into(), vec![T::global("type")], T::global("body"));
        let term = Match(subject.into(), vec![(head, result.into())]);
        let mut names = BTreeSet::new();
        references(&term.into(), &mut names);
        assert_eq!(
            names,
            BTreeSet::from(["subject", "guard", "callee", "body"].map(String::from))
        );
    }
}
