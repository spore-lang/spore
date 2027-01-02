//! Read pure definitions and a caller returning Id or C(index). The
//! observers below use the real elaborator, termination graph, match
//! reducer and comparison. Agda reconstructs the derivations separately.
mod dependent;
mod indexed;
mod instances;
mod local;
mod project;
mod recursion;
mod returns;
mod tests;
mod types;
mod visibility;

pub(crate) use local::LeafChecks;
use returns::{Leaf, Returns, Source, bindings, syntax};

use super::{
    checked_module,
    readback::{empty_type, global, list_item, recursive::function, scope},
    seq,
    source::bare,
};
use crate::{
    Checker, Env,
    core::{Form, Pat, Slot, Subst, T},
    normalize::{Comparison, ReductionEvent, ReductionLog},
    termination,
};
use num_bigint::{BigInt, Sign};
use sporec_parser::{Item, Module, Term, parse};
use std::{cell::RefCell, fmt::Write};

fn integer(i: &BigInt) -> String {
    if i.sign() == Sign::Minus {
        format!("(neg {})", -i - 1)
    } else {
        format!("(pos {i})")
    }
}

fn position(i: usize) -> String {
    format!("{}here{}", "(there ".repeat(i), ")".repeat(i))
}

fn fin(i: usize) -> String {
    format!("{}first{}", "(more ".repeat(i), ")".repeat(i))
}

struct Endpoints {
    checker: Checker,
    slots: Vec<Slot>,
    ty: T,
    terms: [T; 3],
    selector: Option<T>,
}

fn accepted(c: Checker, name: &str, layout: &Returns) -> Option<Endpoints> {
    let (slots, body, goal) = function(c.report.image.definitions.get(name)?)?;
    let [ty, x, y] = goal.args() else { return None };
    goal.is("builtin.Id").then_some(())?;
    let z = layout.project(body, &|t, _, recursive| {
        if !recursive {
            return returns::refl_argument(t, ty, "builtin.refl").cloned();
        }
        let Form::Call(f, args) = &**t else {
            return None;
        };
        let (target, [], []) = global(f, 0)? else {
            return None;
        };
        (target == name).then_some(())?;
        Some(x.sub(&recursion::specialize(slots, args)?))
    })?;
    Some(Endpoints {
        slots: slots.to_vec(),
        ty: ty.clone(),
        terms: [x.clone(), y.clone(), z],
        selector: None,
        checker: c,
    })
}

// A rejected witness has no checked declaration. Elaborate the same
// three expressions as ordinary bodies in copies of its telescope,
// then rename their fresh keys into the first telescope for comparison.
fn rejected(module: &Module, source: &Source) -> Option<Endpoints> {
    let mut isolated = module.clone();
    let mut caller = isolated.items.pop()?;
    if let Some(i) = &source.indexed {
        caller.levels.clear();
        caller.generics.clear();
        caller.params.truncate(i.inputs(&caller.params)?.len());
    }
    for (i, term) in source.terms.iter().enumerate() {
        let mut item = caller.clone();
        if i != 0 {
            item.name.node = format!("{}Endpoint{i}", caller.name.node)
        }
        // Empty lists and lambdas need the same domain supplied by
        // the final callback in the original declaration.
        item.annotation = source.indexed.as_ref().map(|i| i.domain().clone());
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
        selector: None,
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
    if count == 0 {
        writeln!(out, "  {name} ()").ok()?;
    }
    for i in 0..count {
        for j in 0..count {
            writeln!(out, "  {name} {} {} = {}", fin(i), fin(j), edges(i, j)?).ok()?;
        }
    }
    Some(())
}

struct Group {
    out: String,
    names: Vec<instances::Instance>,
    schema: types::Types,
    graph: termination::InputGraph,
}

fn program<'a>(
    declarations: &[Item],
    c: &Checker,
    roots: impl IntoIterator<Item = &'a T>,
) -> Option<Group> {
    let (data, defs) = declarations.split_at(
        declarations
            .iter()
            .take_while(|d| d.kind == sporec_parser::Kind::Type)
            .count(),
    );
    let (originals, defs) = visibility::declarations(defs)?;
    let schema = types::Types::read(data, c)?;
    let mut out = String::new();
    let names = instances::emit(&mut out, c, &originals, &defs, &schema, roots)?;
    out.push_str("  group = declarations bodies\n");
    let arities: Vec<_> = defs.iter().map(|f| f.params.len()).collect();
    let graph = termination::structural_inputs(c, &originals, &arities, 1)?;
    let shared = names.len() != originals.len();
    out.push('\n');
    table(
        &mut out,
        if shared { "declaredCalls" } else { "calls" },
        originals.len(),
        &format!("(Matrix {})", graph.width),
        |i, j| {
            seq(graph
                .calls
                .iter()
                .filter(|(a, b, _)| (*a, *b) == (i, j))
                .map(|(_, _, rows)| Some(matrix(rows))))
        },
    )?;
    if shared {
        // Preserve each matrix as reported, including all weak and
        // unknown cells. Each concrete call must check against its
        // declaration pair and each instance must still terminate.
        out.push_str("  calls = λ i j → declaredCalls (instanceOf i) (instanceOf j)\n");
    }
    writeln!(
        out,
        "  edges = table-for group calls
  module Captures = Inspect group edges tt
  stored : Fin {} → List (Choice ℕ)",
        names.len()
    )
    .ok()?;
    if defs.is_empty() {
        out.push_str("  stored ()\n");
    }
    for (i, f) in names.iter().enumerate() {
        let sites = graph.captures.get(f.source)?;
        let cells = seq(sites
            .iter()
            .map(|slot| Some(slot.map_or_else(|| "miss".to_owned(), |j| format!("(hit {j})")))))?;
        writeln!(out, "  stored {} = {cells}", fin(i)).ok()?;
    }
    writeln!(out, "  captured : ∀ f → Captures.report f ≡ stored f").ok()?;
    if defs.is_empty() {
        out.push_str("  captured ()\n");
    }
    for i in 0..names.len() {
        writeln!(out, "  captured {} = refl", fin(i)).ok()?;
    }
    writeln!(out, "  strictCalls = Captures.certify stored captured").ok()?;
    cycles(&mut out, &graph, "Captures", "", |owner, i, j| {
        let f = fin(owner);
        format!("(Captures.source {f} (strictCalls {f} {i} {j} refl) refl)")
    })?;
    Some(Group {
        out,
        names,
        schema,
        graph,
    })
}

fn cycles(
    out: &mut String,
    graph: &termination::InputGraph,
    scope: &str,
    suffix: &str,
    source: impl Fn(usize, usize, usize) -> String,
) -> Option<()> {
    for (k, cycle) in graph.cycles.iter().enumerate() {
        table(
            out,
            &format!("closures{suffix}{k}"),
            cycle.size,
            &format!("{scope}.Edge"),
            |i, j| {
                seq(cycle
                    .edges
                    .iter()
                    .filter(|e| (e.from, e.to) == (i, j))
                    .map(|e| {
                        let mut sources =
                            e.sources.iter().map(|&(owner, i, j)| source(owner, i, j));
                        let first = sources.next()?;
                        let rest = seq(sources.map(Some))?;
                        Some(format!(
                            "({scope}.edge {} {first} {rest})",
                            matrix(&e.matrix)
                        ))
                    }))
            },
        )?;
        writeln!(
            out,
            "  module Cycle{suffix}{k} = {scope}.Cycle closures{suffix}{k}"
        )
        .ok()?;
        writeln!(
            out,
            "  decreasing{suffix}{k} = Cycle{suffix}{k}.well-founded tt"
        )
        .ok()?;
    }
    Some(())
}

// A failed check normally returns no image. Retain the very same
// state at the failing termination pass, and require the same diagnostic
// from the public check. Never run or register a rejected definition.
fn termination_failure(module: &Module, error: &crate::Problem) -> Option<Checker> {
    let mut checker = Checker {
        world: crate::World::package(std::slice::from_ref(module), &["input".into()]).ok()?,
        ..Default::default()
    };
    let rejected = checker.finish(None).err()?;
    (error.code == "purity_mismatch"
        && rejected.code == error.code
        && rejected.file == error.file
        && rejected.span == error.span
        && rejected.message == error.message)
        .then_some(())?;
    Some(checker)
}

fn stalled(text: &str) -> Option<(usize, String)> {
    let module = parse(text).ok()?;
    let error = checked_module(&module).err()?;
    let checker = termination_failure(&module, &error)?;
    let Group {
        mut out,
        names,
        graph,
        ..
    } = program(&module.items, &checker, [])?;
    let def = module.items.iter().find(|d| d.name.span == error.span)?;
    let name = format!("#root.{}", def.name.node);
    let index = names.iter().position(|q| q.name == name)?;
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
    Some((names.len(), out))
}

struct Exposure {
    term: T,
    focus: String,
    order: String,
}

// Expose exactly the arm named by the diagnostic, including every
// enclosing match. The generated proof constructs the same path from
// the unmodified syntax. An ordered run might never enter that arm.
fn expose(body: &T, path: &[usize]) -> Option<Exposure> {
    let Some((&i, rest)) = path.split_first() else {
        return Some(Exposure {
            term: body.clone(),
            focus: "Cases.original".into(),
            order: "[]".into(),
        });
    };
    let body = body.unblock();
    if let Form::Let(k, x, b) = &**body {
        let inner = expose(b, path)?;
        return Some(Exposure {
            term: Form::Let(k.clone(), x.clone(), inner.term).into(),
            focus: format!("(Cases.local {})", inner.focus),
            order: inner.order,
        });
    }
    let Form::Match(x, arms) = &**body else {
        return None;
    };
    let (head, b) = arms.get(i)?;
    let inner = expose(b, rest)?;
    // Carry the original number with each row. Earlier unguarded
    // literal tests constrain a catch-all. All other retries retain
    // their relative order after the selected row.
    let catch_all = crate::patterns::wildcard(&head.pattern);
    let (mut numbers, retry): (Vec<_>, Vec<_>) = (0..i).partition(|&j| {
        let h = &arms[j].0;
        catch_all && h.guards.is_empty() && matches!(h.pattern, Pat::Integer(_) | Pat::Bool(_))
    });
    let slot = numbers.len();
    numbers.push(i);
    numbers.extend(retry);
    numbers.extend(i + 1..arms.len());

    let mut terms: Vec<_> = numbers.iter().map(|&j| arms[j].clone()).collect();
    terms[slot].1 = inner.term;
    let order = seq(numbers.into_iter().map(|n| Some(n.to_string())))?;
    Some(Exposure {
        term: Form::Match(x.clone(), terms).into(),
        focus: format!(
            "(Cases.nested {}(Cases.this {}){})",
            "(Cases.later ".repeat(i),
            inner.focus,
            ")".repeat(i)
        ),
        order: format!("({order} ∷ {})", inner.order),
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Expect {
    Convert,
    Forward,
    // Replacement is checked against the source's complete open replies.
    Portable(Transfer),
    // Matching displays without identical suspended arguments.
    ShapeOnly,
    Separated(Difference),
    Mismatch,
    // The data index converts, but a dependent operand, its
    // replacement operation or the specialized result does not.
    BadSubstitution,
    Escaping,
    // The original tree is pointwise valid. Exposing the failing
    // branch yields a different result on a checked input.
    Shadowed,
    Blocked,
    PointwiseOnly,
    LocalOnly,
    BlockedArm,
    // The same endpoints were proved by a separate recursive caller.
    BlockedVia(&'static str),
    Stalled,
    // Expected data-row path and occurrence inside the return block.
    NonDecreasing(&'static [usize], &'static [usize]),
}

enum Obligation<'a> {
    Accepted,
    Counterexample(&'a [usize]),
    Pointwise,
    LocalOnly,
    BlockedArm(usize),
    BlockedVia(usize, &'static str),
}

struct Projection {
    size: usize,
    replay: String,
    branching: bool,
}

fn projection(text: &str, expected: Expect) -> Option<Projection> {
    if expected == Expect::Stalled {
        let (size, replay) = stalled(text)?;
        return Some(Projection {
            size,
            replay,
            branching: false,
        });
    }
    let module = parse(text).ok()?;
    project_items(&module, &module.items, expected)
}

// Select the fold by its parsed prefix, but observe elaboration, conversion
// and termination in the complete module that goes to code generation.
fn application(input: &str, main: &str) -> Option<Projection> {
    main.strip_prefix(input)?;
    let module = parse(main).ok()?;
    let prefix = parse(input).ok()?;
    module.items.starts_with(&prefix.items).then_some(())?;
    project_items(&module, &prefix.items, Convert)
}

fn project_items(module: &Module, items: &[Item], expected: Expect) -> Option<Projection> {
    let accept = matches!(
        expected,
        Expect::Convert | Expect::Forward | Expect::Portable(_)
    );
    let (caller, declarations) = items.split_last()?;
    let raw = syntax(items)?;
    let name = &raw.owner;
    let (checked, leaves) = local::Trace::run(module, &raw);
    let diagnostic = checked.as_ref().err().map(|e| e.span);
    let (obs, failure) = match checked {
        Ok(c) if accept => (
            match &raw.indexed {
                Some(i) => i.accepted(c, &raw)?,
                None => accepted(c, name, &raw.returns)?,
            },
            None,
        ),
        Err(e) if matches!(expected, NonDecreasing(..)) && e.span == caller.name.span => {
            raw.branching().then_some(())?;
            let c = termination_failure(module, &e)?;
            (raw.indexed.as_ref()?.accepted(c, &raw)?, None)
        }
        Err(e)
            if !accept
                && !matches!(expected, NonDecreasing(..))
                && e.file.is_none_or(|f| f == 0)
                && e.code
                    == if expected == Expect::Escaping {
                        "escaping_index"
                    } else {
                        "type_mismatch"
                    } =>
        {
            let i = raw.leaves.iter().position(|l| {
                (l.span.start <= e.span.start && e.span.end <= l.span.end)
                    || l.post
                        .as_ref()
                        .is_some_and(|k| k.sites.iter().any(|s| s.span == e.span))
            })?;
            (rejected(module, &raw)?, Some(i))
        }
        _ => return None,
    };
    let prefix = leaves.validate(failure)?;
    let c = &obs.checker;
    let mut declarations = std::borrow::Cow::Borrowed(declarations);
    if let Some(sum) = raw.indexed.as_ref().and_then(|x| x.sum.as_ref())
        && let Some(i) = sum.verified(c)?
    {
        declarations.to_mut().remove(i);
    }
    let Group {
        mut out,
        names,
        schema,
        graph,
    } = program(
        &declarations,
        c,
        obs.terms
            .iter()
            .chain(prefix.iter().flat_map(|v| v.arguments.iter().flatten())),
    )?;
    graph.rejected.is_empty().then_some(())?;
    let env = scope(c, name, obs.slots.iter())?;
    let run = Probe {
        names: &names,
        ends: &obs,
        env: &env,
        schema: &schema,
    };
    let (params, ty) = match &raw.indexed {
        Some(i) => (i.inputs(&caller.params)?, i.carrier(&schema, &obs.ty)?),
        None => (caller.params.as_slice(), schema.carrier(&obs.ty)?),
    };
    let (locals, domains) = project::Scope::caller(&schema, params, &obs.slots)?;
    if let Some(i) = &raw.indexed {
        for expr in &i.indices {
            locals.term(&names, expr, &obs.terms[0])?;
        }
    }
    let types = seq(domains.into_iter().map(Some))?;
    writeln!(out, "\n  problem : Query\n  problem = query {types} {ty}").ok()?;
    for (expr, t) in raw.terms.iter().zip(&obs.terms) {
        writeln!(out, "    {}", locals.term(&names, expr, t)?).ok()?;
    }
    // Every projected Id or motive shares one source judgment, including
    // the integer goals with an additional open kernel realization below.
    let layout_start = out.len();
    writeln!(
        out,
        "  layout : Positions.Shape (Query.witness problem)
  layout = {}
  module Cases = Arms.For group edges problem layout using (Proof; original; this; later; nested; local; verify; bound)",
        raw.layout(&schema, &names, &prefix)?
    )
    .ok()?;
    run.emit_visibility(&mut out)?;
    let access = run.boundary();
    if raw.recursive_id() {
        writeln!(
            out,
            "  module Checking = Induction group edges problem layout {access} using (module Probe; module Recursion; module Sites; module Written; projection)"
        )
        .ok()?;
    } else {
        writeln!(out, "  module Checking = Arms.For.Client group edges problem layout {access} using (module Probe; checked; immediate; module Written)
  module Local = Arms.For.Client.Local group edges problem layout {access} using (identity; indexed; module Sites)").ok()?;
    }
    run.probe(
        &mut out,
        "Checking.Probe",
        "Open",
        "(Query.ρ problem)",
        &obs.terms,
    )?;
    let suffix =
        if matches!(expected, Expect::BadSubstitution | Expect::Escaping) && raw.branching() {
            Some(local::Failure::Block(
                diagnostic?,
                expected == Expect::Escaping,
            ))
        } else if expected == Expect::BadSubstitution {
            let site = raw.leaves.get(failure?)?;
            let data = site.arguments.as_ref()?.len();
            let operands = site.operands.get(data..)?;
            let span = diagnostic?;
            let ordinal = if let Some(j) = site.hidden.iter().position(|s| *s == span) {
                local::Failure::Family(j)
            } else if let Some(s) = site
                .post
                .as_ref()
                .and_then(|k| k.sites.iter().find(|s| s.span == span))
            {
                local::Failure::Post(s.step, &s.path)
            } else if span == site.span {
                local::Failure::Operand(operands.len())
            } else {
                local::Failure::Operand(operands.iter().position(|p| p.failed(span))?)
            };
            (raw.changing() && site.transfer.is_some()).then_some(())?;
            Some(ordinal)
        } else {
            None
        };
    local::emit(&mut out, &schema, &raw, &prefix, failure, suffix)?;
    if let NonDecreasing(leaf, call) = expected {
        // Only the independent data query is evaluated. No reduction
        // of the rejected recursive function is permitted.
        out.push_str("  declaration = Checking.checked 4096 tt localProof\n");
        raw.iteration(&run, &mut out, Some((leaf, call)))?;
        return Some(Projection {
            size: names.len(),
            replay: out,
            branching: raw.branching(),
        });
    }
    if suffix.is_some() {
        if raw.branching() {
            // A rejected block must remain impossible for every possible
            // completion of unvisited data and subsequent source leaves.
            let proof = out.split_off(layout_start);
            writeln!(out,"  module EveryCompletion (unseen : ℕ → ℕ → Term) (laterLeaf : ℕ → Positions.Action) where").ok()?;
            for line in proof.lines() {
                writeln!(out, "  {line}").ok()?;
            }
        }
        return Some(Projection {
            size: names.len(),
            replay: out,
            branching: raw.branching(),
        });
    }
    // Keep the report tied to the original query, including on the
    // recursive Id path where the inductive pass projects the left side.
    out.push_str(
        "  module OnCaller = Checking.Written 4096 tt accessOpen using (observation; module Converted; module Terms; Shared; transfer)
  module Each = OnCaller.Terms Open.typed\n",
    );
    if matches!(expected, Expect::Blocked | Expect::PointwiseOnly) {
        let log = ReductionLog::default();
        let [x, _, z] = &obs.terms;
        let head = c.observe_head(&env, x, &log)?;
        if !matches!(&*head, Form::Match(..))
            || log
                .borrow()
                .iter()
                .any(|e| matches!(e, ReductionEvent::Commit(_)))
            || run.compare(x, z)?
        {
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
        run.dependent(&mut out, obligation, &raw)?;
    } else if raw.dependent || run.foreign() || obs.slots.iter().any(|s| s.ty != T::builtin("Int"))
    {
        let obligation = match (failure, expected) {
            (None, _) => Obligation::Accepted,
            (Some(_), Expect::LocalOnly | Expect::ShapeOnly) => Obligation::LocalOnly,
            (Some(i), Expect::BlockedArm) => Obligation::BlockedArm(i),
            (Some(i), Expect::BlockedVia(path)) => Obligation::BlockedVia(i, path),
            (Some(i), _) => Obligation::Counterexample(&raw.leaves.get(i)?.path),
        };
        run.dependent(&mut out, obligation, &raw)?;
    } else {
        writeln!(out, "  module Test = Review group edges problem").ok()?;
        let fact = run.trial(&mut out, &obs.terms, 0, "Test")?;
        let [visit] = prefix.as_slice() else {
            return None;
        };
        (visit.pair == fact
            && !matches!(expected, Expect::BlockedArm | Expect::BlockedVia(_))
            && visit
                .telescope(&raw.leaves.first()?.groups)?
                .into_iter()
                .map(|(_, t)| t)
                .eq(obs.slots.iter().map(|s| &s.ty)))
        .then_some(())?;
        if accept {
            writeln!(
                out,
                "  module Agreement = OnCaller.Converted (Open.Sound.universal localProof)
  module Verified = Kernel.Verified group edges problem evidence0 verdict0 {} refl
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
    match expected {
        Expect::Forward => {
            (names.len() == 2).then_some(())?;
            out.push_str(PAIRED);
        }
        Expect::Shadowed => {
            run.foreign().then_some(())?;
            out.push_str(
                "  orderedResult = Families.verify group edges problem Cases.bound 4096 tt
  separation = Motive.separates orderedResult counter\n",
            );
        }
        Expect::Portable(basis) => run.replacement(&mut out, basis)?,
        Expect::ShapeOnly => run.hidden_arguments(&mut out, None)?,
        Expect::Separated(change) => run.hidden_arguments(&mut out, Some(change))?,
        _ => (),
    }
    Some(Projection {
        size: names.len(),
        replay: out,
        branching: raw.branching(),
    })
}

fn both_ways(c: &Checker, env: &Env, a: &T, b: &T) -> Option<Comparison> {
    let forward = c.compare(env, a, b);
    (c.compare(env, b, a) == forward).then_some(forward)
}

fn compare(c: &Checker, env: &Env, a: &T, b: &T) -> Option<bool> {
    match both_ways(c, env, a, b)? {
        Comparison::Equal => Some(true),
        Comparison::Mismatch => Some(false),
        Comparison::Exhausted => None,
    }
}

struct Probe<'a> {
    names: &'a [instances::Instance],
    ends: &'a Endpoints,
    env: &'a Env,
    schema: &'a types::Types,
}

impl Probe<'_> {
    fn observation(&self, t: &T) -> Option<String> {
        let log = ReductionLog::default();
        let value = self.value(t, &log)?;
        let events = self.events(log)?;
        Some(format!("({events} , {value})"))
    }

    fn scalar(&self, head: &T) -> Option<String> {
        match &**head {
            Form::Local(k) => Some(format!(
                "(neutral {})",
                self.ends.slots.iter().position(|s| s.key == *k)?
            )),
            Form::Integer(i) => Some(format!("(lit {})", integer(i))),
            Form::Bool(b) => Some(format!("(flag {b})")),
            Form::Unit => Some("one".to_owned()),
            _ if empty_type(head).is_some() => Some("none".to_owned()),
            _ => None,
        }
    }

    fn value(&self, t: &T, log: &ReductionLog) -> Option<String> {
        let head = self.ends.checker.observe_head(self.env, t, log)?;
        if let Some(x) = self.scalar(&head) {
            return Some(x);
        }
        match &*head {
            Form::Record(tag, fields) if tag.is("#tuple") => {
                let parts = project::tuple(&head, fields.len())?
                    .iter()
                    .map(|(_, field)| self.value(field, log))
                    .collect::<Option<Vec<_>>>()?;
                Some(types::binary("pack tuple", &parts, "one"))
            }
            _ => {
                if let Some((_, x, xs)) = list_item(&head) {
                    return Some(format!(
                        "(pack item {} {})",
                        self.value(x, log)?,
                        self.value(xs, log)?
                    ));
                }
                let Form::Record(tag, fields) = &*head else {
                    return None;
                };
                let ct = self.schema.record(tag)?;
                (fields.len() == ct.fields.len()).then_some(())?;
                if ct.is_fork() {
                    let [(label, branch)] = fields.as_slice() else {
                        return None;
                    };
                    (ct.fields.first()? == label).then_some(())?;
                    let take = |b| self.value(&branch.call(vec![Form::Bool(b).into()]), log);
                    let (l, r) = (take(true)?, take(false)?);
                    return Some(format!("(Binary.node group {l} {r})"));
                }
                let parts = fields
                    .iter()
                    .zip(ct.fields)
                    .map(|((k, x), label)| {
                        (k == label).then_some(())?;
                        self.value(x, log)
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
    // establish the source result. That follows from the site conversions.
    fn dependent(
        &self,
        out: &mut String,
        obligation: Obligation<'_>,
        source: &Source,
    ) -> Option<()> {
        let mut observed = self.ends.terms.clone();
        let selected = match obligation {
            Obligation::Counterexample(path) => path,
            _ => &[],
        };
        let exposure = expose(&observed[2], selected)?;
        observed[2] = exposure.term;
        writeln!(
            out,
            "  module Motive = Arms.For.Branch group edges problem layout {}",
            exposure.focus
        )
        .ok()?;
        if !selected.is_empty() {
            writeln!(
                out,
                "  rowOrder : Motive.row-order ≡ {}\n  rowOrder = refl",
                exposure.order
            )
            .ok()?;
        }
        let mut rejected = None;
        let mut returned = String::new();
        // A cross-module observation may deliberately stop at a
        // private name. A recursive indexed return still has to expose
        // the result under this same policy, including the final spine.
        let inspect_result = if self.foreign() {
            source.indexed.is_some() && source.recursive()
        } else {
            source.indexed.is_some() || source.recursive()
        };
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
            if self.foreign() {
                let typing = if selected.is_empty() {
                    "Open.typed"
                } else {
                    "(Motive.typed-at tt)"
                };
                self.probe(
                    out,
                    "Motive.ProbeAt Reader.boundary",
                    &i.to_string(),
                    &args,
                    &terms,
                )?;
                writeln!(
                    out,
                    "  module Uses{i} = Read{i}.AtInput {typing} arguments{i} 4096 tt"
                )
                .ok()?;
            } else if self.trial(out, &terms, i, &scope)? != (true, true) {
                matches!(obligation, Obligation::Counterexample(_)).then_some(())?;
                rejected.get_or_insert(i);
            }
            if matches!(obligation, Obligation::Accepted) && inspect_result {
                if source.branching() {
                    let (value, choice, events) = source.branch_sample(self, &sub, &terms[0])?;
                    writeln!(
                        returned,
                        "  module Final{i} = Results.Sample arguments{i}
  returnedIndex{i} : Final{i}.output-index ≡ {value}
  returnedIndex{i} = refl
  events{i} : Final{i}.events ≡ {events}
  events{i} = refl
  answer{i} : Final{i}.actual ≡ {choice}
  answer{i} = refl"
                    )
                    .ok()?;
                    writeln!(out,"  delivered{i} : {scope}.output-index evidence{i} ≡ {value}\n  delivered{i} = refl").ok()?;
                    continue;
                }
                let (value, expression) = source.sample(self, &sub, &terms[0])?;
                if let Some(t) = expression {
                    writeln!(
                        returned,
                        "  module Final{i} = Results.Sample arguments{i}
  returnedIndex{i} : Final{i}.output-index ≡ {value}
  returnedIndex{i} = refl"
                    )
                    .ok()?;
                    if let Some(selector) = &self.ends.selector {
                        let (steps, children) =
                            source.itinerary(self, selector, &sub, &terms[0])?;
                        writeln!(
                            returned,
                            "  visits{i} : Final{i}.visits ≡ {steps}
  visits{i} = refl
  children{i} : Final{i}.children ≡ {children}
  children{i} = refl"
                        )
                        .ok()?;
                    }
                    writeln!(
                        returned,
                        "  answer{i} : Final{i}.actual ≡ {t}\n  answer{i} = refl"
                    )
                    .ok()?;
                }
                if !self.foreign() {
                    writeln!(out, "  delivered{i} : {scope}.output-index evidence{i} ≡ {value}\n  delivered{i} = refl").ok()?;
                }
            }
        }
        if let Obligation::BlockedVia(i, path) = obligation {
            // Import the checked endpoint proof from another source.
            // Agda requires definitionally the same program, arguments,
            // termination evidence and both endpoints in the same order.
            let module = path.replace('/', ".");
            let site = position(i);
            writeln!(
                out,
                "  import ObservedProgram.{module} as Prior
  diagonal = query (Query.types problem) (Query.carrier problem)
    (Query.right-end problem) (Query.right-end problem) (Query.witness problem)
  replacement = Families.verify group edges diagonal 0 4096 tt
  module Same = Families.Via group edges problem Prior.certificate replacement
  module General = Families.Sound group edges problem Same.universal
  module Question = Review group edges problem
  blockedHere : ¬ Open.Converted
  blockedHere = Open.stuck {site} tt
  noReflection : ¬ (Question.Pointwise → Open.Converted)
  noReflection reflect = blockedHere (reflect (General.pointwise tt))"
            )
            .ok()?;
        } else if source.recursive_id() && matches!(obligation, Obligation::Accepted) {
            out.push_str("  declaration = Open.declaration resultTyping\n");
            source.iteration(self, out, None)?;
            out.push_str("  module Endpoint = Execution.Equation refl (Query.right-end problem) tt
  module Established = Endpoint.Proven (Open.other-end resultTyping)
  full : Review.Universal group edges problem
  full = Established.universal
  module Agreement = OnCaller.Converted full
  module General = Families.Sound group edges problem full using (all-inputs; related; head-result; pointwise)
  module Family = BranchKernel group edges Checking.projection certified using (module Equation; module Examples)
  module Result = Family.Equation (Query.right-end problem) full using (proof; module Natural; module Chosen)
  module Chosen = Result.Chosen OnCaller.observation
  module Samples = Family.Examples tt
certificate = Example.full\n");
        } else if matches!(obligation, Obligation::Counterexample(_)) {
            // Use the very same checked input if a compiler probe
            // separates the endpoints. Otherwise require Agda to
            // construct a typed counterexample to this exact arm.
            out.push_str(
                "  sameBranch : Motive.selected-path ≡ Open.failed-path localFailure
  sameBranch = refl\n",
            );
            if let Some(i) = rejected {
                writeln!(
                    out,
                    "  invalid = Test{i}.counterexample arguments{i} evidence{i} verdict{i}"
                )
                .ok()?;
            } else {
                out.push_str(
                    "  counter = Motive.find Motive.horizon 4096 tt
  rejectedInput = Motive.Counterexample.input-values counter
  invalid = Motive.Counterexample.invalid counter\n",
                );
            }
            out.push_str(
                "  refused : ¬ Cases.Proof
  refused = Motive.refute invalid\n",
            );
        } else {
            writeln!(
                out,
                "  exposures = Cases.verify Cases.bound 4096 tt
  module General = Arms.For.Sound group edges problem layout exposures using (all-inputs; related; branch-body; head-result; pointwise)"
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
            } else if matches!(obligation, Obligation::LocalOnly) {
                // All exposures preserve the value, yet a written branch
                // fails conversion in its lexical environment.
                out.push_str(
                    "  noReflection : ¬ (Cases.Proof → Open.Converted)
  noReflection reflect = denied (reflect exposures)\n",
                );
            } else if let Obligation::BlockedArm(i) = obligation {
                // The exposed variants all work on concrete inputs, but
                // the very leaf that raised the diagnostic is suspended.
                let at = position(i);
                writeln!(
                    out,
                    "  blockedHere : ¬ Open.Converted
  blockedHere = Open.stuck {at} tt
  noReflection : ¬ (Cases.Proof → Open.Converted)
  noReflection reflect = blockedHere (reflect exposures)"
                )
                .ok()?;
            } else {
                if source.recursive() {
                    out.push_str("  declaration = Checking.checked 4096 tt localProof\n");
                    source.iteration(self, out, None)?;
                    if source.branching() {
                        out.push_str(&returned);
                        return Some(());
                    }
                } else {
                    if source.branching() {
                        return None;
                    }
                    out.push_str("  certified = Checking.immediate 4096 tt localProof tt\n");
                }
                out.push_str(
                    "  module Agreement = OnCaller.Converted (Open.Sound.universal localProof)
  module Family = BranchKernel group edges problem certified using (module AtArm; module Chosen; module Examples; module Ordered; module AtSite; module Application; module WithFields)
  module Exposed = Family.AtArm exposures
  module Chosen = Family.Chosen OnCaller.observation
  module Samples = Family.Examples tt\n",
                );
                if source.indexed.is_some() {
                    // Forwarding is the identity substitution. Its extra
                    // kernel theorem is a specialization of the same
                    // checked sites, including the direct one-site case.
                    let suffix = if source.recursive() {
                        "Execution.suffix"
                    } else {
                        "(Positions.Suffix.verify signature layout tt)"
                    };
                    writeln!(
                        out,
                        "  module Results = BranchKernel.Recursive group edges problem certified signature {suffix} using (module Sample)"
                    )
                    .ok()?;
                    out.push_str(&returned);
                    if !source.changing() {
                        out.push_str(indexed::KERNEL);
                    }
                } else {
                    out.push_str(ID_KERNEL);
                }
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
            (slots.len() >= 2).then_some(())?;
            let fields = slots
                .iter()
                .enumerate()
                .map(|(j, x)| Some((j.to_string(), self.example(&x.ty, i, offset + j)?)))
                .collect::<Option<Vec<_>>>()?;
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

const ID_KERNEL: &str = "  module Result = Family.Ordered using (proof; module Natural)
  module Branch = Family.AtSite using (proof; module Natural)
";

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
  allArguments = AllCalls.functions first refl
";

use Expect::*;
use visibility::{Difference, Transfer};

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
    ("accept/match-recursive-guard-fields", Convert),
    ("reject/match-recursive-guard-other-field", Mismatch),
    ("reject/match-recursive-guard-fallback", Mismatch),
    ("accept/recursive-guard-result", Convert),
    ("reject/recursive-guard-shadowed-seed", LocalOnly),
    ("accept/match-saved-recursive-result", Convert),
    ("reject/match-saved-recursive-other", Mismatch),
    ("accept/match-transparent-recursive-result", Convert),
    ("accept/match-recursive-result-twice", Convert),
    ("accept/match-triple-guard-id", Convert),
    ("accept/match-inside-index", Convert),
    ("accept/match-nested-guard-index", Convert),
    ("reject/match-nested-guard-index-other", Mismatch),
    ("accept/recursive-unused-argument", Convert),
    ("reject/recursive-unused-argument-other", Mismatch),
    ("accept/match-open-nested-helper", Convert),
    ("reject/match-private-nested-helper", LocalOnly),
    (
        "accept/conversion-same-private-call",
        Portable(Transfer::Source),
    ),
    (
        "accept/conversion-replaced-saved-call",
        Portable(Transfer::Aliases("accept/conversion-same-private-call")),
    ),
    (
        "reject/conversion-replaced-private-argument",
        Separated(Difference::Argument("accept/conversion-same-private-call")),
    ),
    ("reject/conversion-private-call-result", LocalOnly),
    ("accept/match-private-recursive-guard", Convert),
    ("accept/match-private-repeated-guard", Convert),
    ("reject/match-private-shadowed-result", Shadowed),
    ("accept/conversion-unused-private-call", Convert),
    ("accept/conversion-nested-demand-order", Convert),
    ("accept/match-bound-private-call", Convert),
    ("accept/match-congruent-guard-binders", Convert),
    ("reject/match-congruent-guard-field", Mismatch),
    ("reject/match-congruent-guard-changed", Mismatch),
    ("accept/match-congruent-pending-guard", Convert),
    ("reject/match-congruent-pending-fallback", Mismatch),
    ("accept/match-nested-stopped-condition", Convert),
    ("reject/match-nested-stopped-result", Mismatch),
    ("accept/recursive-index-nested-guards", Convert),
    ("accept/recursive-index-suspended-argument", Convert),
    ("reject/recursive-index-other-seed", Mismatch),
    ("accept/recursive-index-alternating-lists", Convert),
    ("accept/recursive-id-invariant", Convert),
    ("accept/recursive-id-reordered-inputs", Convert),
    ("reject/recursive-id-wrong-right", Mismatch),
    ("reject/recursive-id-wrong-seed", Mismatch),
    (
        "reject/recursive-id-blocked-refl",
        BlockedVia("accept/recursive-id-invariant"),
    ),
    ("accept/recursive-index-bound-names", Convert),
    ("reject/recursive-index-captured-argument", Mismatch),
    ("accept/recursive-index-guarded-substitution", Convert),
    ("accept/recursive-dependent-arguments", Convert),
    ("accept/recursive-dependent-guarded-reindex", Convert),
    ("accept/recursive-dependent-substitution", Convert),
    ("accept/recursive-dependent-composition", Convert),
    ("accept/recursive-return-direct", Convert),
    ("reject/recursive-return-wrong-index", Mismatch),
    ("accept/recursive-return-short-prefix", Convert),
    ("reject/recursive-return-stale-prefix", BadSubstitution),
    ("accept/recursive-return-guarded", Convert),
    ("accept/recursive-return-pullback", Convert),
    ("accept/recursive-return-inline", Convert),
    ("reject/recursive-return-inline-domain", BadSubstitution),
    ("accept/recursive-return-chain", Convert),
    ("reject/recursive-return-stale-index", BadSubstitution),
    ("accept/recursive-return-changed-motive", Convert),
    ("reject/recursive-return-inner-domain", BadSubstitution),
    ("reject/recursive-return-final", BadSubstitution),
    ("reject/recursive-return-unused", BadSubstitution),
    ("accept/recursive-siblings-inline", Convert),
    ("reject/recursive-siblings-second-argument", BadSubstitution),
    (
        "reject/recursive-siblings-no-descent",
        NonDecreasing(&[1], &[0]),
    ),
    ("accept/recursive-siblings-dependent", Convert),
    ("reject/recursive-siblings-first-callback", BadSubstitution),
    ("accept/recursive-siblings-same-application", Convert),
    ("accept/recursive-result-reopen", Convert),
    ("accept/recursive-result-outer-name", Convert),
    ("reject/recursive-result-reopened-escape", Escaping),
    ("reject/recursive-result-unselected-call", BadSubstitution),
    ("accept/recursive-result-same-application", Convert),
    ("reject/recursive-result-changed-callback", BadSubstitution),
    ("accept/recursive-result-binary-tree", Convert),
    ("reject/recursive-result-other-child", BadSubstitution),
    ("accept/recursive-result-mixed-indices", Convert),
    ("reject/recursive-result-other-index", BadSubstitution),
    ("reject/recursive-result-wrong-fallback", BadSubstitution),
    ("accept/recursive-result-conditional-call", Convert),
    ("accept/recursive-result-retry", Convert),
    ("accept/recursive-result-dependent-join", Convert),
    ("reject/recursive-result-join-mismatch", BadSubstitution),
    ("reject/recursive-result-escaping-index", Escaping),
    ("reject/recursive-dependent-stale-family", BadSubstitution),
    ("accept/recursive-dependent-mixed-families", Convert),
    ("reject/recursive-dependent-stale-domain", BadSubstitution),
    ("accept/recursive-dependent-reindex", Convert),
    ("reject/recursive-dependent-reindex-prefix", BadSubstitution),
    ("accept/recursive-dependent-reindex-captured", Convert),
    ("accept/recursive-dependent-captured-fields", Convert),
    ("reject/recursive-dependent-rebound-fields", BadSubstitution),
    ("accept/recursive-dependent-pullback", Convert),
    ("accept/recursive-dependent-pullback-telescope", Convert),
    ("reject/recursive-dependent-stale-field", BadSubstitution),
    (
        "reject/recursive-dependent-stale-operation",
        BadSubstitution,
    ),
    ("reject/recursive-dependent-stale-callback", BadSubstitution),
    ("reject/recursive-dependent-stale-result", BadSubstitution),
    ("reject/recursive-dependent-wrong-seed", Mismatch),
    ("reject/recursive-dependent-first-argument", Mismatch),
    (
        "reject/recursive-dependent-guard-locally-blocked",
        LocalOnly,
    ),
    ("reject/recursive-dependent-guard-wrong-result", Mismatch),
    ("accept/recursive-dependent-open-helper", Convert),
    ("reject/recursive-dependent-hidden-helper", LocalOnly),
    ("accept/conversion-nullary-branch", Convert),
    (
        "accept/conversion-nullary-opaque",
        Portable(Transfer::Source),
    ),
    (
        "accept/conversion-replaced-private-body",
        Portable(Transfer::SameLookups("accept/conversion-nullary-opaque")),
    ),
    (
        "accept/conversion-replaced-public-body",
        Portable(Transfer::SameReplies("accept/conversion-nullary-opaque")),
    ),
    ("accept/conversion-nullary-open", Convert),
    ("reject/conversion-nullary-private", LocalOnly),
    ("accept/recursive-index-nullary-base", Convert),
    ("reject/recursive-nullary-self", Stalled),
    ("reject/recursive-nullary-mutual", Stalled),
    ("accept/recursive-dependent-prefixes", Convert),
    ("accept/conversion-generic-empty", Convert),
    ("accept/conversion-generic-list-argument", Convert),
    ("accept/conversion-generic-function-value", Convert),
    ("accept/conversion-generic-unused-parameter", Convert),
    ("accept/conversion-generic-permutation", Convert),
    ("accept/match-generic-recursive-guard", Convert),
    ("reject/match-generic-recursive-fallback", Mismatch),
    ("accept/recursive-index-generic-open", Convert),
    ("reject/recursive-index-generic-private", LocalOnly),
    ("reject/recursive-index-generic-wrong-seed", Mismatch),
    ("accept/match-guard-computed-condition", Convert),
    ("reject/match-guard-other-condition-input", Mismatch),
    ("accept/match-guard-hidden-condition", Convert),
    ("accept/conversion-tested-constant-alias", Convert),
    ("accept/conversion-known-else-index", Convert),
    ("accept/match-impossible-guard-assumption", Convert),
    ("reject/conversion-unrelated-impossible-index", LocalOnly),
    ("reject/conversion-known-condition-consumer", LocalOnly),
    ("reject/conversion-unresolved-residual-index", LocalOnly),
    ("reject/conversion-impossible-index-fallback", Mismatch),
    ("accept/conversion-hidden-returned-function", Convert),
    ("accept/conversion-hidden-saved-application", Convert),
    ("reject/conversion-hidden-argument-erasure", ShapeOnly),
    (
        "reject/conversion-replaced-hidden-argument",
        Separated(Difference::Body(
            "reject/conversion-hidden-argument-erasure",
        )),
    ),
    ("accept/conversion-hidden-multiple-arguments", Convert),
    ("accept/conversion-unforced-list-field", Convert),
    ("accept/conversion-application-waiting-on-match", Convert),
    ("accept/match-private-field-reordered", Convert),
    ("reject/match-private-field-assumed", LocalOnly),
    ("accept/match-open-field-reordered", Convert),
    ("accept/match-omitted-private-field", Convert),
    ("accept/match-wildcard-private-field", Convert),
    ("accept/conversion-recursive-binders", Convert),
    ("reject/conversion-captured-recursive-argument", Mismatch),
];

// Specializing all programs in one Agda process retains their proof
// states together. Check bounded batches before loading the individual
// interfaces through the complete index.
const PROGRAMS_PER_BATCH: usize = 40;

fn write_module(dir: &std::path::Path, name: &str, body: &str) {
    use std::{fs, io::Write as _};
    const OPTIONS: &str = "{-# OPTIONS --safe --without-K --two-level #-}";
    let path = dir.join(name.replace('.', "/")).with_extension("agda");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = fs::File::create_new(path).unwrap();
    write!(file, "{OPTIONS}\nmodule {name} where\n{body}").unwrap();
}

fn write_scope(dir: &std::path::Path, n: usize) {
    write_module(
        dir,
        &format!("ObservedScope.Size{n}"),
        &format!(
            "import Inference.Program.Replay as Program
import Inference.Program.Returns as Returns

open Program {n} public
module Positions = Returns (Fin {n})\n"
        ),
    );
}

impl Projection {
    fn write(self, dir: &std::path::Path, module: &str) {
        let Self {
            size,
            replay,
            branching,
        } = self;
        let branches = if branching {
            "import Cartesian.ProgramInputs as Inlets\nimport Cartesian.ProgramTree as Tree\nimport Inference.Program.Binary as Binary\nimport Inference.Program.Branch as Branch\nimport Inference.Program.BranchRun as Run\n"
        } else {
            ""
        };
        let visibility = if branching { "" } else { "private " };
        write_module(
            dir,
            module,
            &format!(
                "import ObservedScope.Size{size} as Scope
import Cartesian.ProgramData
import Cartesian.ProgramKernel as Kernel
import Cartesian.ProgramMotive as BranchKernel
import Inference.Program.Arms as Arms
import Inference.Program.Iteration as Iteration
import Inference.Program.Identity as Induction
import Inference.Program.Family as Families
import Inference.Program.Transparency as Transparency
import Inference.Program.Operands as O
import Inference.Program.OperandFlow as OperandFlow
import Syntax as K
{branches}
{visibility}module Example where
  open Scope

{replay}\n"
            ),
        );
    }
}

// Freeze the input once in the driver. A user filename never becomes
// a module name, and there is no catalog entry to prescribe an answer.
#[test]
#[ignore = "requires a source snapshot via mise run replay:calls --fold"]
fn emit_fold() {
    emit_source(|_, text| projection(text, Convert));
}

#[test]
#[ignore = "requires a complete program via mise run replay:native"]
fn emit_application() {
    emit_source(|dir, text| {
        let main = std::fs::read_to_string(dir.join("main.sp")).expect("missing application");
        let fold = application(text, &main)?;
        // Bind the independent checker run to both the Agda reader and
        // the driver's observations, including the closed caller.
        assert!(main.is_ascii());
        write_module(
            dir,
            "CheckedApplication",
            &format!(
                "open import Agda.Builtin.String using (String)\n\
                 prefix source : String\nprefix = {text:?}\nsource = {main:?}\n"
            ),
        );
        Some(fold)
    });
}

fn emit_source(read: impl FnOnce(&std::path::Path, &str) -> Option<Projection>) {
    let dir = std::path::PathBuf::from(
        std::env::var_os("SPORE_REPLAY_DIR").expect("missing scratch directory"),
    );
    let text = std::fs::read_to_string(dir.join("input.sp")).expect("missing fold");
    let fold = read(&dir, &text)
        .filter(|p| p.branching)
        .expect("expected a supported, accepted branching fold");
    write_scope(&dir, fold.size);
    fold.write(&dir, "ObservedFold");
}

pub(super) fn emit(root: &std::path::Path, dir: &std::path::Path) {
    use std::{collections::BTreeSet, fs};
    dependent::emit(root, dir);
    let mut sizes = BTreeSet::new();
    let mut imports = Vec::with_capacity(CASES.len());
    for &(case, expected) in CASES {
        let src = fs::read_to_string(root.join(case).with_extension("sp"))
            .unwrap_or_else(|e| panic!("reading {case}: {e}"));
        let program = projection(&src, expected)
            .unwrap_or_else(|| panic!("unsupported or divergent program in {case}"));
        sizes.insert(program.size);
        let module = format!("ObservedProgram.{}", case.replace('/', "."));
        program.write(dir, &module);
        imports.push(format!("import {module}\n"));
    }

    // Only the finite names and return syntax depend on the number of
    // concrete slots alone. Each source retains its own definitions,
    // matrices and evidence when the complete index loads the interfaces.
    for n in sizes {
        write_scope(dir, n);
    }
    for (i, group) in imports.chunks(PROGRAMS_PER_BATCH).enumerate() {
        write_module(dir, &format!("ObservedPrograms.Batch{i}"), &group.concat());
    }
    write_module(dir, "ObservedPrograms", &imports.concat());
    eprintln!("Exported {} checked program groups", CASES.len());
}
