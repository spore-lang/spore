//! Size-change termination for mutually recursive calls. Rows are caller
//! parameters and columns are callee parameters. Missing pairs mean unknown.
use super::*;
mod flow;
pub use flow::CheckSession;
#[cfg(test)]
pub(super) use flow::{InputGraph, structural_inputs};
mod groups;
mod measures;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
enum Change {
    Same,
    Smaller,
}
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, serde::Serialize, serde::Deserialize,
)]
enum Parameter {
    Receiver,
    Fold,
    // The called closure itself. Never compose this with an input slot.
    Closure,
    Input(usize),
    Measure(usize),
}

type Changes = BTreeMap<(Parameter, Parameter), Change>;

#[derive(Clone)]
enum Origin {
    Value(Parameter, Change),
    Fields(Rc<FieldOrigins>),
    Children(Parameter),
    BoundMethod(Parameter, Change),
    Inductor(String),
    Hypothesis,
}

struct FieldOrigins(BTreeMap<String, Origin>);

impl Drop for FieldOrigins {
    fn drop(&mut self) {
        // A let-bound list can leave a deep chain of projections. Drain
        // only the last reference, preserving aliases in outer scopes.
        fn detach(fields: &mut FieldOrigins, pending: &mut Vec<Rc<FieldOrigins>>) {
            for value in std::mem::take(&mut fields.0).into_values() {
                if let Origin::Fields(child) = value {
                    pending.push(child);
                }
            }
        }
        let mut pending = Vec::new();
        detach(self, &mut pending);
        while let Some(mut child) = pending.pop() {
            if let Some(fields) = Rc::get_mut(&mut child) {
                detach(fields, &mut pending);
            }
        }
    }
}

#[derive(Default, Clone)]
struct Locals {
    origins: BTreeMap<String, Option<Origin>>,
    facts: measures::Facts,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
struct Edge {
    from: String,
    to: String,
    pairs: Changes,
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
    fn decreases(&self, source: usize, target: usize) -> bool {
        if source != target {
            return false;
        }
        for i in 0..source {
            match self
                .pairs
                .get(&(Parameter::Measure(i), Parameter::Measure(i)))
            {
                Some(Change::Smaller) => return true,
                None => return false,
                _ => {}
            }
        }
        false
    }
}

// Only bindings, patterns and projections can observe packed fields.
// As a whole argument a newly built record cannot contribute a size
// relation. Materializing its field map would copy an entire spine.
#[derive(Clone, Copy)]
enum Access {
    Whole,
    Fields,
}

fn origin(
    checker: &Checker,
    scope: &str,
    x: &T,
    locals: &Locals,
    access: Access,
) -> Option<Origin> {
    let trace = |t: &T, need| descend(|| origin(checker, scope, t, locals, need));
    match &**x {
        Local(n) => locals.origins.get(n)?.clone(),
        // Packing a value and projecting it again is not a decrease.
        Record(_, fields) if matches!(access, Access::Fields) => {
            let entries = fields
                .iter()
                .filter_map(|(k, v)| trace(v, Access::Fields).map(|from| (k.clone(), from)))
                .collect();
            Some(Origin::Fields(Rc::new(FieldOrigins(entries))))
        }
        Select(t, core::Projection { name: k, .. }) => match trace(t, Access::Fields)? {
            Origin::Fields(fields) => fields.0.get(k).cloned(),
            // Stored fields of an induction hypothesis are part of that result.
            // Stop at any intervening call: its output need not come from the tail.
            Origin::Hypothesis => Some(Origin::Hypothesis),
            _ => None,
        },
        Argument { value, .. } | AtLevels(value, _) | Block(value) => trace(value, access),
        Call(f, _) if let Some(Origin::Children(i)) = trace(f, Access::Whole) => {
            Some(Origin::Value(i, Change::Smaller))
        }
        // Selecting a method binds its receiver. Carry that relation
        // through aliases and implicit arguments until invocation.
        Call(f, args)
            if let [receiver] = args.as_slice()
                && let Some(q) = checker.direct_name(f)
                && checker
                    .world
                    .defs
                    .get(q)
                    .is_some_and(|d| d.item.kind == Kind::Method)
                && let Some(Origin::Value(i, c)) = trace(receiver, Access::Whole) =>
        {
            Some(Origin::BoundMethod(i, c))
        }
        Instantiate(f, _)
            if let Some(bound @ (Origin::BoundMethod(..) | Origin::Inductor(_))) =
                trace(f, Access::Whole) =>
        {
            Some(bound)
        }
        Global(..) | Specialized(..) => {
            let head = checker.whnf_in(scope, x, &Subst::new());
            let target = match &*head {
                Instantiate(f, _) => f,
                _ => &head,
            };
            let name = checker.direct_name(target)?;
            (matches!(name, "builtin.List.induct" | "builtin.Nat.induct")
                && checker.world.defs[name].trusted)
                .then(|| Origin::Inductor(name.to_owned()))
        }
        _ => None,
    }
}

// Strict positivity makes the output of a pure recursive field a direct
// subtree, e.g. a tree child or the next cleanup after an answer. Do not
// infer a decrease for a function supplied as an unrelated parameter.
fn recursive_child(c: &Checker, scope: &str, tag: &str, name: &str) -> bool {
    if c.is_cyclic_type(tag) {
        return false;
    }
    let Some(decl) = c.world.defs.get(tag) else {
        return false;
    };
    let family = if decl.item.kind == Kind::Case {
        decl.scope.as_str()
    } else {
        tag
    };
    let Some((key, _)) = c.lookup_member(&T::named(tag), name) else {
        return false;
    };
    if c.world.defs[&key].item.kind != Kind::Field {
        return false;
    }
    let Some(ty) = c.headers.get(&key).and_then(|h| h.result.as_ref()) else {
        return false;
    };
    c.whnf_in(scope, ty, &Subst::new())
        .function()
        .is_some_and(|(_, p, result)| {
            p.is_pure() && c.whnf_in(scope, result, &Subst::new()).is(family)
        })
}

fn pattern_origins(c: &Checker, scope: &str, p: &Pat, v: Option<Origin>, locals: &mut Locals) {
    match p {
        Pat::Bind(k) => {
            locals.origins.insert(k.clone(), v);
        }
        Pat::Record(tag, fields) => {
            let cyclic = c.is_cyclic_type(tag);
            for (name, p) in fields {
                let sub = match &v {
                    _ if core::is_index(name) => None,
                    Some(Origin::Fields(fields)) => fields.0.get(name).cloned(),
                    _ if cyclic => None,
                    Some(Origin::Value(i, _)) if recursive_child(c, scope, tag, name) => {
                        Some(Origin::Children(*i))
                    }
                    Some(Origin::Value(i, _)) => Some(Origin::Value(*i, Change::Smaller)),
                    _ => None,
                };
                pattern_origins(c, scope, p, sub, locals);
            }
        }
        _ => {}
    }
}

// Retain only a loop that caused rejection. Exhausting the work
// budget must never provide a counterexample for the proof reader.
#[cfg(test)]
#[derive(Default)]
pub(super) struct RejectedLoops(std::cell::RefCell<Vec<Edge>>);

#[derive(Clone, Default, PartialEq, Eq, Debug, serde::Serialize)]
struct Calls {
    edges: BTreeSet<Edge>,
    owners: BTreeMap<String, String>,
    partial: BTreeSet<String>,
    unsafe_owner: Option<String>,
}

impl Calls {
    fn terminates(
        &self,
        c: &Checker,
        group: &[String],
        mut closed: BTreeSet<Edge>,
    ) -> Result<bool> {
        let measures = |q: &str| c.measures.get(q).map_or(0, Vec::len);
        if group.iter().any(|q| measures(q) > 0) {
            for e in &closed {
                if !e.decreases(measures(&e.from), measures(&e.to)) {
                    return Err(c.world.defs[&self.owners[&e.from]].error(
                        "invalid_decreases",
                        format!("cannot prove a strict decrease from {} to {}", e.from, e.to),
                    ));
                }
            }
            return Ok(true);
        }
        let mut work: Vec<_> = closed.iter().cloned().collect();
        while let Some(edge) = work.pop() {
            if edge.from == edge.to
                && edge.compose(&edge) == edge
                && !edge
                    .pairs
                    .iter()
                    .any(|(&(i, j), change)| i == j && *change == Change::Smaller)
            {
                #[cfg(test)]
                c.rejected_loops.0.borrow_mut().push(edge);
                return Ok(false);
            }
            if closed.len() > 4096 {
                return Ok(false);
            }
            let mut more = vec![];
            for other in &closed {
                if edge.to == other.from {
                    more.push(edge.compose(other));
                }
                if other.to == edge.from {
                    more.push(other.compose(&edge));
                }
            }
            for e in more {
                if closed.insert(e.clone()) {
                    work.push(e);
                }
            }
        }
        Ok(true)
    }
}

// Read back the unique single-input self-edge for the recursive
// list example. Run the same analysis again on the checked image.
#[cfg(test)]
pub(super) fn unary_self_edge(checker: &Checker, name: &str) -> Option<bool> {
    let calls = flow::analyze(checker, None);
    let mut edges = calls
        .edges
        .iter()
        .filter(|edge| edge.from == name && edge.to == name);
    let edge = edges.next()?;
    if edges.next().is_some() || edge.pairs.len() != 1 {
        return None;
    }
    let input = Parameter::Input(0);
    Some(*edge.pairs.get(&(input, input))? == Change::Smaller)
}

impl Checker {
    pub(super) fn analyze(&mut self, session: Option<&mut CheckSession>) -> Result<()> {
        self.check_measures()?;
        self.check_member_cycles()?;
        let calls = flow::analyze(self, session);
        if let Some(q) = &calls.unsafe_owner {
            return Err(self.world.defs[q].error(
                "unproved_precondition",
                "an axiom cannot discharge an executable safety obligation",
            ));
        }
        for group in calls.components().ordered() {
            let recursive = !group.edges.is_empty();
            let terminates = calls.terminates(self, &group.names, group.edges)?;
            let group = group.names;
            if recursive
                && !terminates
                && !group.iter().any(|q| self.world.defs.contains_key(q))
                && let Some(q) = group.iter().find(|q| !calls.partial.contains(*q))
            {
                return Err(self.world.defs[&calls.owners[q]]
                    .error("purity_mismatch", "a recursive closure requires Runtime"));
            }
            let group: BTreeSet<_> = group
                .iter()
                .filter(|n| self.world.defs.contains_key(*n))
                .cloned()
                .collect::<BTreeSet<_>>();
            if recursive {
                for q in &group {
                    if !world::callable(self.world.defs[q].item.kind) {
                        return Err(self.world.defs[q]
                            .error("cyclic_definition", "recursive initialization has no value"));
                    }
                }
            }
            let group: BTreeSet<_> = group
                .into_iter()
                .filter(|n| world::callable(self.world.defs[n].item.kind))
                .collect();
            if group.is_empty() {
                continue;
            }
            if recursive {
                let base = if terminates {
                    Purity::default()
                } else {
                    Purity::runtime()
                };
                for q in &group {
                    self.necessary.insert(q.clone(), base.clone());
                }
                let mut rounds = 0;
                loop {
                    rounds += 1;
                    let mut changed = false;
                    for q in &group {
                        let d = self.world.defs[q].clone();
                        let h = self.headers[q].clone();
                        let v = self
                            .in_scope(&d.scope, |c| c.body(q, &d, &h))
                            .map_err(|e| e.at(d.file))?;
                        if h.result.is_none()
                            && rounds > group.len() * 2 + 1
                            && !v.flow.is_subset(&self.necessary[q])
                        {
                            return Err(d.error("recursive_purity","cannot infer a stable recursive purity bound, add an explicit arrow"));
                        }
                        let required = self.necessary.get_mut(q).unwrap();
                        let before = required.clone();
                        required.merge(v.flow);
                        changed |= *required != before;
                    }
                    if !changed {
                        break;
                    }
                }
            }
            for q in &group {
                let d = self.world.defs[q].clone();
                let h = self.headers[q].clone();
                let required = self
                    .necessary
                    .remove(q)
                    .unwrap_or_else(|| self.summaries[q].clone());
                if h.result.is_some() {
                    self.check_purity(q, &required, &h.purity)?;
                } else if self.summaries[q] != required {
                    self.inferred
                        .insert(q.clone(), (h.generics.clone(), required.clone()));
                    self.recheck = true;
                    let def = self.report.image.definitions.get_mut(q).unwrap();
                    let (_, _, out) = def.ty.function().unwrap();
                    def.ty = T::from(Pi(h.params.clone(), required.clone(), out.clone()))
                        .abstract_over(&h.generics);
                    if !self.local_scope(&d.scope) {
                        self.report
                            .signatures
                            .insert(q.clone(), self.report.image.definitions[q].ty.clone());
                    }
                }
                self.summaries.insert(q.clone(), required);
            }
        }
        Ok(())
    }
}

impl Checker {
    /// A property may call an inherited method which, through its receiver,
    /// reads the very field specialized by that property. Resolve each such
    /// read at the complete receiver before accepting the definition.
    fn check_member_cycles(&self) -> Result<()> {
        for (q, d) in &self.world.defs {
            if d.trusted || !matches!(d.item.kind, Kind::AsType | Kind::AsFn | Kind::Property) {
                continue;
            }
            let view = T::named(&d.scope);
            let mut seen = BTreeSet::new();
            let mut pending = vec![q.clone()];
            while let Some(name) = pending.pop() {
                if !seen.insert(name.clone()) {
                    continue;
                }
                let Some(body) = self.report.image.definitions.get(&name) else {
                    continue;
                };
                let mut references = vec![];
                self.member_dependencies(&view, &body.body, &mut references);
                for n in references {
                    if &n == q {
                        return Err(d.error(
                            "recursive_member",
                            format!("'{q}' depends on itself through its receiver"),
                        ));
                    }
                    pending.push(n);
                }
            }
        }
        Ok(())
    }
    fn member_dependencies(&self, view: &T, t: &T, refs: &mut Vec<String>) {
        match &**t {
            Global(q, _) => refs.push(q.clone()),
            Specialized(q, _, body) => {
                refs.push(q.clone());
                self.member_dependencies(view, body, refs);
            }
            Select(x, core::Projection { name: n, .. }) if matches!(&**x,Local(k) if k.ends_with("#self")) => {
                if let Some((q, _)) = self.lookup_member(view, n) {
                    refs.push(q);
                }
            }
            _ => {
                t.for_each_child(|child| self.member_dependencies(view, child, refs));
            }
        }
    }
}
