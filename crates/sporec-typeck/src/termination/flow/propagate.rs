//! Propagate callable values to applications and record projections.
//! Each active scope starts with a fresh solution over the same static inputs.
use super::*;
mod incremental;
pub(super) use incremental::History;
use incremental::{Links, Trace};

#[derive(Clone, Copy)]
enum Use<'a> {
    Forward(Point),
    Project(&'a str, Point),
    Apply(&'a Apply),
    SignBranch(&'a Apply),
}

#[derive(Default)]
struct State<'a> {
    tags: BTreeSet<Point>,
    uses: Vec<Use<'a>>,
    // A dynamic link can arrive before the first use of its destination.
    sources: Vec<Point>,
}

enum Event<'a> {
    Activate(Point),
    Deliver(Use<'a>, Point),
}

#[derive(Default)]
pub(super) struct Resolution<'a> {
    trace: Option<Trace>,
    states: Vec<Option<Box<State<'a>>>>,
    events: Vec<Event<'a>>,
    pub(super) links: BTreeSet<(Point, Point)>,
}

impl<'a> Resolution<'a> {
    pub(super) fn targets(&self, p: Point) -> &BTreeSet<Point> {
        // The safety pass only asks about sites in the complete solution.
        &self.states[p].as_ref().unwrap().tags
    }

    fn observe(&mut self, p: Point, usage: Use<'a>) {
        let state = self.states[p].get_or_insert_default();
        if state.uses.is_empty() {
            self.events.push(Event::Activate(p));
        }
        state.uses.push(usage);
        self.events
            .extend(state.tags.iter().map(|&tag| Event::Deliver(usage, tag)));
    }

    fn link(&mut self, from: Point, to: Point) {
        if self.links.insert((from, to)) {
            let state = self.states[to].get_or_insert_default();
            if state.uses.is_empty() {
                state.sources.push(from);
            } else {
                self.observe(from, Use::Forward(to));
            }
        }
    }

    fn deliver(&mut self, p: Point, tag: Point) {
        let state = self.states[p].as_mut().unwrap();
        if state.tags.insert(tag) {
            self.events
                .extend(state.uses.iter().map(|&u| Event::Deliver(u, tag)));
        }
    }

    fn apply(&mut self, site: &'a Apply, object: &Object, branch: bool) -> Option<Edge> {
        if matches!(object, Object::Sign) && !branch {
            // A branch may become callable after the signed eliminator itself.
            for &step in site.args.iter().skip(1).take(2) {
                self.observe(step, Use::SignBranch(site));
            }
        }
        let Object::Function { params, result, .. } = object else {
            return None;
        };
        if !branch {
            for (&arg, &param) in site.args.iter().zip(params) {
                self.link(arg, param);
            }
        }
        self.link(*result, site.result);
        site.edge(object, branch)
    }
}

impl Apply {
    fn edge(&self, object: &Object, branch: bool) -> Option<Edge> {
        let Object::Function { name: Some(to), .. } = object else {
            return None;
        };
        Some(Edge {
            from: self.caller.clone(),
            to: to.clone(),
            pairs: if branch {
                Changes::new()
            } else {
                self.pairs
                    .iter()
                    .filter(|((source, _), _)| *source != Parameter::Fold || *to == self.caller)
                    .map(|(&k, &v)| (k, v))
                    .collect()
            },
        })
    }
}

impl Graph {
    fn resolve<'a>(
        &'a self,
        r: &mut Resolution<'a>,
        inputs: &[Vec<(Point, Use<'a>)>],
        mut sites: impl Iterator<Item = &'a Apply>,
        safety: bool,
        extra: Option<&Links>,
        mut done: impl FnMut(Edge) -> bool,
    ) {
        r.states.resize_with(self.points, || None);
        // A premise can use a field even if no application reads it. Preserve
        // all links for safety analysis, including unused projections.
        if safety {
            r.links.clone_from(&self.links);
            for (obj, key, out) in &self.projections {
                r.observe(*obj, Use::Project(key, *out));
            }
        }
        // Uses travel towards producers. New tags flow back along the same
        // links. Subscribe once per link and send each new tag exactly once.
        loop {
            let Some(event) = r.events.pop() else {
                let Some(site) = sites.next() else { break };
                r.observe(site.target, Use::Apply(site));
                continue;
            };
            match event {
                Event::Activate(p) => {
                    for &(source, usage) in &inputs[p] {
                        if !safety || !matches!(usage, Use::Project(..)) {
                            r.observe(source, usage);
                        }
                    }
                    if let Some(extra) = extra {
                        for source in extra.from(p) {
                            r.observe(source, Use::Forward(p));
                        }
                    }
                    for source in std::mem::take(&mut r.states[p].as_mut().unwrap().sources) {
                        r.observe(source, Use::Forward(p));
                    }
                    // Empty records can't supply a field or a function. Safety
                    // still distinguishes an empty set from an opaque target.
                    if let Some(obj) = self.objects.get(&p)
                        && (safety || !matches!(obj, Object::Record(fs) if fs.is_empty()))
                    {
                        r.deliver(p, p);
                    }
                }
                Event::Deliver(Use::Forward(to), tag) => r.deliver(to, tag),
                Event::Deliver(Use::Project(key, out), tag) => {
                    if let Object::Record(fields) = &self.objects[&tag]
                        && let Some(&field) = fields.get(key)
                    {
                        if let Some(trace) = &mut r.trace {
                            trace.project(field, out);
                        }
                        r.link(field, out);
                    }
                }
                Event::Deliver(usage @ (Use::Apply(site) | Use::SignBranch(site)), tag) => {
                    let branch = matches!(usage, Use::SignBranch(_));
                    let object = &self.objects[&tag];
                    if let Some(trace) = &mut r.trace
                        && !matches!(object, Object::Record(_))
                    {
                        trace.call(site.result, tag, branch);
                    }
                    if let Some(edge) = r.apply(site, object, branch)
                        && done(edge)
                    {
                        break;
                    }
                }
            }
        }
    }

    pub(super) fn solve(self, checker: &Checker) -> Calls {
        self.solve_with(checker, &[], None).0
    }

    pub(super) fn solve_with(
        mut self,
        checker: &Checker,
        roots: &[Point],
        old: Option<(&History, &[u8])>,
    ) -> (Calls, Option<History>) {
        let immediate = std::mem::take(&mut self.calls.edges);
        let mut inputs = vec![vec![]; self.points];
        for &(from, to) in &self.links {
            inputs[to].push((from, Use::Forward(to)));
        }
        let safety = !checker.report.image.assumptions.is_empty();
        for (obj, key, out) in &self.projections {
            inputs[*out].push((*obj, Use::Project(key, *out)));
        }
        let mut edges = immediate.clone();
        let history = if !safety && !roots.is_empty() {
            self.update(&inputs, roots, old, &mut edges)
        } else {
            None
        };
        if history.is_none() {
            let mut full = Resolution::default();
            self.resolve(
                &mut full,
                &inputs,
                self.sites.iter(),
                safety,
                None,
                |edge| {
                    edges.insert(edge);
                    false
                },
            );
            self.calls.unsafe_owner = self.check_premises(checker, &full);
        }
        self.calls.edges = edges;
        let mut scopes = BTreeMap::<_, BTreeSet<_>>::new();
        for mut group in self.calls.components().groups {
            group.edges.retain(|e| !immediate.contains(e));
            if group.edges.is_empty() {
                continue;
            }
            let active = dependencies(
                &self.refs,
                group.names.iter().map(|n| self.calls.owners[n].clone()),
            );
            scopes.entry(active).or_default().extend(group.edges);
        }
        // Check each recursive group only with callbacks reachable from
        // its definitions. Two equal scopes select exactly the same sites.
        let mut by_owner = BTreeMap::<_, Vec<_>>::new();
        for s in &self.sites {
            by_owner
                .entry(&self.calls.owners[&s.caller])
                .or_default()
                .push(s);
        }
        for (active, mut missing) in scopes {
            if by_owner.keys().all(|q| active.contains(*q)) {
                continue;
            }
            // Start at the callers we need to confirm. Inclusion only adds
            // edges, so a witness survives any remaining sites in this scope.
            // Removing an edge requires exhausting the entire scope.
            let callers: BTreeSet<_> = missing
                .iter()
                .map(|e| self.calls.owners[&e.from].clone())
                .collect();
            let sites = callers
                .iter()
                .chain(active.difference(&callers))
                .filter_map(|n| by_owner.get(n))
                .flatten()
                .copied();
            self.resolve(
                &mut Resolution::default(),
                &inputs,
                sites,
                false,
                None,
                |edge| {
                    missing.remove(&edge);
                    missing.is_empty()
                },
            );
            for edge in missing {
                self.calls.edges.remove(&edge);
            }
        }
        (self.calls, history)
    }
}
