//! Test-only projections of the same calls the termination checker solves.
//! Keep explicit input matrices and captured callee positions separate.
use super::*;

// Keep all explicit slots of each direct call in the replayed group.
// Missing entries, including padding at smaller arities, are unknown.
type InputMatrix = Vec<Vec<Option<bool>>>;

pub(crate) struct InputGraph {
    pub(crate) width: usize,
    pub(crate) captures: Vec<Vec<Option<usize>>>,
    pub(crate) cycles: Vec<ClosureCycle>,
    pub(crate) calls: BTreeSet<(usize, usize, InputMatrix)>,
    pub(crate) rejected: BTreeSet<(usize, InputMatrix)>,
}

// An SCC may include several contextual instances of the same declaration.
// Keep its own node numbers and distinguish multiple matrices per edge.
pub(crate) struct ClosureCycle {
    pub(crate) size: usize,
    pub(crate) edges: Vec<ClosureEdge>,
}

pub(crate) struct ClosureEdge {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) sources: BTreeSet<Location>,
    pub(crate) matrix: InputMatrix,
}

type Location = (usize, usize, usize); // declaration, call ordinal, parameter

#[derive(Default)]
struct Captures {
    slots: Vec<Vec<Option<usize>>>,
    by_caller: BTreeMap<String, BTreeMap<Changes, BTreeSet<Location>>>,
}

impl Captures {
    fn record(&mut self, instances: &[&Apply], location: Location) {
        for site in instances {
            self.by_caller
                .entry(site.caller.clone())
                .or_default()
                .entry(site.pairs.clone())
                .or_default()
                .insert(location);
        }
    }
}

// Match Routine::walk: a lambda contributes its body, not the types
// of its parameters. Keep every term-level site, including strict
// calls under nested abstractions.
fn body_calls(image: &core::Image, t: &T, visit: &mut impl FnMut(&core::Form)) -> Option<()> {
    descend(|| match &**t {
        Lambda(_, body) => body_calls(image, body, visit),
        // Routine::walk visits the fields and the generated case
        // indices. The tag itself is a type, not an evaluation site.
        Record(tag, fields) => {
            for (_, x) in fields {
                body_calls(image, x, visit)?;
            }
            // A generated term may have no surviving node identity.
            // Never align such a local call by ordinal alone.
            image
                .case_arguments(tag)
                .iter()
                .all(|(_, x)| {
                    !x.any(&|node| matches!(node, Call(f, _) if matches!(&**f, Local(_))))
                })
                .then_some(())
        }
        _ => {
            visit(t);
            let mut valid = Some(());
            t.for_each_child(|x| valid = valid.and_then(|()| body_calls(image, x, visit)));
            valid
        }
    })
}

// Record the actual diagonal of every local call, including calls
// without a descent. All expansions of one lexical site must agree.
// Use source order, not the order in which instances are expanded.
fn capture_slots(graph: &Graph, checker: &Checker, names: &[String]) -> Option<Captures> {
    let mut sites = BTreeMap::new();
    for &(node, i) in graph.local_calls.as_ref()? {
        let site = &graph.sites[i];
        let strict =
            site.pairs.get(&(Parameter::Closure, Parameter::Closure)) == Some(&Change::Smaller);
        let (observed, instances) = sites.entry(node).or_insert_with(|| (strict, vec![]));
        if *observed != strict {
            return None;
        }
        instances.push(site);
    }
    let mut result = Captures::default();
    for (definition, name) in names.iter().enumerate() {
        let h = checker.headers.get(name)?;
        let params = &h.params;
        let def = checker.report.image.definitions.get(name)?;
        // The graph enters the body after the function's parameter groups.
        // C(i) in k's type is not a local invocation of C in that body.
        let mut code = &def.body;
        for group in [&h.generics, params] {
            if group.is_empty() {
                continue;
            }
            let Lambda(slots, next) = &**code else {
                return None;
            };
            if slots
                .iter()
                .map(|p| &p.key)
                .ne(group.iter().map(|p| &p.key))
            {
                return None;
            }
            code = next;
        }
        let mut calls = vec![];
        body_calls(&checker.report.image, code, &mut |node| {
            if let Call(f, _) = node
                && let Local(k) = &**f
            {
                // Arguments are pushed on the front of the environment.
                let ordinal = calls.len();
                calls.push(match sites.get(&std::ptr::from_ref(node)) {
                    Some((true, instances)) => params
                        .iter()
                        .rev()
                        .chain(h.generics.iter().rev())
                        .position(|p| &p.key == k)
                        .map(|j| {
                            result.record(instances, (definition, ordinal, j));
                            Some(j)
                        }),
                    Some((false, _)) => Some(None),
                    None => None,
                });
            }
        })?;
        result.slots.push(calls.into_iter().collect::<Option<_>>()?);
    }
    Some(result)
}

// Resolution can merge applications, or split one application across
// targets. Keep all candidate sites for a caller and change matrix.
fn closure_cycles(
    graph: Graph,
    checker: &Checker,
    captures: &Captures,
    inputs: usize,
) -> Option<(Calls, Vec<ClosureCycle>)> {
    let slot = |p| match p {
        Parameter::Input(i) if i < inputs => Some(i),
        Parameter::Closure => Some(inputs),
        _ => None,
    };
    let supported: BTreeSet<_> = graph
        .objects
        .values()
        .filter_map(|object| match object {
            Object::Function {
                name: Some(q),
                params,
                ..
            } if (1..=inputs).contains(&params.len()) => Some(q.clone()),
            _ => None,
        })
        .collect();
    let solved = graph.solve(checker);
    let mut cycles = vec![];
    for group in solved.components().ordered() {
        if !group.edges.iter().any(|e| {
            captures.by_caller.contains_key(&e.from)
                && e.pairs
                    .contains_key(&(Parameter::Closure, Parameter::Closure))
        }) {
            continue;
        }
        // Keep the complete parameter prefix, padding shorter closures
        // with unknown cells. Never truncate an unsupported row.
        if !group.names.iter().all(|q| supported.contains(q)) {
            return None;
        }
        let mut edges = vec![];
        for edge in group.edges {
            let sources = captures.by_caller.get(&edge.from)?.get(&edge.pairs)?;
            edges.push(ClosureEdge {
                from: group.names.binary_search(&edge.from).ok()?,
                to: group.names.binary_search(&edge.to).ok()?,
                sources: sources.clone(),
                matrix: cells(inputs + 1, &edge.pairs, |a, b| Some((slot(a)?, slot(b)?)))?,
            });
        }
        cycles.push(ClosureCycle {
            size: group.names.len(),
            edges,
        });
    }
    Some((solved, cycles))
}

fn cells(
    width: usize,
    pairs: &Changes,
    indices: impl Fn(Parameter, Parameter) -> Option<(usize, usize)>,
) -> Option<InputMatrix> {
    let mut rows = vec![vec![None; width]; width];
    for (&(a, b), &c) in pairs {
        let (i, j) = indices(a, b)?;
        rows[i][j] = Some(c == Change::Smaller);
    }
    Some(rows)
}

// A higher-order instance has a synthetic entry routine. Only the
// function linked into its entry by expand_instance stands for the
// declaration. Nested closures also have owners but different inputs.
pub(crate) fn structural_inputs(
    checker: &Checker,
    names: &[String],
    arities: &[usize],
    closure_inputs: usize,
) -> Option<InputGraph> {
    (names.len() == arities.len()).then_some(())?;
    let width = arities.iter().copied().max().unwrap_or(0);
    let mut graph = prepare(checker);
    graph.local_calls = Some(vec![]);
    graph.expand(checker);
    let captures = capture_slots(&graph, checker, names)?;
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
        cells(width, &edge.pairs, |a, b| {
            let (Parameter::Input(i), Parameter::Input(j)) = (a, b) else {
                return None;
            };
            (i < *arities.get(from)? && j < *arities.get(to)?).then_some((i, j))
        })
    };
    let mut calls = BTreeSet::new();
    let (solved, cycles) = closure_cycles(graph, checker, &captures, closure_inputs)?;
    for edge in solved.edges {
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
        captures: captures.slots,
        cycles,
        calls,
        rejected,
    })
}
