//! Test-only projections of the same calls the termination checker solves.
//! Keep explicit input matrices and captured callee positions separate.
use super::*;

// Keep all explicit slots of each direct call in the replayed group.
// Missing entries, including padding at smaller arities, are unknown.
type InputMatrix = Vec<Vec<Option<bool>>>;

pub(crate) struct InputGraph {
    pub(crate) width: usize,
    pub(crate) captures: Vec<Vec<Option<usize>>>,
    pub(crate) calls: BTreeSet<(usize, usize, InputMatrix)>,
    pub(crate) rejected: BTreeSet<(usize, InputMatrix)>,
}

// Record the actual diagonal of every local call, including calls
// without a descent. All expansions of one lexical site must agree.
// Use source order, not the order in which instances are expanded.
fn capture_slots(
    graph: &Graph,
    checker: &Checker,
    names: &[String],
) -> Option<Vec<Vec<Option<usize>>>> {
    let mut sites = BTreeMap::new();
    for &(node, i) in graph.local_calls.as_ref()? {
        let pairs = &graph.sites[i].pairs;
        let strict = pairs.get(&(Parameter::Closure, Parameter::Closure)) == Some(&Change::Smaller);
        if sites.insert(node, strict).is_some_and(|old| old != strict) {
            return None;
        }
    }
    let mut result = Vec::with_capacity(names.len());
    for name in names {
        let params = &checker.headers.get(name)?.params;
        let def = checker.report.image.definitions.get(name)?;
        let mut calls = vec![];
        def.body.for_each(|node| {
            if let Call(f, _) = node
                && let Local(k) = &**f
            {
                // Arguments are pushed on the front of the environment.
                calls.push(match sites.get(&std::ptr::from_ref(node)) {
                    Some(true) => params.iter().rev().position(|p| &p.key == k).map(Some),
                    Some(false) => Some(None),
                    None => None,
                });
            }
        });
        result.push(calls.into_iter().collect::<Option<_>>()?);
    }
    Some(result)
}

// A higher-order instance has a synthetic entry routine. Only the
// function linked into its entry by expand_instance stands for the
// declaration. Nested closures also have owners but different inputs.
pub(crate) fn structural_inputs(
    checker: &Checker,
    names: &[String],
    arities: &[usize],
) -> Option<InputGraph> {
    let width = *arities.iter().max()?;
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
        captures,
        calls,
        rejected,
    })
}
