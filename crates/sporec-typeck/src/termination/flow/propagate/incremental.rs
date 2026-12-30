//! Reuse only the global propagation of a successful check. A changed
//! application can both withdraw old writes and introduce new ones. First
//! invalidate the old consequences, then grow the new least solution.
//! Recursive scopes and safety checks always use the ordinary solver.
use super::*;

// The session already keeps the complete static inputs. Retain just the
// definition boundaries and the dynamic links discovered while solving.
pub(in super::super) struct History {
    roots: Box<[Point]>,
    trace: Trace,
}

#[derive(Default)]
pub(super) struct Trace {
    calls: Vec<Call>,
    fields: Vec<(u32, u32)>,
}

struct Call {
    out: u32,
    tag: u32,
    branch: bool,
}

impl Trace {
    pub(super) fn call(&mut self, out: Point, tag: Point, branch: bool) {
        self.calls.push(Call {
            out: out as u32,
            tag: tag as u32,
            branch,
        });
    }

    pub(super) fn project(&mut self, field: Point, out: Point) {
        self.fields.push((field as u32, out as u32));
    }
}

// Read only the propagation prefix of the last successful solver input.
// Postcard writes each map or sequence as a length followed by its entries.
// Decode one entry at a time so the two expanded graphs never coexist.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take<T: serde::Deserialize<'a>>(&mut self) -> Option<T> {
        let (value, rest) = postcard::take_from_bytes(self.0).ok()?;
        self.0 = rest;
        Some(value)
    }
}

// Map each old point to the corresponding offset in the new definition.
// The correspondence is only a candidate. All incoming constraints must
// match before any of the old solution can be used.
struct Alignment {
    // Byte positions allow a withdrawn call to recover its old formals.
    offsets: Vec<u32>,
    mapped: Vec<Option<Point>>,
    affected: Vec<bool>,
}

impl Alignment {
    fn compare(
        bytes: &[u8],
        previous_roots: &[Point],
        graph: &Graph,
        roots: &[Point],
        inputs: &[Vec<(Point, Use<'_>)>],
        sites: &[Option<&Apply>],
    ) -> Option<Self> {
        let mut input = Reader(bytes);
        let n = input.take::<usize>()?;
        if n != *previous_roots.last()? {
            return None;
        }
        let mut map = Self {
            offsets: vec![0; n],
            mapped: vec![None; n],
            affected: vec![true; graph.points],
        };
        for (a, b) in previous_roots.windows(2).zip(roots.windows(2)) {
            for (p, q) in (a[0]..a[1]).zip(b[0]..b[1]) {
                map.mapped[p] = Some(q);
                map.affected[q] = false;
            }
        }
        // A new object without a counterpart is dirty. Compare only
        // object points rather than searching both maps at every point.
        for &q in graph.objects.keys() {
            map.affected[q] = true;
        }
        for _ in 0..input.take::<usize>()? {
            let p = input.take::<Point>()?;
            map.offsets[p] = u32::try_from(bytes.len() - input.0.len()).ok()?;
            let object = input.take::<Object>()?;
            if let Some(q) = map.mapped[p] {
                map.affected[q] = !map.object(&object, graph.objects.get(&q));
            }
        }
        // Names and descent matrices are always read from the current graph.
        let mut seen = vec![false; n];
        for _ in 0..input.take::<usize>()? {
            let site = input.take::<Apply>()?;
            if std::mem::replace(&mut seen[site.result], true) {
                return None;
            }
            if let Some(q) = map.mapped[site.result] {
                map.affected[q] |= !sites[q].is_some_and(|b| {
                    map.mapped[site.target] == Some(b.target) && map.points(&site.args, &b.args)
                });
            }
        }
        for (p, &dest) in map.mapped.iter().enumerate() {
            if let Some(q) = dest {
                map.affected[q] |= !seen[p] && sites[q].is_some();
            }
        }
        map.mark_inputs(&mut input, inputs)?;
        Some(map)
    }

    fn points(&self, before: &[Point], after: &[Point]) -> bool {
        before.len() == after.len()
            && before
                .iter()
                .zip(after)
                .all(|(&p, &q)| self.mapped[p] == Some(q))
    }

    fn object(&self, before: &Object, after: Option<&Object>) -> bool {
        match (before, after) {
            (Object::Sign, Some(Object::Sign)) => true,
            (
                Object::Function {
                    params: a,
                    result: x,
                    ..
                },
                Some(Object::Function {
                    params: b,
                    result: y,
                    ..
                }),
            ) => self.mapped[*x] == Some(*y) && self.points(a, b),
            (Object::Record(a), Some(Object::Record(b))) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|((k, &p), (l, &q))| k == l && self.mapped[p] == Some(q))
            }
            _ => false,
        }
    }

    // Visit old inputs in the order used by solve_with. A different order
    // can only cause extra invalidation. Counts catch new and lost links.
    fn mark_inputs(
        &mut self,
        input: &mut Reader<'_>,
        inputs: &[Vec<(Point, Use<'_>)>],
    ) -> Option<()> {
        let mut seen = vec![0; inputs.len()];
        let mut visit = |source: Point, dest: Point, key: Option<&str>| {
            let Some(q) = self.mapped[dest] else { return };
            let next = inputs[q].get(seen[q]);
            seen[q] += 1;
            self.affected[q] |= !next.is_some_and(|&(from, usage)| {
                self.mapped[source] == Some(from)
                    && match usage {
                        Use::Forward(_) => key.is_none(),
                        Use::Project(k, _) => key == Some(k),
                        _ => false,
                    }
            });
        };
        for _ in 0..input.take::<usize>()? {
            let (p, q) = input.take()?;
            visit(p, q, None);
        }
        for _ in 0..input.take::<usize>()? {
            let (p, k, q) = input.take()?;
            visit(p, q, Some(k));
        }
        for (q, n) in seen.into_iter().enumerate() {
            self.affected[q] |= n != inputs[q].len();
        }
        Some(())
    }
}

// Compact adjacency lists. Index zero terminates a list. All indices are
// checked before narrowing, including when there are more links than points.
pub(super) struct Links {
    head: Vec<u32>,
    entries: Vec<(u32, u32)>,
}

impl Links {
    fn new(n: usize) -> Self {
        Self {
            head: vec![0; n],
            entries: Vec::with_capacity(n),
        }
    }

    fn add(&mut self, from: Point, to: Point) -> Option<()> {
        self.entries.push((to as u32, self.head[from]));
        self.head[from] = u32::try_from(self.entries.len()).ok()?;
        Some(())
    }

    pub(super) fn from(&self, point: Point) -> impl Iterator<Item = Point> + '_ {
        let mut i = self.head[point];
        std::iter::from_fn(move || {
            let &(p, next) = self.entries.get(i.checked_sub(1)? as usize)?;
            i = next;
            Some(p as Point)
        })
    }
}

struct Changeset<'a> {
    sites: &'a [Option<&'a Apply>],
    affected: Vec<bool>,
    dependencies: Links,
    pending: Vec<&'a Apply>,
}

impl<'a> Changeset<'a> {
    // A new write can reach a previously unaffected part of the graph.
    // Subscribe each newly affected site once, even through recursive calls.
    fn expand(&mut self, mut todo: Vec<Point>) {
        while let Some(p) = todo.pop() {
            if let Some(site) = self.sites[p] {
                self.pending.push(site);
            }
            for q in self.dependencies.from(p) {
                if !std::mem::replace(&mut self.affected[q], true) {
                    todo.push(q);
                }
            }
        }
    }

    fn prepare(
        graph: &Graph,
        old: (&History, &[u8]),
        roots: &[Point],
        inputs: &[Vec<(Point, Use<'_>)>],
        sites: &'a [Option<&'a Apply>],
    ) -> Option<(Self, Trace)> {
        let (old, bytes) = old;
        let Alignment {
            mapped,
            mut affected,
            offsets,
        } = Alignment::compare(bytes, &old.roots, graph, roots, inputs, sites)?;

        // On wholesale replacement, avoid even building the reverse index.
        // Count direct changes only: one shared callback can reach most
        // applications without invalidating most of their input structure.
        let changed = graph.sites.iter().filter(|s| affected[s.result]).count();
        if changed >= graph.sites.len() - graph.sites.len() / 4 {
            return None;
        }

        // A lost static link changes its destination's shape. Thus current
        // static links suffice for closing over the remaining old solution.
        let mut deps = Links::new(graph.points);
        for &(x, y) in &graph.links {
            deps.add(x, y)?;
        }
        for &(x, _, y) in &graph.projections {
            deps.add(x, y)?;
        }
        for site in &graph.sites {
            deps.add(site.target, site.result)?;
        }

        let mut prior = Trace {
            calls: Vec::with_capacity(old.trace.calls.len()),
            fields: Vec::with_capacity(old.trace.fields.len()),
        };
        for &(field, out) in &old.trace.fields {
            if let Some(y) = mapped[out as usize] {
                if let Some(x) = mapped[field as usize] {
                    deps.add(x, y)?;
                    prior.project(x, y);
                } else {
                    affected[y] = true;
                }
            }
        }
        for call in &old.trace.calls {
            let result = mapped[call.out as usize];
            let target = mapped[call.tag as usize];
            let Some((out, tag)) = result
                .zip(target)
                .filter(|&(p, q)| !affected[p] && !affected[q])
            else {
                // Even a deleted call whose value was unused may have put a
                // callback into a surviving formal. Withdraw those writes.
                if let Some(y) = result {
                    affected[y] = true;
                }
                if !call.branch
                    && let Object::Function { params, .. } =
                        Reader(&bytes[offsets[call.tag as usize] as usize..]).take::<Object>()?
                {
                    for p in params {
                        if let Some(y) = mapped[p] {
                            affected[y] = true;
                        }
                    }
                }
                continue;
            };
            let site = sites[out]?;
            prior.call(out, tag, call.branch);
            deps.add(tag, out)?;
            match graph.objects.get(&tag)? {
                Object::Function { params, result, .. } => {
                    if !call.branch {
                        for (&arg, &param) in site.args.iter().zip(params) {
                            deps.add(arg, param)?;
                            // The unique result point doubles as the node
                            // controlling whether this call writes at all.
                            deps.add(out, param)?;
                        }
                    }
                    deps.add(*result, out)?;
                }
                Object::Sign if !call.branch => {
                    for &branch in site.args.iter().skip(1).take(2) {
                        deps.add(branch, out)?;
                    }
                }
                _ => {}
            }
        }
        let todo = (0..graph.points).filter(|&p| affected[p]).collect();
        let mut changes = Self {
            sites,
            affected,
            dependencies: deps,
            pending: Vec::new(),
        };
        changes.expand(todo);
        Some((changes, prior))
    }
}

impl Graph {
    fn by_result(&self) -> Option<Vec<Option<&Apply>>> {
        let mut sites = vec![None; self.points];
        for site in &self.sites {
            if sites[site.result].replace(site).is_some() {
                return None;
            }
        }
        Some(sites)
    }

    fn resume(
        &self,
        inputs: &[Vec<(Point, Use<'_>)>],
        old: (&History, &[u8]),
        roots: &[Point],
        edges: &mut BTreeSet<Edge>,
    ) -> Option<Trace> {
        let by_result = self.by_result()?;
        let sites = &by_result;
        let (mut changes, prior) = Changeset::prepare(self, old, roots, inputs, sites)?;

        // An unaffected dispatch has an old derivation independent of all
        // withdrawals. Its links remain valid even if new inputs additionally
        // reach the same site. Store them separately from the static inputs.
        let mut extra = Links::new(self.points);
        for call in &prior.calls {
            let out = call.out as Point;
            if !changes.affected[out]
                && let Object::Function { params, result, .. } = &self.objects[&(call.tag as Point)]
            {
                if !call.branch {
                    for (&arg, &param) in sites[out]?.args.iter().zip(params) {
                        extra.add(param, arg)?;
                    }
                }
                extra.add(out, *result)?;
            }
        }

        // All possible fallbacks precede the first edge insertion. Every
        // traced result has a unique site in the current graph.
        // After withdrawals, discoveries only add links. Keep the resolution
        // alive across batches so a deep callback chain never restarts it.
        let mut r = Resolution {
            trace: Some(Trace::default()),
            ..Default::default()
        };
        let mut start = 0;
        while !changes.pending.is_empty() {
            self.resolve(
                &mut r,
                inputs,
                changes.pending.drain(..),
                false,
                Some(&extra),
                |edge| {
                    edges.insert(edge);
                    false
                },
            );
            let calls = &r.trace.as_ref().unwrap().calls;
            let mut todo = Vec::new();
            for call in &calls[start..] {
                if !call.branch
                    && let Object::Function { params, .. } = &self.objects[&(call.tag as Point)]
                {
                    for &p in params
                        .iter()
                        .take(sites[call.out as Point].unwrap().args.len())
                    {
                        if !std::mem::replace(&mut changes.affected[p], true) {
                            todo.push(p);
                        }
                    }
                }
            }
            start = calls.len();
            changes.expand(todo);
        }
        let mut trace = r.trace.unwrap();
        for call in prior.calls {
            let out = call.out as Point;
            if !changes.affected[out] {
                if let Some(edge) = sites[out]
                    .unwrap()
                    .edge(&self.objects[&(call.tag as Point)], call.branch)
                {
                    edges.insert(edge);
                }
                trace.calls.push(call);
            }
        }
        trace.fields.extend(
            prior
                .fields
                .into_iter()
                .filter(|&(_, y)| !changes.affected[y as Point]),
        );
        Some(trace)
    }

    pub(super) fn update(
        &self,
        inputs: &[Vec<(Point, Use<'_>)>],
        roots: &[Point],
        old: Option<(&History, &[u8])>,
        edges: &mut BTreeSet<Edge>,
    ) -> Option<History> {
        u32::try_from(self.points).ok()?;
        let roots = roots
            .iter()
            .copied()
            .chain([self.points])
            .collect::<Box<[_]>>();
        let mut trace = if let Some(old) = old
            && let Some(trace) = self.resume(inputs, old, &roots, edges)
        {
            trace
        } else {
            let mut r = Resolution {
                trace: Some(Trace::default()),
                ..Default::default()
            };
            self.resolve(&mut r, inputs, self.sites.iter(), false, None, |edge| {
                edges.insert(edge);
                false
            });
            r.trace.unwrap()
        };
        trace.fields.sort_unstable();
        trace.fields.dedup();
        trace.fields.shrink_to_fit();
        trace.calls.shrink_to_fit();
        Some(History { roots, trace })
    }
}

#[test]
fn compare_incoming_links_after_a_definition_grows() {
    let old = Graph {
        points: 6,
        links: [(0, 1), (0, 2)].into(),
        projections: vec![(1, "f".into(), 3), (1, "f".into(), 4)],
        ..Default::default()
    };
    // Point 1 is new. The next definition has moved by one point.
    let graph = Graph {
        points: 7,
        ..Default::default()
    };
    let mut inputs = vec![vec![]; 7];
    inputs[2].push((0, Use::Forward(2)));
    // Old point 2 lost its link, point 4 changed keys and point 5 gained a link.
    inputs[4].push((2, Use::Project("f", 4)));
    inputs[5].push((2, Use::Project("g", 5)));
    inputs[6].push((0, Use::Forward(6)));
    let alignment = Alignment::compare(
        &postcard::to_allocvec(&old).unwrap(),
        &[0, 1, 6],
        &graph,
        &[0, 2, 7],
        &inputs,
        &[None; 7],
    )
    .unwrap();
    assert_eq!(
        alignment.affected,
        [false, true, false, true, false, true, true]
    );
}

#[test]
fn one_new_target_can_activate_an_entire_chain() {
    // Each newly reached function writes the next function into a formal
    // that is itself the target of the following site. No such writes are
    // present when the first site has no target.
    const N: usize = 12;
    let mut graph = Graph {
        points: 3 * N + 1,
        ..Graph::default()
    };
    for i in 1..=N {
        graph.objects.insert(
            i,
            Object::Function {
                name: Some(i.to_string()),
                params: vec![N + i],
                result: 0,
            },
        );
        graph.sites.push(Apply {
            caller: "caller".to_owned(),
            target: if i == 1 { 0 } else { N + i - 1 },
            args: vec![i % N + 1],
            result: 2 * N + i,
            pairs: Changes::new(),
            implicit: false,
        });
    }
    let inputs = vec![vec![]; graph.points];
    let old = graph
        .update(&inputs, &[0], None, &mut BTreeSet::new())
        .unwrap();
    assert!(old.trace.calls.is_empty());
    let resume = |g: &Graph, previous: &History, bytes: &[u8]| {
        let roots = Box::from([0, g.points]);
        let trace = g.resume(&inputs, (previous, bytes), &roots, &mut BTreeSet::new())?;
        Some(History { roots, trace })
    };
    let idle = postcard::to_allocvec(&graph).unwrap();
    graph.sites[0].target = 1;
    // An unreadable input must fall back before replaying any old calls.
    assert!(resume(&graph, &old, &[]).is_none());
    let fresh = graph
        .update(&inputs, &[0], Some((&old, &[])), &mut BTreeSet::new())
        .unwrap();
    assert_eq!(fresh.trace.calls.len(), N);
    let live = resume(&graph, &old, &idle).unwrap();
    let bytes = postcard::to_allocvec(&graph).unwrap();
    assert_eq!(live.trace.calls.len(), N);
    graph.sites[0].target = 0;
    assert!(
        resume(&graph, &live, &bytes)
            .unwrap()
            .trace
            .calls
            .is_empty()
    );

    // Replacing every site's arguments merits a fresh solve up front.
    for site in &mut graph.sites {
        site.args.clear();
    }
    assert!(resume(&graph, &live, &bytes).is_none());
}
