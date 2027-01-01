//! Read a group of pure definitions and a caller proving an Id. The
//! observers below use the real elaborator, termination graph, match
//! reducer and comparison. Agda reconstructs the derivations separately.
mod dependent;
mod local;
mod project;
pub(crate) use local::LeafChecks;
mod tests;
mod types;

use super::{
    checked_module,
    readback::{empty_type, global, list_item, recursive::function, scope},
    seq,
    source::bare,
};
use crate::{
    Checker, Env,
    core::{Form, Pat, Slot, Subst, T},
    normalize::Comparison,
    termination,
};
use num_bigint::{BigInt, Sign};
use sporec_parser::{Expr, Item, Module, Pattern, Span, Statement, Term, parse};
use std::{cell::RefCell, fmt::Write};

fn integer(i: &BigInt) -> String {
    if i.sign() == Sign::Minus {
        format!("(neg {})", -i - 1)
    } else {
        format!("(pos {i})")
    }
}

fn fin(i: usize) -> String {
    format!("{}first{}", "(more ".repeat(i), ")".repeat(i))
}

// Erase only a terminal refl, preserving every scrutinee, ordered
// pattern and guard. The image projection below independently checks
// the head, level and implicit carrier for each accepted leaf.
struct Leaf {
    span: Span,
    path: Vec<usize>,
    groups: Vec<Vec<String>>,
}

fn bindings(p: &Pattern) -> Vec<String> {
    match p {
        Pattern::Bind(n) => vec![n.clone()],
        Pattern::Tuple(ps) => ps.iter().flat_map(bindings).collect(),
        Pattern::Record(_, ps, _) => ps.iter().flat_map(|(_, p)| bindings(p)).collect(),
        Pattern::Default | Pattern::Any | Pattern::Number(_) => vec![],
    }
}

fn witnesses(
    e: &Expr,
    path: &mut Vec<usize>,
    groups: &mut Vec<Vec<String>>,
    leaves: &mut Vec<Leaf>,
) -> Option<Expr> {
    match &e.node {
        Term::Block(ss, Some(last)) => {
            let depth = path.len();
            let outer = groups.len();
            for s in ss {
                let Statement::Let { pattern, .. } = s else {
                    return None;
                };
                groups.push(bindings(&pattern.node));
                // A destructuring let enters the single arm checked by block.
                if !matches!(pattern.node, Pattern::Bind(_)) {
                    path.push(0);
                }
            }
            let value = witnesses(last, path, groups, leaves)?;
            groups.truncate(outer);
            path.truncate(depth);
            if ss.is_empty() {
                return Some(value);
            }
            Some(sporec_parser::expr(
                Term::Block(ss.clone(), Some(value)),
                e.span,
            ))
        }
        Term::Match(x, bs) => {
            let mut arms = bs.clone();
            for (i, arm) in arms.iter_mut().enumerate() {
                path.push(i);
                let outer = groups.len();
                groups.push(bindings(&arm.pattern));
                if let Some(guard) = &arm.guard {
                    groups.push(bindings(&guard.pattern));
                }
                arm.body = witnesses(&arm.body, path, groups, leaves)?;
                groups.truncate(outer);
                path.pop();
            }
            Some(sporec_parser::expr(Term::Match(x.clone(), arms), e.span))
        }
        Term::Apply(f, xs) if bare(f)? == "refl" => {
            let [x] = xs.as_slice() else { return None };
            leaves.push(Leaf {
                span: e.span,
                path: path.clone(),
                groups: groups.clone(),
            });
            Some(x.clone())
        }
        _ => None,
    }
}

fn checked_witness(body: &T, ty: &T) -> Option<T> {
    match &**body.unblock() {
        Form::Let(k, x, b) => Some(Form::Let(k.clone(), x.clone(), checked_witness(b, ty)?).into()),
        Form::Match(x, bs) => {
            let mut arms = bs.clone();
            for (_, b) in &mut arms {
                *b = checked_witness(b, ty)?;
            }
            Some(Form::Match(x.clone(), arms).into())
        }
        Form::Call(f, args) => {
            let [z] = args.as_slice() else { return None };
            let ("builtin.refl", [_], [u]) = global(f, 0)? else {
                return None;
            };
            (u == ty).then(|| z.clone())
        }
        _ => None,
    }
}

struct Source {
    terms: [Expr; 3],
    leaves: Vec<Leaf>,
    dependent: bool,
}

fn syntax(caller: &Item) -> Option<Source> {
    let Term::Operator(op, ends) = &caller.annotation.as_ref()?.node else {
        return None;
    };
    let [left, right] = ends.as_slice() else {
        return None;
    };
    let body = caller.body.as_ref()?;
    let Term::Block(ss, Some(proof)) = &body.node else {
        return None;
    };
    (op == "~=").then_some(())?;
    let mut leaves = vec![];
    let witness = witnesses(
        body,
        &mut vec![],
        &mut vec![caller.params.iter().map(|p| p.name.node.clone()).collect()],
        &mut leaves,
    )?;
    Some(Source {
        terms: [left.clone(), right.clone(), witness],
        leaves,
        dependent: !ss.is_empty() || matches!(proof.node, Term::Match(..)),
    })
}

struct Endpoints {
    checker: Checker,
    slots: Vec<Slot>,
    ty: T,
    terms: [T; 3],
}

fn accepted(c: Checker, name: &str) -> Option<Endpoints> {
    let (slots, body, goal) = function(c.report.image.definitions.get(name)?)?;
    let [ty, x, y] = goal.args() else { return None };
    goal.is("builtin.Id").then_some(())?;
    let z = checked_witness(body, ty)?;
    Some(Endpoints {
        slots: slots.to_vec(),
        ty: ty.clone(),
        terms: [x.clone(), y.clone(), z],
        checker: c,
    })
}

// A rejected witness has no checked declaration. Elaborate the same
// three expressions as ordinary bodies in copies of its telescope,
// then rename their fresh keys into the first telescope for comparison.
fn rejected(module: &Module, ends: &[Expr; 3]) -> Option<Endpoints> {
    let mut isolated = module.clone();
    let caller = isolated.items.pop()?;
    for (i, term) in ends.iter().enumerate() {
        let mut item = caller.clone();
        if i != 0 {
            item.name.node = format!("{}Endpoint{i}", caller.name.node)
        }
        item.annotation = None;
        item.body = Some(sporec_parser::expr(
            Term::Block(vec![], Some(term.clone())),
            term.span,
        ));
        isolated.items.push(item);
    }
    let c = checked_module(&isolated).ok()?;
    let read = |item: &Item| {
        function(
            c.report
                .image
                .definitions
                .get(&format!("#root.{}", item.name.node))?,
        )
    };
    let group = isolated.items.last_chunk::<3>()?;
    let (slots, _, ty) = read(&group[0])?;
    let mut terms = vec![];
    for item in group {
        let (actual, term, a) = read(item)?;
        (actual.len() == slots.len() && ty == a).then_some(())?;
        let mut rename = Subst::new();
        for (from, to) in actual.iter().zip(slots) {
            (from.ty == to.ty).then_some(())?;
            rename.insert(from.key.clone(), to.term());
        }
        terms.push(term.sub(&rename));
    }
    Some(Endpoints {
        slots: slots.to_vec(),
        ty: ty.clone(),
        terms: terms.try_into().ok()?,
        checker: c,
    })
}

fn matrix(rows: &[Vec<Option<bool>>]) -> String {
    fn row(parts: impl DoubleEndedIterator<Item = String>) -> String {
        parts
            .rev()
            .fold("end-row".into(), |tail, x| format!("(cell {x} {tail})"))
    }
    row(rows.iter().map(|xs| {
        row(xs.iter().map(|x| match x {
            None => "unknown".into(),
            Some(false) => "weak".into(),
            Some(true) => "strong".into(),
        }))
    }))
}

// Both tables retain empty cells as well as distinct edges with
// the same endpoints. Declaration indices and SCC indices are local
// to their own tables.
fn table(
    out: &mut String,
    name: &str,
    count: usize,
    entry: &str,
    edges: impl Fn(usize, usize) -> Option<String>,
) -> Option<()> {
    writeln!(out, "  {name} : Fin {count} → Fin {count} → List {entry}").ok()?;
    for i in 0..count {
        for j in 0..count {
            writeln!(out, "  {name} {} {} = {}", fin(i), fin(j), edges(i, j)?).ok()?;
        }
    }
    Some(())
}

struct Group {
    out: String,
    names: Vec<String>,
    schema: types::Types,
    graph: termination::InputGraph,
}

fn program(declarations: &[Item], c: &Checker, index: usize) -> Option<Group> {
    let (data, defs) = declarations.split_at(
        declarations
            .iter()
            .take_while(|d| d.kind == sporec_parser::Kind::Type)
            .count(),
    );
    if defs.is_empty() || !defs.iter().all(project::plain_fn) {
        return None;
    }
    let schema = types::Types::read(data, c)?;
    let names: Vec<_> = defs
        .iter()
        .map(|f| format!("#root.{}", f.name.node))
        .collect();
    let mut out = format!(
        "\nmodule Example{index} where\n  open Program {}\n\n  group : Program\n",
        defs.len()
    );
    for (i, (def, q)) in defs.iter().zip(&names).enumerate() {
        let body = project::definition(&schema, &names, def, c.report.image.definitions.get(q)?)?;
        writeln!(out, "  group {} = {body}", fin(i)).ok()?;
    }
    let arities: Vec<_> = defs.iter().map(|f| f.params.len()).collect();
    let graph = termination::structural_inputs(c, &names, &arities)?;
    out.push('\n');
    table(
        &mut out,
        "calls",
        names.len(),
        &format!("(Matrix {})", graph.width),
        |i, j| {
            seq(graph
                .calls
                .iter()
                .filter(|(a, b, _)| (*a, *b) == (i, j))
                .map(|(_, _, rows)| Some(matrix(rows))))
        },
    )?;
    writeln!(
        out,
        "  edges = table-for group calls
  module Captures = Inspect group edges tt
  stored : Fin {} → List (Choice ℕ)",
        names.len()
    )
    .ok()?;
    for (i, sites) in graph.captures.iter().enumerate() {
        let cells = seq(sites
            .iter()
            .map(|slot| Some(slot.map_or_else(|| "miss".to_owned(), |j| format!("(hit {j})")))))?;
        writeln!(out, "  stored {} = {cells}", fin(i)).ok()?;
    }
    writeln!(out, "  captured : ∀ f → Captures.report f ≡ stored f").ok()?;
    for i in 0..names.len() {
        writeln!(out, "  captured {} = refl", fin(i)).ok()?;
    }
    writeln!(out, "  strictCalls = Captures.certify stored captured").ok()?;
    for (k, cycle) in graph.cycles.iter().enumerate() {
        table(
            &mut out,
            &format!("closures{k}"),
            cycle.size,
            "Captures.Edge",
            |i, j| {
                seq(cycle
                    .edges
                    .iter()
                    .filter(|e| (e.from, e.to) == (i, j))
                    .map(|e| {
                        let mut sources = e.sources.iter().map(|&(owner, i, j)| {
                            let f = fin(owner);
                            format!("(Captures.source {f} (strictCalls {f} {i} {j} refl) refl)")
                        });
                        let first = sources.next()?;
                        let rest = seq(sources.map(Some))?;
                        Some(format!(
                            "(Captures.edge {} {first} {rest})",
                            matrix(&e.matrix)
                        ))
                    }))
            },
        )?;
        writeln!(out, "  module Cycle{k} = Captures.Cycle closures{k}").ok()?;
        writeln!(out, "  decreasing{k} = Cycle{k}.well-founded tt").ok()?;
    }
    Some(Group {
        out,
        names,
        schema,
        graph,
    })
}

// A failed check normally returns no image. Retain the very same
// state at the failing termination pass, and require the same diagnostic
// from the public check. Never run or register a rejected definition.
fn stalled(text: &str, index: usize) -> Option<String> {
    let module = parse(text).ok()?;
    let error = checked_module(&module).err()?;
    let mut checker = Checker {
        world: crate::World::package(std::slice::from_ref(&module), &["input".into()]).ok()?,
        ..Default::default()
    };
    let rejected = checker.finish(None).err()?;
    (error.code == "purity_mismatch"
        && rejected.code == error.code
        && rejected.span == error.span
        && rejected.message == error.message)
        .then_some(())?;
    let Group {
        mut out,
        names,
        graph,
        ..
    } = program(&module.items, &checker, index)?;
    let def = module.items.iter().find(|d| d.name.span == error.span)?;
    let name = format!("#root.{}", def.name.node);
    let index = names.iter().position(|q| *q == name)?;
    let (_, bad) = graph.rejected.iter().find(|(i, _)| *i == index)?;
    writeln!(
        out,
        "  module Refusal = Loop group edges {}
  typedBodies = Refusal.bodies tt
  impossibleClosure = Refusal.refute {} tt",
        fin(index),
        matrix(bad)
    )
    .ok()?;
    // A direct self-edge with no strict cells admits a constant
    // assignment. Other bad summaries need not be repeatable as calls.
    if graph.calls.iter().any(|(i, j, rows)| {
        *i == index && *j == index && rows.iter().flatten().all(|x| *x != Some(true))
    }) {
        writeln!(
            out,
            "  impossibleOrder = Refusal.fails tt
  stalledCall = Refusal.stalled tt"
        )
        .ok()?;
    }
    Some(out)
}

// Expose exactly the arm named by the diagnostic, including every
// enclosing match. The generated proof constructs the same path from
// the unmodified syntax. An ordered run might never enter that arm.
fn expose(body: &T, path: &[usize]) -> Option<(T, String)> {
    let Some((&i, rest)) = path.split_first() else {
        return Some((body.clone(), "Cases.original".into()));
    };
    if let Form::Let(k, x, b) = &**body {
        let (new, inner) = expose(b, path)?;
        return Some((
            Form::Let(k.clone(), x.clone(), new).into(),
            format!("(Cases.local {inner})"),
        ));
    }
    let Form::Match(x, arms) = &**body else {
        return None;
    };
    let (head, b) = arms.get(i)?;
    let (new, inner) = expose(b, rest)?;
    let mut rows = vec![];
    if crate::patterns::wildcard(&head.pattern) {
        rows.extend(
            arms[..i]
                .iter()
                .filter(|(h, _)| {
                    h.guards.is_empty() && matches!(h.pattern, Pat::Integer(_) | Pat::Bool(_))
                })
                .cloned(),
        );
    }
    rows.push((head.clone(), new));
    rows.extend_from_slice(arms);
    let path = format!(
        "(Cases.nested {}(Cases.this {inner}){})",
        "(Cases.later ".repeat(i),
        ")".repeat(i)
    );
    Some((Form::Match(x.clone(), rows).into(), path))
}

#[derive(Clone, Copy, PartialEq)]
enum Expect {
    Convert,
    Forward,
    Mismatch,
    Blocked,
    PointwiseOnly,
    BlockedArm,
    Stalled,
}

enum Obligation<'a> {
    Accepted,
    Counterexample(&'a [usize]),
    Pointwise,
    BlockedArm(usize),
}

fn project(text: &str, expected: Expect, index: usize) -> Option<String> {
    if expected == Expect::Stalled {
        return stalled(text, index);
    }
    let accept = matches!(expected, Expect::Convert | Expect::Forward);
    let module = parse(text).ok()?;
    let (caller, declarations) = module.items.split_last()?;
    project::plain_fn(caller).then_some(())?;
    let name = format!("#root.{}", caller.name.node);
    let raw = syntax(caller)?;
    let (checked, leaves) = local::Trace::run(&module, &raw.leaves);
    let (obs, failure) = match checked {
        Ok(c) if accept => (accepted(c, &name)?, None),
        Err(e) if !accept && e.code == "type_mismatch" && e.file.is_none_or(|f| f == 0) => {
            let i = raw
                .leaves
                .iter()
                .position(|l| l.span.start <= e.span.start && e.span.end <= l.span.end)?;
            (rejected(&module, &raw.terms)?, Some(i))
        }
        _ => return None,
    };
    let prefix = leaves.validate(failure)?;
    let c = &obs.checker;
    let Group {
        mut out,
        names,
        schema,
        graph,
    } = program(declarations, c, index)?;
    graph.rejected.is_empty().then_some(())?;
    let env = scope(c, &name, obs.slots.iter())?;
    let run = Probe {
        ends: &obs,
        env: &env,
        schema: &schema,
    };
    let (locals, domains) = project::Scope::caller(&schema, caller, &obs.slots)?;
    let types = seq(domains.into_iter().map(Some))?;
    let ty = schema.carrier(&obs.ty)?;
    writeln!(out, "\n  problem : Query\n  problem = query {types} {ty}").ok()?;
    for (expr, t) in raw.terms.iter().zip(&obs.terms) {
        writeln!(out, "    {}", locals.term(&names, expr, t)?).ok()?;
    }
    if raw.dependent || matches!(expected, Expect::Blocked | Expect::PointwiseOnly) {
        local::emit(&mut out, &schema, &raw.leaves, &prefix, failure)?;
    }
    if matches!(expected, Expect::Blocked | Expect::PointwiseOnly) {
        let rows = RefCell::default();
        let [x, _, z] = &obs.terms;
        let head = c.observe_head(&env, x, &rows)?;
        if !matches!(&*head, Form::Match(..)) || !rows.borrow().is_empty() || run.compare(x, z)? {
            return None;
        }
        writeln!(
            out,
            "  module Test = Review group edges problem\n  stuck = Test.blocked-left 4096 tt"
        )
        .ok()?;
        let path = raw.leaves.get(failure?)?.path.as_slice();
        let obligation = if expected == Expect::PointwiseOnly {
            path.is_empty().then_some(())?;
            Obligation::Pointwise
        } else {
            Obligation::Counterexample(path)
        };
        run.dependent(&mut out, obligation)?;
    } else if raw.dependent {
        let obligation = match failure {
            None => Obligation::Accepted,
            Some(i) if expected == Expect::BlockedArm => Obligation::BlockedArm(i),
            Some(i) => Obligation::Counterexample(&raw.leaves.get(i)?.path),
        };
        run.dependent(&mut out, obligation)?;
    } else {
        writeln!(out, "  module Test = Review group edges problem").ok()?;
        let fact = run.trial(&mut out, &obs.terms, 0, "Test")?;
        let [visit] = prefix.as_slice() else {
            return None;
        };
        (visit.pair == fact
            && expected != Expect::BlockedArm
            && visit
                .telescope(&raw.leaves.first()?.groups)?
                .into_iter()
                .eq(obs.slots.iter().map(|s| &s.ty)))
        .then_some(())?;
        if accept {
            if obs.slots.iter().any(|x| x.ty != T::builtin("Int")) {
                return None;
            }
            writeln!(
                out,
                "  module Verified = Kernel.Verified group edges problem evidence0 verdict0 {} refl
  module Realized = Verified.Realize tt tt tt using (goal; proof-term; proof; module Natural; module Redirect)
  actual : K.Tm _ Realized.goal
  actual = Realized.proof-term
  headProof = Test.Head.sound evidence0 verdict0",
                obs.slots.len()
            )
            .ok()?;
        } else {
            writeln!(out,"  headRefutation : ¬ Test.Head.holds\n  headRefutation h = verdict0 (Test.Head.complete evidence0 h)").ok()?;
        }
    }
    if expected == Expect::Forward {
        (names.len() == 2).then_some(())?;
        out.push_str(PAIRED);
    }
    Some(out)
}

fn compare(c: &Checker, env: &Env, a: &T, b: &T) -> Option<bool> {
    let forward = c.compare(env, a, b);
    (c.compare(env, b, a) == forward).then_some(())?;
    match forward {
        Comparison::Equal => Some(true),
        Comparison::Mismatch => Some(false),
        Comparison::Exhausted => None,
    }
}

struct Probe<'a> {
    ends: &'a Endpoints,
    env: &'a Env,
    schema: &'a types::Types,
}

impl Probe<'_> {
    fn observation(&self, t: &T) -> Option<String> {
        let selected = RefCell::new(vec![]);
        let value = self.value(t, &selected)?;
        let indices = seq(selected
            .into_inner()
            .into_iter()
            .map(|i| Some(i.to_string())))?;
        Some(format!("({indices} , {value})"))
    }

    fn value(&self, t: &T, rows: &RefCell<Vec<usize>>) -> Option<String> {
        let head = self.ends.checker.observe_head(self.env, t, rows)?;
        match &*head {
            Form::Local(k) => Some(format!(
                "(neutral {})",
                self.ends.slots.iter().position(|s| s.key == *k)?
            )),
            Form::Integer(i) => Some(format!("(lit {})", integer(i))),
            Form::Bool(b) => Some(format!("(flag {b})")),
            Form::Record(tag, fields) if tag.is("#tuple") => {
                let [(a, x), (b, y)] = fields.as_slice() else {
                    return None;
                };
                (a == "0" && b == "1").then_some(())?;
                Some(format!(
                    "(pack tuple {} {})",
                    self.value(x, rows)?,
                    self.value(y, rows)?
                ))
            }
            _ if empty_type(&head).is_some() => Some("none".to_owned()),
            _ => {
                if let Some((_, x, xs)) = list_item(&head) {
                    return Some(format!(
                        "(pack item {} {})",
                        self.value(x, rows)?,
                        self.value(xs, rows)?
                    ));
                }
                let Form::Record(tag, fields) = &*head else {
                    return None;
                };
                let ct = self.schema.record(tag)?;
                (fields.len() == ct.fields.len()).then_some(())?;
                let parts = fields
                    .iter()
                    .zip(ct.fields)
                    .map(|((k, x), label)| {
                        (k == label).then_some(())?;
                        self.value(x, rows)
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(ct.data(&parts))
            }
        }
    }

    fn compare(&self, a: &T, b: &T) -> Option<bool> {
        compare(&self.ends.checker, self.env, a, b)
    }

    fn trial(
        &self,
        out: &mut String,
        terms: &[T; 3],
        i: usize,
        scope: &str,
    ) -> Option<(bool, bool)> {
        let [x, y, z] = terms;
        let xy = self.compare(x, y)?;
        let xz = self.compare(x, z)?;
        let yz = self.compare(y, z)?;
        let proof = if xz && yz { "accept" } else { "reject" };
        let (l, r, w) = (
            self.observation(x)?,
            self.observation(y)?,
            self.observation(z)?,
        );
        writeln!(
            out,
            "  evidence{i} = {scope}.verify 4096 tt
  observed{i} : {scope}.report evidence{i} ≡ ({l} , {r} , {w} , {xy} , {xz} , {yz})
  observed{i} = refl
  verdict{i} = {scope}.{proof} evidence{i} refl"
        )
        .ok()?;
        Some((xz, yz))
    }

    // These closed probes exercise the real reducer. They cannot
    // establish a universal result: that requires Cases.verify.
    fn dependent(&self, out: &mut String, obligation: Obligation<'_>) -> Option<()> {
        let mut observed = self.ends.terms.clone();
        let selected = match obligation {
            Obligation::Counterexample(path) => path,
            Obligation::Accepted | Obligation::Pointwise | Obligation::BlockedArm(_) => &[],
        };
        let (witness, path) = expose(&observed[2], selected)?;
        observed[2] = witness;
        writeln!(out, "  module Motive = Cases.Branch {path}").ok()?;
        for i in 0..4 {
            let mut sub = Subst::new();
            let args = seq(self.ends.slots.iter().enumerate().map(|(j, s)| {
                let x = self.example(&s.ty, i, j)?;
                let literal = self.value(&x, &RefCell::default())?;
                sub.insert(s.key.clone(), x);
                Some(literal)
            }))?;
            let scope = format!("Test{i}");
            writeln!(
                out,
                "  module {scope} = Motive.Sample {args}\n  arguments{i} = {scope}.assigned tt"
            )
            .ok()?;
            let terms = observed.each_ref().map(|t| t.sub(&sub));
            if self.trial(out, &terms, i, &scope)? != (true, true)
                && !matches!(obligation, Obligation::Counterexample(_))
            {
                return None;
            }
        }
        if matches!(obligation, Obligation::Counterexample(_)) {
            // Even if every concrete probe agreed, require Agda to
            // construct a well-typed input that refutes this exact arm.
            writeln!(
                out,
                "  counter = Motive.find Cases.bound 4096 tt
  rejectedInput = Motive.Counterexample.input-values counter
  refused : ∀ d → ¬ Cases.Proof d
  refused d = Motive.refute (Motive.Counterexample.invalid counter)"
            )
            .ok()?;
        } else {
            writeln!(
                out,
                "  symbolic = Cases.verify Cases.bound 4096 tt
  module General = Cases.Sound symbolic using (all-inputs; related; branch-body; head-result; pointwise)"
            )
            .ok()?;
            if matches!(obligation, Obligation::Pointwise) {
                // A neutral comparison may be blocked at the first test
                // even though every assignment has convertible results.
                writeln!(
                    out,
                    "  instantiated : Test.Pointwise
  instantiated = General.pointwise tt
  noReflection : ¬ (Test.Pointwise → Test.Claim)
  noReflection reflect = stuck (reflect instantiated)"
                )
                .ok()?;
            } else if let Obligation::BlockedArm(i) = obligation {
                // The exposed variants all work on concrete inputs, but
                // the very leaf that raised the diagnostic is suspended.
                let at = format!("{}here{}", "(there ".repeat(i), ")".repeat(i));
                writeln!(
                    out,
                    "  blockedHere : ¬ Open.Converted
  blockedHere = Open.stuck {at} tt
  noReflection : ¬ (Cases.Proof Cases.bound → Open.Converted)
  noReflection reflect = blockedHere (reflect symbolic)"
                )
                .ok()?;
            } else {
                writeln!(
                    out,
                    "  module Family = BranchKernel group edges problem (Cases.checked symbolic 4096 tt localProof)
  actual : K.Tm _ Family.Ordered.target
  actual = Family.Ordered.proof
  sites : ∀ {{leaf}} (i : At leaf Open.leaves) →
    K.Tm (Family.AtSite.Δ i) (K.Id (Family.AtSite.lhs i) (Family.AtSite.rhs i))
  sites i = Family.AtSite.proof i
  instances : ∀ {{leaf}} (i : At leaf Open.leaves) → Family.AtSite.Assignment i
  instances i = Family.examples tt i"
                )
                .ok()?;
            }
        }
        Some(())
    }
    fn example(&self, ty: &T, i: usize, offset: usize) -> Option<T> {
        if ty == &T::builtin("Int") {
            return Some(
                Form::Integer(if i.is_multiple_of(2) {
                    BigInt::from(offset + i)
                } else {
                    -BigInt::from(offset + i)
                })
                .into(),
            );
        }
        if ty == &T::builtin("Bool") {
            return Some(Form::Bool(i.is_multiple_of(2)).into());
        }
        if let Form::Sigma(slots) = &**ty {
            let [x, y] = slots.as_slice() else {
                return None;
            };
            let fields = vec![
                ("0".into(), self.example(&x.ty, i, offset)?),
                ("1".into(), self.example(&y.ty, i, offset + 1)?),
            ];
            return Some(Form::Record(T::named("#tuple"), fields).into());
        }
        if !ty.is("builtin.List") {
            return self.schema.probe(&self.ends.checker, ty, i, |t, j| {
                self.example(t, i, offset + j)
            });
        }
        let [element] = ty.args() else { return None };
        let tag = |name: &str| {
            T::from(Form::Nominal(
                format!("builtin.List.{name}"),
                ty.args().to_vec(),
            ))
        };
        let mut tail = T::from(Form::Record(tag("Empty"), vec![]));
        for x in (0..i).rev() {
            // Preserve the independent integer probes [0, ..., i-1].
            // Nested samples decrease their index at each list field.
            let head = if element == &T::builtin("Int") {
                T::from(Form::Integer(x.into()))
            } else {
                self.example(element, x, offset)?
            };
            tail = Form::Record(
                tag("Item"),
                vec![("value".into(), head), ("rest".into(), tail)],
            )
            .into()
        }
        Some(tail)
    }
}

const PAIRED: &str = "
  module Transfer = Test.Redirect evidence0 (λ _ → more first)
  correspondence : Transfer.Required
  correspondence first = refl
  correspondence (more first) = refl
  correspondence (more (more ()))
  module AllCalls = Transfer.Verified correspondence
    using (typed-body; retyped; functions; compatible; weak-head; preserves)
  module Mapped = Realized.Redirect Transfer.π correspondence
  mappedBody = AllCalls.typed-body first
  mappedQuery = AllCalls.retyped
  allArguments = AllCalls.functions first
";

use Expect::*;

const CASES: &[(&str, Expect)] = &[
    ("accept/match-residual-literal-motive", Convert),
    ("reject/match-guarded-literal-residual", Mismatch),
    ("accept/match-nested-motive", Convert),
    ("reject/match-nested-motive-constant-second", Mismatch),
    ("accept/match-tuple-nested-motive", Convert),
    ("reject/match-tuple-nested-motive-wrong-arm", Mismatch),
    ("reject/match-shadowed-wrong-witness", Mismatch),
    ("accept/match-guard-ordered-conversion", Convert),
    ("reject/match-guard-wrong-witness", Mismatch),
    ("reject/match-blocked-before-default", Blocked),
    ("accept/match-multi-case-fields", Convert),
    ("accept/recursive-returned-callback", Convert),
    ("reject/recursive-returned-callback-distinct", Mismatch),
    ("accept/recursive-mutual-captured-callback", Convert),
    ("accept/recursive-list-of-functions", Convert),
    ("accept/recursive-tree-branch-result", Convert),
    ("reject/recursive-tree-same-input", Stalled),
    ("accept/recursive-callback-forwarding", Forward),
    ("reject/recursive-callback-forwarding-no-descent", Stalled),
    ("accept/recursive-callback-list-motive", Convert),
    ("reject/recursive-callback-list-dropped-tail", Mismatch),
    ("accept/match-pair-motive", Convert),
    ("reject/match-pair-fields-distinct", Mismatch),
    ("accept/match-let-bound-pair", Convert),
    ("reject/match-let-shadowed-component", Mismatch),
    ("accept/recursive-named-callback", Convert),
    ("accept/recursive-second-input", Convert),
    ("reject/recursive-second-input-wrong-witness", Mismatch),
    ("accept/recursive-alternating-lists", Forward),
    ("reject/recursive-alternating-no-descent", Stalled),
    ("reject/recursive-reset-loses-descent", Stalled),
    ("accept/recursive-mutual-tree-slots", Convert),
    ("accept/recursive-destructured-list", Convert),
    ("reject/recursive-destructuring-no-descent", Stalled),
    ("accept/match-tail-before-open-head", Convert),
    ("reject/match-open-head-before-tail", PointwiseOnly),
    ("accept/match-reversed-field-bindings", Convert),
    ("accept/recursive-reversed-field-forwarding", Forward),
    ("accept/match-reversed-list-motive", Convert),
    ("accept/match-interleaved-callback", Convert),
    ("accept/recursive-record-motive", Convert),
    ("reject/recursive-record-motive-wrong-field", Mismatch),
    ("accept/match-open-record-enabled-first", Convert),
    ("reject/match-open-record-items-first", BlockedArm),
    ("accept/recursive-guard-motive", Convert),
    ("reject/recursive-guard-missing-condition", Mismatch),
    ("accept/match-shared-list-alias", Convert),
    ("reject/match-shared-list-alias-swapped", Mismatch),
    ("accept/match-suspended-fallback", Convert),
    ("reject/match-suspended-fallback-other", Mismatch),
    ("accept/match-guard-continuation", Convert),
    ("reject/match-guard-continuation-open", BlockedArm),
    ("reject/match-guard-continuation-changed", Mismatch),
    ("accept/recursive-callback-composition", Convert),
    ("reject/recursive-callback-contracted", Mismatch),
    ("accept/recursive-callback-exchange", Convert),
];

pub(super) fn emit(root: &std::path::Path, dir: &std::path::Path) {
    dependent::emit(root, dir);
    use std::fs;
    let mut out = String::from(
        "{-# OPTIONS --safe --without-K --two-level #-}
module ObservedPrograms where
import Inference.Program.Replay as Program
import Cartesian.ProgramData
import Cartesian.ProgramKernel as Kernel
import Cartesian.ProgramMotive as BranchKernel
import Inference.Program.Arms as Arms
import Syntax as K
",
    );
    for (i, &(case, expected)) in CASES.iter().enumerate() {
        let src = fs::read_to_string(root.join(case).with_extension("sp"))
            .unwrap_or_else(|e| panic!("reading {case}: {e}"));
        let replay = project(&src, expected, i)
            .unwrap_or_else(|| panic!("unsupported or divergent program in {case}"));
        out.push_str(&replay);
    }
    let mut file = fs::File::create_new(dir.join("ObservedPrograms.agda")).unwrap();
    std::io::Write::write_all(&mut file, out.as_bytes()).unwrap();
    eprintln!("Exported {} checked program groups", CASES.len());
}
