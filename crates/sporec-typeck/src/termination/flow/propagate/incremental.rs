//! Reuse only the global propagation of a successful check. A changed
//! application can both withdraw old writes and introduce new ones. First
//! invalidate the old consequences, then grow the new least solution.
//! Recursive scopes and safety checks always use the ordinary solver.
use super::*;

pub(in super::super) struct History {
    shape: Shape,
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

// Definition ordinal and local offset identify corresponding points even
// when an earlier definition changes size. Correspondence alone never
// proves equality. Compare the complete incoming constraints at each point.
struct Shape {
    roots: Vec<Point>,
    offsets: Vec<u32>,
    bytes: Vec<u8>,
}

type Coord = (usize, usize);

#[derive(serde::Serialize)]
enum Value<'a> {
    Plain,
    Function(Coord),
    Record(&'a [(&'a str, Coord)]),
    Sign,
}

impl Shape {
    fn data(&self, p: Point) -> &[u8] {
        &self.bytes[self.offsets[p] as usize..self.offsets[p + 1] as usize]
    }

    fn capture(
        graph: &Graph,
        roots: &[Point],
        inputs: &[Vec<(Point, Use<'_>)>],
        sites: &[Option<&Apply>],
    ) -> Option<Self> {
        let mut roots = roots.to_vec();
        roots.push(graph.points);
        let mut coords = Vec::with_capacity(graph.points);
        for (i, r) in roots.windows(2).enumerate() {
            coords.extend((r[0]..r[1]).enumerate().map(|(j, _)| (i, j)));
        }
        let mut offsets = Vec::with_capacity(graph.points + 1);
        let mut bytes = Vec::with_capacity(graph.points.saturating_mul(8));
        let mut objects = graph.objects.iter().peekable();
        let (mut params, mut fields, mut incoming, mut args) = (vec![], vec![], vec![], vec![]);
        for p in 0..graph.points {
            offsets.push(u32::try_from(bytes.len()).ok()?);
            params.clear();
            let value = match objects.next_if(|entry| *entry.0 == p).map(|(_, o)| o) {
                Some(Object::Function {
                    params: ps, result, ..
                }) => {
                    params.extend(ps.iter().map(|&q| coords[q]));
                    Value::Function(coords[*result])
                }
                Some(Object::Record(fs)) => {
                    fields.clear();
                    fields.extend(fs.iter().map(|(k, &q)| (k.as_str(), coords[q])));
                    Value::Record(&fields)
                }
                Some(Object::Sign) => Value::Sign,
                None => Value::Plain,
            };
            incoming.clear();
            for &(source, usage) in &inputs[p] {
                let field = match usage {
                    Use::Forward(_) => None,
                    Use::Project(key, _) => Some(key),
                    _ => return None,
                };
                incoming.push((coords[source], field));
            }
            // Names and descent matrices only affect the edge, which is
            // rebuilt from the current graph even when replaying a call.
            let application = if let Some(site) = sites[p] {
                args.clear();
                args.extend(site.args.iter().map(|&q| coords[q]));
                Some((coords[site.target], &args))
            } else {
                None
            };
            // Keep the formals first so we can withdraw writes even after
            // the old function and its application have both disappeared.
            bytes = postcard::to_extend(&(&params, value, &incoming, application), bytes).ok()?;
        }
        offsets.push(u32::try_from(bytes.len()).ok()?);
        bytes.shrink_to_fit();
        Some(Self {
            roots,
            offsets,
            bytes,
        })
    }

    fn params(&self, tag: Point) -> Option<impl Iterator<Item = Point> + '_> {
        let (params, _) = postcard::take_from_bytes::<Vec<Coord>>(self.data(tag)).ok()?;
        Some(params.into_iter().map(|(i, k)| self.roots[i] + k))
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
        old: &History,
        shape: &Shape,
        sites: &'a [Option<&'a Apply>],
    ) -> Option<(Self, Trace)> {
        let mut mapped = vec![None; old.shape.offsets.len() - 1];
        let mut affected = vec![true; graph.points];
        for (before, now) in old.shape.roots.windows(2).zip(shape.roots.windows(2)) {
            for (p, q) in (before[0]..before[1]).zip(now[0]..now[1]) {
                mapped[p] = Some(q);
                affected[q] = old.shape.data(p) != shape.data(q);
            }
        }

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
                if !call.branch {
                    for p in old.shape.params(call.tag as Point)? {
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
    fn resume(
        &self,
        inputs: &[Vec<(Point, Use<'_>)>],
        sites: &[Option<&Apply>],
        old: &History,
        shape: &Shape,
        edges: &mut BTreeSet<Edge>,
    ) -> Option<Trace> {
        let (mut changes, prior) = Changeset::prepare(self, old, shape, sites)?;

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
        old: Option<&History>,
        edges: &mut BTreeSet<Edge>,
    ) -> Option<History> {
        u32::try_from(self.points).ok()?;
        let mut sites = vec![None; self.points];
        for site in &self.sites {
            if sites[site.result].replace(site).is_some() {
                return None;
            }
        }
        let shape = Shape::capture(self, roots, inputs, &sites)?;
        let mut trace = if let Some(old) = old
            && let Some(trace) = self.resume(inputs, &sites, old, &shape, edges)
        {
            trace
        } else {
            drop(sites);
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
        Some(History { shape, trace })
    }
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
    let resume = |g: &Graph, previous: &History| {
        let mut sites = vec![None; g.points];
        for site in &g.sites {
            sites[site.result] = Some(site);
        }
        let shape = Shape::capture(g, &[0], &inputs, &sites).unwrap();
        let trace = g.resume(&inputs, &sites, previous, &shape, &mut BTreeSet::new())?;
        Some(History { shape, trace })
    };
    graph.sites[0].target = 1;
    let live = resume(&graph, &old).unwrap();
    assert_eq!(live.trace.calls.len(), N);
    graph.sites[0].target = 0;
    assert!(resume(&graph, &live).unwrap().trace.calls.is_empty());

    // Replacing every site's arguments merits a fresh solve up front.
    for site in &mut graph.sites {
        site.args.clear();
    }
    assert!(resume(&graph, &live).is_none());
}
