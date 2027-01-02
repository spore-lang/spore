//! Backward demands on checked values. A projection carries a reference to
//! its consumer, so a recursive list traversal generates a finite cycle of
//! constraints rather than longer and longer field paths.
use super::*;
use std::collections::VecDeque;

/// Quantities for one closed program. Logical definitions, safety proofs
/// and the public calling convention do not change when the root changes.
#[derive(Default)]
pub struct Layout {
    pub variables: BTreeSet<String>,
    pub indices: BTreeSet<String>,
    pub assumptions: BTreeSet<String>,
    /// Dynamic field reads, keyed by field name and concrete receiver.
    pub projections: Targets,
    fields: BTreeSet<(String, String)>,
    uncalled: BTreeSet<T>,
}

impl Layout {
    /// A shared record slot can require constructing a closure even when
    /// this particular field is never called and has no retained captures.
    pub fn uncalled(&self, lambda: &T) -> bool {
        self.uncalled.contains(lambda)
    }

    pub fn keeps(&self, tag: &T, field: &str) -> bool {
        if core::is_index(field) {
            return self.indices.contains(field);
        }
        tag.head()
            .is_none_or(|n| self.fields.contains(&(n.into(), field.into())))
    }
}

impl Image {
    /// The evaluator and analysis must agree on where the caller can
    /// know the implementation. Native and indirect calls keep the ABI
    /// specified by the source arrow.
    pub fn direct_parameters(&self, f: &T, native: fn(&str) -> bool) -> Option<&[Slot]> {
        let (base, implicit) = match &**f {
            Instantiate(g, _) => (g, true),
            _ => (f, false),
        };
        let Global(n, _) = &**base else { return None };
        if native(n) {
            return None;
        }
        let mut body = &self.definitions.get(n)?.body;
        if implicit && let Lambda(_, b) = &**body {
            body = b;
        }
        if let Lambda(ps, _) = &**body {
            Some(ps)
        } else {
            None
        }
    }

    /// Run the same demand solver as the backends, without collecting a
    /// second set of global names on every ordinary build.
    pub fn runtime_globals(&self, entry: &str) -> BTreeSet<String> {
        let mut graph = Graph::new(self, |_| false);
        let root = graph.global(entry);
        graph.propagate([root]);
        graph
            .globals
            .into_iter()
            .filter_map(|(name, i)| (!graph.nodes[i].uses.is_empty()).then_some(name))
            .collect()
    }

    pub fn layout(&self, entry: &str, native: fn(&str) -> bool) -> Layout {
        self.layout_for(&[entry], native)
    }

    /// Multiple entry points in one executable must agree on the calling
    /// convention and record layout of every shared definition.
    pub fn layout_for(&self, entries: &[&str], native: fn(&str) -> bool) -> Layout {
        let mut graph = Graph::new(self, native);
        let roots = entries
            .iter()
            .map(|name| graph.global(name))
            .collect::<Vec<_>>();
        graph.solve(roots)
    }
}

pub(super) fn exports(image: &Image) -> Layout {
    let mut graph = Graph::new(image, |_| false);
    let roots = image
        .definitions
        .keys()
        .map(|name| graph.global(name))
        .collect::<Vec<_>>();
    graph.solve(roots)
}

type Targets = BTreeMap<String, BTreeMap<String, String>>;
type Point = usize;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Need {
    Execute,
    Tag,
    Whole,
    Read(usize),
    Apply(Point),
}

enum OnUse {
    Define(T),
    Require(Point, Need),
    Connect(Point, Point),
}

#[derive(Default)]
enum Producer {
    #[default]
    Other,
    Closure(Point, Vec<Point>),
    Opaque,
    Refinements(String),
    Record(String, BTreeMap<String, Point>),
}

#[derive(Default)]
struct Node {
    uses: BTreeSet<Need>,
    edges: BTreeSet<Point>,
    activate: Vec<OnUse>,
    producer: Producer,
}

struct Graph<'a> {
    image: &'a Image,
    native: fn(&str) -> bool,
    nodes: Vec<Node>,
    opaque: Point,
    locals: BTreeMap<String, Point>,
    globals: BTreeMap<String, Point>,
    // Compiler-generated structural maps have a known input and body
    // even on a recursive back edge.
    mappers: BTreeMap<String, Point>,
    closures: Vec<(T, Point, Point)>,
    fields: BTreeMap<(String, String), Point>,
    indices: BTreeMap<String, Point>,
    reads: Vec<(core::Projection, Point)>,
    queue: VecDeque<(Point, Need)>,
}

impl<'a> Graph<'a> {
    fn new(image: &'a Image, native: fn(&str) -> bool) -> Self {
        Self {
            image,
            native,
            nodes: vec![Node {
                producer: Producer::Opaque,
                ..Node::default()
            }],
            opaque: 0,
            locals: BTreeMap::new(),
            globals: BTreeMap::new(),
            mappers: BTreeMap::new(),
            closures: vec![],
            fields: BTreeMap::new(),
            indices: BTreeMap::new(),
            reads: vec![],
            queue: VecDeque::new(),
        }
    }

    fn point(&mut self) -> Point {
        let i = self.nodes.len();
        self.nodes.push(Node::default());
        i
    }

    fn global(&mut self, k: &str) -> Point {
        if let Some(&i) = self.globals.get(k) {
            return i;
        }
        let i = self.point();
        self.globals.insert(k.to_owned(), i);
        // The first demand on a global opens its body exactly once. Record
        // the point before expansion so a recursive reference reuses it.
        if let Some(def) = self.image.definitions.get(k)
            && !(self.native)(k)
        {
            self.nodes[i].activate.push(OnUse::Define(def.body.clone()));
        }
        i
    }

    fn local(&mut self, k: &str) -> Point {
        if let Some(&i) = self.locals.get(k) {
            return i;
        }
        let i = self.point();
        self.locals.insert(k.to_owned(), i);
        i
    }

    fn slot(&mut self, owner: &str, k: &str) -> Point {
        if core::is_index(k) {
            if let Some(&i) = self.indices.get(k) {
                return i;
            }
            let i = self.point();
            self.indices.insert(k.to_owned(), i);
            return i;
        }
        let key = (owner.into(), k.into());
        if let Some(&i) = self.fields.get(&key) {
            return i;
        }
        let i = self.point();
        self.fields.insert(key, i);
        i
    }

    // A projection has a single result and field name, even if its
    // demand reaches many producers through recursive calls.
    fn read(&mut self, source: Point, field: core::Projection, result: Point) {
        let id = self.reads.len();
        self.reads.push((field, result));
        self.require(result, source, Need::Read(id));
    }

    fn require(&mut self, when: Point, at: Point, need: Need) {
        self.nodes[when].activate.push(OnUse::Require(at, need));
    }
    fn connect(&mut self, when: Point, from: Point, to: Point) {
        self.nodes[when].activate.push(OnUse::Connect(from, to));
    }
    fn forward(&mut self, from: Point, to: Point) {
        self.nodes[from].edges.insert(to);
    }

    // Adding a connection after its source became active must deliver
    // the old facts as well as the ones discovered later.
    fn link(&mut self, from: Point, to: Point) {
        if self.nodes[from].edges.insert(to) {
            self.queue
                .extend(self.nodes[from].uses.iter().copied().map(|u| (to, u)));
        }
    }

    // A whole record can cross an indirect call without an edge
    // between the argument and a particular formal. Only expose the
    // tag when it can actually replace an inherited field.
    fn expose(&mut self, tag: &str, parents: &[String]) {
        let replaces_field = parents
            .iter()
            .filter_map(|p| self.image.field_types.get(p))
            .flat_map(|fields| fields.keys())
            .any(|key| self.image.method(tag, key).is_some());
        if replaces_field {
            let receiver = self.point();
            self.nodes[receiver].producer = Producer::Refinements(tag.into());
            self.link(self.opaque, receiver);
        }
    }

    fn project(&mut self, at: Point, id: usize, targets: &mut Targets) {
        let (key, result) = &self.reads[id];
        let result = *result;
        let tag = match &self.nodes[at].producer {
            Producer::Record(tag, fields) => {
                if let Some(&field) = fields.get(&key.name) {
                    self.link(result, field);
                    return;
                }
                tag
            }
            Producer::Opaque => {
                // A second projection of an indirect result is indirect too.
                self.link(result, self.opaque);
                return;
            }
            Producer::Refinements(tag) => {
                let Some(owner) = key.owner.as_deref() else {
                    return;
                };
                if !self.image.parents[tag].iter().any(|p| p == owner) {
                    return;
                }
                tag
            }
            _ => return,
        };
        if let Some(name) = self.image.method(tag, &key.name) {
            targets
                .entry(key.name.clone())
                .or_default()
                .insert(tag.clone(), name.into());
            let method = self.global(name);
            self.queue
                .extend([(method, Need::Whole), (at, Need::Whole)]);
            self.link(result, self.opaque);
        }
    }

    fn propagate(&mut self, roots: impl IntoIterator<Item = Point>) -> Targets {
        let mut projections = Targets::new();
        let mut exposed = BTreeSet::new();
        self.queue
            .extend(roots.into_iter().map(|i| (i, Need::Whole)));
        while let Some((at, need)) = self.queue.pop_front() {
            let node = &mut self.nodes[at];
            if !node.uses.insert(need) {
                continue;
            }
            self.queue.extend(node.edges.iter().map(|i| (*i, need)));
            let rules = std::mem::take(&mut node.activate);
            match (&self.nodes[at].producer, need) {
                (Producer::Closure(body, _), Need::Apply(result)) => self.link(result, *body),
                (Producer::Closure(body, formals), Need::Whole) => {
                    self.queue.push_back((*body, Need::Whole));
                    for formal in formals.clone() {
                        self.link(formal, self.opaque);
                    }
                }
                (Producer::Record(tag, fields), Need::Whole) => {
                    self.queue
                        .extend(fields.values().map(|i| (*i, Need::Whole)));
                    if let Some((name, parents)) = self.image.parents.get_key_value(tag)
                        && !parents.is_empty()
                        && exposed.insert(name)
                    {
                        self.expose(name, parents);
                    }
                }
                (_, Need::Read(id)) => self.project(at, id, &mut projections),
                _ => {}
            }
            for rule in rules {
                match rule {
                    OnUse::Define(t) => {
                        let body = self.term(&t);
                        self.link(at, body);
                    }
                    OnUse::Require(i, u) => self.queue.push_back((i, u)),
                    OnUse::Connect(i, j) => self.link(i, j),
                }
            }
        }
        projections
    }

    fn solve(mut self, roots: impl IntoIterator<Item = Point>) -> Layout {
        let projections = self.propagate(roots);
        let needed = |i: &Point| !self.nodes[*i].uses.is_empty();
        let mut uncalled = self
            .closures
            .iter()
            .filter(|(_, value, body)| needed(value) && !needed(body))
            .map(|(lambda, _, _)| lambda.clone())
            .collect::<BTreeSet<_>>();
        // A checked term can be shared at several demand points.
        if !uncalled.is_empty() {
            for (lambda, _, body) in &self.closures {
                if needed(body) {
                    uncalled.remove(lambda);
                }
            }
        }
        Layout {
            projections,
            uncalled,
            variables: self
                .locals
                .into_iter()
                .filter(|(_, i)| needed(i))
                .map(|(k, _)| k)
                .collect(),
            fields: self
                .fields
                .into_iter()
                .filter(|(_, i)| needed(i))
                .map(|(k, _)| k)
                .collect(),
            indices: self
                .indices
                .into_iter()
                .filter(|(_, i)| needed(i))
                .map(|(k, _)| k)
                .collect(),
            assumptions: self
                .globals
                .into_iter()
                .filter(|(k, i)| needed(i) && self.image.assumptions.contains(k))
                .map(|(k, _)| k)
                .collect(),
        }
    }
}

fn strict(t: &T) -> bool {
    matches!(&**t, Argument { execute: true, .. })
}

impl Graph<'_> {
    fn pattern(&mut self, at: Point, source: Point, pat: &Pat) {
        match pat {
            Pat::Bind(n) => {
                let binder = self.local(n);
                self.connect(at, binder, source);
            }
            Pat::Record(_, fs) => {
                self.require(at, source, Need::Tag);
                for (k, p) in fs {
                    let field = self.point();
                    self.pattern(at, field, p);
                    if core::is_index(k) {
                        let slot = self.slot("", k);
                        self.connect(at, field, slot);
                    } else {
                        self.read(source, k.as_str().into(), field);
                    }
                }
            }
            Pat::Integer(_) | Pat::MachineInt(_) | Pat::Bool(_) => {
                self.require(at, source, Need::Whole)
            }
            Pat::Any | Pat::Never => {}
        }
    }

    fn branches(&mut self, at: Point, v: &T, arms: &core::Alternatives) {
        let source = self.term(v);
        self.require(at, source, Need::Execute);
        for (arm, body) in arms {
            self.pattern(at, source, &arm.pattern);
            for (p, test) in &arm.guards {
                let value = self.term(test);
                self.require(at, value, Need::Execute);
                self.pattern(at, value, p);
            }
            let body = self.term(body);
            self.forward(at, body);
        }
    }

    fn call(&mut self, at: Point, f: &T, args: &[T]) {
        let target = self.term(f);
        if let Local(k) = &**f
            && let Some(&formal) = self.mappers.get(k)
            && let [arg] = args
        {
            self.map_call(at, target, formal, arg);
            return;
        }
        let slots = self.image.direct_parameters(f, self.native);
        if slots.is_none() {
            self.forward(at, self.opaque);
        }
        self.require(
            at,
            target,
            if slots.is_some() {
                Need::Apply(at)
            } else {
                Need::Whole
            },
        );
        for (i, arg) in args.iter().enumerate() {
            let actual = self.term(arg);
            match slots.and_then(|ps| ps.get(i)) {
                Some(p) => {
                    if p.key != "_" {
                        let formal = self.local(&p.key);
                        self.connect(at, formal, actual);
                    }
                    if strict(arg) {
                        self.require(at, actual, Need::Execute);
                    }
                }
                _ => self.require(at, actual, Need::Whole),
            }
        }
    }

    fn map_call(&mut self, at: Point, target: Point, formal: Point, value: &T) {
        let actual = self.term(value);
        self.require(at, actual, Need::Execute);
        self.connect(at, formal, actual);
        self.require(at, target, Need::Apply(at));
    }

    fn record(&mut self, at: Point, tag: &T, fields: &[(String, T)]) {
        let mut slots = BTreeMap::new();
        for (k, x) in fields {
            let value = self.term(x);
            if strict(x) {
                self.require(at, value, Need::Execute);
            }
            if matches!(&**x, Argument { erased: true, .. }) {
                continue;
            }
            if let Some(q) = tag.head() {
                let slot = self.slot(q, k);
                // A shared representation fixes which slots exist. It
                // does not make their contents interchangeable: a read
                // of Seq[Base].head need not expose Seq[Child].head.
                let content = self.point();
                slots.insert(k.clone(), content);
                self.forward(content, value);
                self.require(content, slot, Need::Execute);
                self.connect(at, slot, value);
            } else {
                self.require(at, value, Need::Whole);
            }
        }
        for (k, x) in self.image.case_arguments(tag) {
            let slot = self.slot("", &k);
            let actual = self.term(&x);
            self.connect(at, slot, actual);
        }
        if let Some(q) = tag.head() {
            self.nodes[at].producer = Producer::Record(q.into(), slots);
        }
    }

    fn term(&mut self, t: &T) -> Point {
        descend(|| {
            let at = self.point();
            match &**t {
                Local(k) => {
                    let source = self.local(k);
                    self.forward(at, source);
                }
                Global(n, _) => {
                    let source = self.global(n);
                    self.forward(at, source);
                }
                Argument {
                    value,
                    erased: true,
                    execute: true,
                } => {
                    let x = self.term(value);
                    self.require(at, x, Need::Execute);
                }
                Argument { erased: true, .. } => {}
                AtLevels(x, _) | Block(x) | Argument { value: x, .. } => {
                    let value = self.term(x);
                    self.forward(at, value);
                }
                Specialized(_, args, x) => {
                    if matches!(&**x, Global(..))
                        && let Some(view) = args.first()
                        && let Some(owner) = view.head()
                        && let Some(slots) = self.image.types.get(owner)
                    {
                        for (slot, arg) in slots.iter().zip(view.args()) {
                            if !slot.erased {
                                let a = self.term(arg);
                                self.require(at, a, Need::Whole);
                            }
                        }
                    }
                    let value = self.term(x);
                    self.forward(at, value);
                }
                Let(k, v, b) => {
                    let body = self.term(b);
                    self.forward(at, body);
                    let actual = self.term(v);
                    if k != "_" {
                        let binder = self.local(k);
                        self.connect(at, binder, actual);
                    }
                    if strict(v) {
                        self.require(at, actual, Need::Execute);
                    }
                }
                Rec(bindings, b) => {
                    for (k, _) in bindings {
                        if k != "_" {
                            self.local(k);
                        }
                    }
                    let body = self.term(b);
                    self.forward(at, body);
                    for (k, v) in bindings {
                        let actual = self.term(v);
                        if k != "_" {
                            let binder = self.local(k);
                            self.connect(at, binder, actual);
                        }
                        if strict(v) {
                            self.require(at, actual, Need::Execute);
                        }
                    }
                }
                Lambda(ps, b) => {
                    let body = self.term(b);
                    let formals = ps
                        .iter()
                        .filter_map(|p| self.locals.get(&p.key).copied())
                        .collect();
                    self.closures.push((t.clone(), at, body));
                    self.nodes[at].producer = Producer::Closure(body, formals);
                }
                Call(f, args) | Instantiate(f, args) => self.call(at, f, args),
                Select(x, k) => {
                    let source = self.term(x);
                    self.read(source, k.clone(), at);
                }
                Rebuild {
                    recur,
                    input,
                    value,
                    body,
                } => {
                    let target = self.local(recur);
                    let formal = self.local(input);
                    self.mappers.insert(recur.clone(), formal);
                    let result = self.term(body);
                    self.nodes[target].producer = Producer::Closure(result, vec![]);
                    self.map_call(at, target, formal, value);
                }
                Match(x, arms) => self.branches(at, x, arms),
                Record(tag, fields) => self.record(at, tag, fields),
                At(p, coords, _) => {
                    self.forward(at, self.opaque);
                    let f = self.term(p);
                    self.require(at, f, Need::Whole);
                    for n in coords.iter().filter(|i| !matches!(i.as_str(), "0" | "1")) {
                        let input = self.local(n);
                        self.require(at, input, Need::Whole);
                    }
                }
                _ => {}
            }
            at
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn define(image: &mut Image, name: &str, body: impl Into<T>) {
        image.definitions.insert(
            name.into(),
            core::Definition {
                body: body.into(),
                ty: T::builtin("Bool"),
                levels: vec![],
            },
        );
    }

    #[test]
    fn a_discarded_field_does_not_open_its_dependency() {
        let mut image = Image::default();
        let record = Record(
            T::named("Pair"),
            vec![
                ("keep".into(), T::global("yes")),
                ("skip".into(), T::global("unused")),
            ],
        );
        define(&mut image, "entry", Select(record.into(), "keep".into()));
        define(&mut image, "yes", T::global("proof"));
        define(&mut image, "unused", T::global("unreachable").call(vec![]));
        image
            .assumptions
            .extend(["proof".into(), "unreachable".into()]);

        let layout = image.layout("entry", |name| {
            assert_ne!(name, "unreachable", "visited an unused definition body");
            false
        });
        assert_eq!(layout.assumptions, BTreeSet::from(["proof".into()]));
        assert_eq!(exports(&image).assumptions, image.assumptions);
    }

    #[test]
    fn method_demands_open_once_even_through_a_back_edge() {
        let mut image = Image::default();
        image
            .methods
            .insert(("Item".into(), "read".into()), "reader".into());
        define(
            &mut image,
            "entry",
            Select(Record(T::named("Item"), vec![]).into(), "read".into()),
        );
        define(
            &mut image,
            "reader",
            Lambda(
                vec![],
                Record(
                    T::named("Result"),
                    vec![
                        ("again".into(), T::global("entry")),
                        ("data".into(), T::global("axiom")),
                    ],
                )
                .into(),
            ),
        );
        image.assumptions.insert("axiom".into());

        assert_eq!(
            image.layout("entry", |_| false).assumptions,
            image.assumptions
        );
        assert!(
            image
                .layout("entry", |s| s == "reader")
                .assumptions
                .is_empty()
        );
    }
}
