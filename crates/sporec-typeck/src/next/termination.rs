//! Size-change termination for first-order recursive groups. Rows are caller
//! parameters and columns are callee parameters. Missing pairs mean unknown.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Change {
    Same,
    Smaller,
}
type Locals = BTreeMap<String, Option<(usize, Change)>>;
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    from: String,
    to: String,
    pairs: BTreeMap<(usize, usize), Change>,
}
impl Edge {
    fn compose(&self, right: &Self) -> Self {
        let mut pairs = BTreeMap::new();
        for (&(i, j), &a) in &self.pairs {
            for (&(k, l), &b) in &right.pairs {
                if j == k {
                    let change = a.max(b);
                    let entry = pairs.entry((i, l)).or_insert(change);
                    *entry = change.max(*entry);
                }
            }
        }
        Self {
            from: self.from.clone(),
            to: right.to.clone(),
            pairs,
        }
    }
    fn decreases(&self, source: &[usize], target: &[usize]) -> bool {
        if source.len() != target.len() {
            return false;
        }
        for (&x, &y) in source.iter().zip(target) {
            match self.pairs.get(&(x, y)) {
                Some(Change::Smaller) => return true,
                None => return false,
                _ => {}
            }
        }
        false
    }
}

fn origin(expr: &Expr, locals: &Locals) -> Option<(usize, Change)> {
    if let Term::Var(name) = &expr.node {
        *locals.get(name)?
    } else {
        None
    }
}
#[derive(Default)]
pub(super) struct Calls {
    edges: BTreeSet<Edge>,
}
impl Calls {
    pub fn new(program: &Program) -> Self {
        let mut calls = Self::default();
        for (name, (_, function)) in &program.functions {
            if let Some(body) = &function.body {
                let env = function
                    .params
                    .iter()
                    .enumerate()
                    .map(|(i, (n, _))| (n.clone(), Some((i, Change::Same))))
                    .collect();
                calls.collect(name, body, &env);
            }
        }
        calls
            .edges
            .retain(|e| program.functions.contains_key(&e.to));
        calls
    }
    fn collect(&mut self, caller: &str, expr: &Expr, env: &Locals) {
        let mut visit = |x: &Expr, scope: &Locals| self.collect(caller, x, scope);
        match &expr.node {
            Term::Call(f, args) => {
                for arg in args {
                    visit(arg, env);
                }
                if let Term::Var(name) = &f.node
                    && !env.contains_key(name)
                {
                    let pairs = args
                        .iter()
                        .enumerate()
                        .filter_map(|(j, a)| origin(a, env).map(|(i, c)| ((i, j), c)))
                        .collect();
                    self.edges.insert(Edge {
                        from: caller.into(),
                        to: name.clone(),
                        pairs,
                    });
                } else {
                    visit(f, env);
                }
            }
            // Passing a recursive function as a value loses its size relation.
            Term::Var(name) if !env.contains_key(name) => {
                self.edges.insert(Edge {
                    from: caller.into(),
                    to: name.clone(),
                    pairs: BTreeMap::new(),
                });
            }
            Term::Nat(Some(child)) => visit(child, env),
            Term::Let(n, x, body) => {
                visit(x, env);
                let mut scope = env.clone();
                scope.insert(n.clone(), origin(x, env));
                visit(body, &scope);
            }
            Term::Binary(_, x, y) => {
                visit(x, env);
                visit(y, env);
            }
            Term::If(test, x, y) => {
                visit(test, env);
                visit(x, env);
                visit(y, env);
            }
            Term::MatchNat {
                value,
                zero,
                previous,
                succ,
            } => {
                visit(value, env);
                visit(zero, env);
                let mut scope = env.clone();
                scope.insert(
                    previous.clone(),
                    origin(value, env).map(|(i, _)| (i, Change::Smaller)),
                );
                visit(succ, &scope);
            }
            Term::Perform(_, _, args) => {
                for arg in args {
                    visit(arg, env);
                }
            }
            Term::Lambda(names, body) => {
                let mut scope = env.clone();
                scope.extend(names.iter().map(|n| (n.clone(), None)));
                visit(body, &scope);
            }
            Term::Handle(value, h) => {
                visit(value, env);
                if let Some((name, x)) = &h.returned {
                    let mut scope = env.clone();
                    scope.insert(name.clone(), None);
                    visit(x, &scope);
                }
                for arm in &h.arms {
                    let mut scope = env.clone();
                    scope.extend(
                        arm.args
                            .iter()
                            .chain(&arm.resume)
                            .map(|n| (n.clone(), None)),
                    );
                    visit(&arm.body, &scope);
                }
            }
            _ => {}
        }
    }

    /// Find mutually reachable declarations, checking dependencies first.
    pub fn groups(&self, program: &Program) -> Vec<BTreeSet<String>> {
        let mut deps: BTreeMap<_, _> = program
            .functions
            .keys()
            .map(|n| (n.clone(), BTreeSet::from([n.clone()])))
            .collect();
        for e in &self.edges {
            deps.get_mut(&e.from).unwrap().insert(e.to.clone());
        }
        for n in program.functions.keys() {
            let successors = deps[n].clone();
            for names in deps.values_mut() {
                if names.contains(n) {
                    names.extend(successors.iter().cloned());
                }
            }
        }
        let mut pending: BTreeSet<_> = deps.keys().cloned().collect();
        let mut groups = vec![];
        while let Some(first) = pending.iter().min_by_key(|n| deps[*n].len()) {
            let group = deps[first]
                .iter()
                .filter(|name| deps[*name].contains(first))
                .cloned()
                .collect::<BTreeSet<_>>();
            pending.retain(|name| !group.contains(name));
            groups.push(group);
        }
        groups
    }
    pub fn terminates(&self, program: &Program, group: &BTreeSet<String>) -> Result<bool> {
        let mut measures = BTreeMap::new();
        for n in group {
            let (_, function) = program.functions[n];
            let mut indices = vec![];
            for name in &function.decreases {
                let Some(i) = function
                    .params
                    .iter()
                    .position(|(param, t)| param == name && t == &Ty::named("Nat"))
                else {
                    return Err(error(
                        function.span,
                        "invalid_decreases",
                        "expected a Nat parameter as a measure",
                    )
                    .at(program.functions[n].0));
                };
                indices.push(i);
            }
            measures.insert(n, indices);
        }
        let mut closed: BTreeSet<_> = self
            .edges
            .iter()
            .filter(|e| group.contains(&e.from) && group.contains(&e.to))
            .cloned()
            .collect();
        if measures.values().any(|v| !v.is_empty()) {
            for e in &closed {
                if !e.decreases(&measures[&e.from], &measures[&e.to]) {
                    let f = program.functions[&e.from].1;
                    return Err(error(
                        f.span,
                        "invalid_decreases",
                        format!("cannot prove a strict decrease from {} to {}", e.from, e.to),
                    )
                    .at(program.functions[&e.from].0));
                }
            }
            return Ok(true);
        }
        let mut work: Vec<_> = closed.iter().cloned().collect();
        while let Some(e) = work.pop() {
            if e.from == e.to
                && e.compose(&e) == e
                && !e
                    .pairs
                    .iter()
                    .any(|(&(i, j), c)| i == j && *c == Change::Smaller)
            {
                return Ok(false);
            }
            // Resource exhaustion cannot serve as a termination proof.
            if closed.len() > 4096 {
                return Ok(false);
            }
            let mut more = vec![];
            for other in &closed {
                if e.to == other.from {
                    more.push(e.compose(other));
                }
                if other.to == e.from {
                    more.push(other.compose(&e));
                }
            }
            for edge in more {
                if closed.insert(edge.clone()) {
                    work.push(edge);
                }
            }
        }
        Ok(true)
    }
}
