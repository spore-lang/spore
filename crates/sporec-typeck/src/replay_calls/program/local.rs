//! Observe a conversion at its own source site before `expect` can
//! change the synthesized type. Only the test world installs a reader.
mod blocks;
mod operands;
use super::{Leaf, Source, compare, global, seq, types::Types};
use crate::{
    Checker, Env, Value, World,
    core::{Form, Subst, T},
    elaborate,
};
use sporec_parser::{Module, Span};
use std::{cell::RefCell, fmt::Write, rc::Rc};

pub(crate) type LeafChecks = Rc<dyn Fn(&Checker, &Env, Span, Option<&T>, &Value)>;

fn observe(module: &Module, checks: LeafChecks) -> crate::Result<Checker> {
    let mut world = World::package(std::slice::from_ref(module), &["input".into()])?;
    world.leaf_checks = Some(checks);
    let mut checked = elaborate(world)?;
    // Subsequent readback uses the checker too. It must not extend
    // the recorded prefix beyond the end of elaboration.
    checked.world.leaf_checks = None;
    Ok(checked)
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Visit {
    pub(super) arguments: Option<Vec<T>>,
    slots: Vec<(String, T)>,
    parameters: Vec<super::indexed::Parameter>,
    pub(super) pair: (bool, bool),
}

impl Visit {
    // Check spelling against the actual insertion order before erasing
    // names. Equal types alone cannot distinguish two swapped bindings.
    // A new block goes first, with its own written order unchanged.
    pub(super) fn telescope(&self, groups: &[Vec<String>]) -> Option<Vec<(&str, &T)>> {
        let mut slots = self.slots.as_slice();
        let mut telescope = Vec::with_capacity(slots.len());
        for names in groups.iter().rev() {
            let (outer, block) = slots.split_at(slots.len().checked_sub(names.len())?);
            names
                .iter()
                .map(|n| Some(n.as_str()))
                .eq(block.iter().map(|(k, _)| k.split_once('#').map(|p| p.1)))
                .then_some(())?;
            telescope.extend(block.iter().map(|(key, ty)| (key.as_str(), ty)));
            slots = outer;
        }
        slots.is_empty().then_some(telescope)
    }
}

// Checker::key numbers slots at insertion. Reunite visible and shadowed
// slots in that order. Never infer a binder's type from the value
// observed after specializing the branch.
pub(super) fn slots(env: &Env) -> Option<Vec<(&str, &T)>> {
    let mut slots = Vec::new();
    for value in env.locals.values().chain(env.shadowed.values()) {
        let Form::Local(key) = &*value.term else {
            return None;
        };
        let (serial, _) = key.split_once('#')?;
        slots.push((serial.parse::<usize>().ok()?, (key.as_str(), &value.ty)));
    }
    slots.sort_unstable_by_key(|(i, _)| *i);
    Some(slots.into_iter().map(|(_, slot)| slot).collect())
}

// A repeated elaboration allocates new numeric keys. Align the slots
// by insertion order, renaming their uses by the same substitution.
// Equal names in different pattern scopes must remain distinct.
fn context(
    c: &Checker,
    slots: Vec<(&str, &T)>,
    arguments: Option<Vec<T>>,
    pair: (bool, bool),
) -> Option<Visit> {
    let mut aligned = Vec::with_capacity(slots.len());
    let mut rename = Subst::new();
    for (i, (key, ty)) in slots.into_iter().enumerate() {
        let name = key.split_once('#')?.1;
        let local = format!("slot{i}#{name}");
        aligned.push((local.clone(), c.resolve_levels(ty).sub(&rename)));
        rename.insert(key.to_owned(), T::local(&local));
    }
    Some(Visit {
        slots: aligned,
        parameters: vec![],
        arguments: arguments.map(|args| args.iter().map(|t| t.sub(&rename)).collect()),
        pair,
    })
}

pub(super) struct Trace<V = Visit> {
    sites: Vec<Span>,
    prefix: Vec<V>,
    invalid: bool,
}

impl<V: Clone + PartialEq + 'static> Trace<V> {
    pub(super) fn collect(
        module: &Module,
        sites: Vec<Span>,
        read: impl Fn(usize, &Checker, &Env, &T, &Value) -> Option<V> + 'static,
    ) -> (crate::Result<Checker>, Self) {
        Self::inferences(module, sites, false, move |i, c, env, t, v| {
            read(i, c, env, t?, v)
        })
    }

    fn inferences(
        module: &Module,
        sites: Vec<Span>,
        inferred: bool,
        read: impl Fn(usize, &Checker, &Env, Option<&T>, &Value) -> Option<V> + 'static,
    ) -> (crate::Result<Checker>, Self) {
        let trace = Rc::new(RefCell::new(Self {
            sites,
            prefix: Vec::new(),
            invalid: false,
        }));
        let recorder = trace.clone();
        let checked = observe(
            module,
            Rc::new(move |c, env, span, target, value| {
                let mut log = recorder.borrow_mut();
                if (inferred || target.is_some())
                    && let Some(i) = log.sites.iter().position(|s| *s == span)
                {
                    log.visit(i, read(i, c, env, target, value));
                }
            }),
        );
        let log = Rc::into_inner(trace).expect("only elaboration owns a recorder");
        (checked, log.into_inner())
    }

    fn visit(&mut self, i: usize, pair: Option<V>) {
        match pair {
            Some(p) if i == self.prefix.len() => self.prefix.push(p),
            // Re-elaboration must repeat the same observations. Never
            // fill gaps out of order or record exhaustion as inequality.
            Some(p) if self.prefix.get(i) == Some(&p) => {}
            _ => self.invalid = true,
        }
    }

    pub(super) fn verified(
        &self,
        failed: Option<usize>,
        good: impl Fn(&V) -> bool,
    ) -> Option<Vec<V>> {
        let expected = failed.map_or(self.sites.len(), |i| i + 1);
        let first_bad = self.prefix.iter().position(|p| !good(p));
        (!self.invalid && self.prefix.len() == expected && first_bad == failed)
            .then(|| self.prefix.clone())
    }
}

// The same rigid comparison underlies C(i) and Id(A, i, j). Record
// both index judgments and require them to explain the entire type
// comparison, including the first failing application.
pub(super) fn result(
    c: &Checker,
    env: &Env,
    actual: &T,
    expected: &T,
    [x, y]: [&T; 2],
    [l, r]: [&T; 2],
) -> Option<(bool, bool)> {
    let left = compare(c, env, x, l)?;
    let right = if x == y && l == r {
        left
    } else {
        compare(c, env, y, r)?
    };
    (compare(c, env, actual, expected)? == (left && right)).then_some((left, right))
}

impl Trace {
    pub(super) fn validate(&self, failed: Option<usize>) -> Option<Vec<Visit>> {
        self.verified(failed, |p| p.pair == (true, true))
    }

    pub(super) fn run(module: &Module, source: &Source) -> (crate::Result<Checker>, Self) {
        if let Some(i) = &source.indexed {
            if i.branching {
                return blocks::observe(module, &source.leaves, i.clone());
            }
            return operands::observe(module, &source.leaves, i.clone());
        }
        let owner = source.owner.clone();
        Self::collect(
            module,
            source.leaves.iter().map(|s| s.span).collect(),
            move |_, c, env, target, value| {
                let term = &value.term;
                let Form::Call(f, xs) = &**term else {
                    return None;
                };
                let head = c.resolve_levels(f);
                let ([a, x, y], [b, l, r]) = (target.args(), value.ty.args()) else {
                    return None;
                };
                (target.is("builtin.Id") && value.ty.is("builtin.Id") && compare(c, env, a, b)?)
                    .then_some(())?;
                let arguments = match global(&head, 0)? {
                    ("builtin.refl", [_], [domain]) => {
                        let [z] = xs.as_slice() else { return None };
                        (compare(c, env, domain, b)? && l == z && r == z).then_some(())?;
                        None
                    }
                    (q, [], []) if q == owner => {
                        let h = c.headers.get(q)?;
                        let sub = super::recursion::specialize(&h.params, xs)?;
                        let declared = h.result.as_ref()?;
                        (compare(c, env, declared, target)? && declared.sub(&sub) == value.ty)
                            .then_some(())?;
                        Some(xs.clone())
                    }
                    _ => return None,
                };
                context(
                    c,
                    slots(env)?,
                    arguments,
                    result(c, env, &value.ty, target, [x, y], [l, r])?,
                )
            },
        )
    }
}

#[derive(Clone, Copy)]
pub(super) enum Failure<'a> {
    Block(sporec_parser::Span, bool),
    Family(usize),
    Operand(usize),
    Post(usize, &'a [usize]),
}

// Include the rejected expression's synthesized type, but never
// pretend to have observed a later argument or an enclosing call.
fn field_checks(v: &Visit) -> Option<String> {
    recorded(v, !v.pair.0)
}

fn recorded(v: &Visit, failed_value: bool) -> Option<String> {
    seq(v.parameters.iter().enumerate().map(|(i, p)| {
        let fields = seq(p.fields.iter().map(super::indexed::Operand::code))?;
        (p.equal == (!failed_value || i + 1 < v.parameters.len()))
            .then(|| format!("({} , {fields})", p.family))
    }))
}

// Agda computes every source path independently. It must reproduce
// exactly the visited prefix and the location of the first error.
pub(super) fn emit(
    out: &mut String,
    schema: &Types,
    source: &Source,
    prefix: &[Visit],
    failed: Option<usize>,
    rejected_operand: Option<Failure<'_>>,
) -> Option<()> {
    let sites = &source.leaves;
    let (judgment, result) = if source.recursive_id() {
        ("Checking.Sites 4096 tt tt", "Open.Return")
    } else if let Some(i) = &source.indexed {
        writeln!(
            out,
            "  fieldCount : ℕ\n  fieldCount = {}\n  signature = {}",
            i.count(),
            i.signature_code()?
        )
        .ok()?;
        (
            "Local.Sites 4096 tt",
            "Open.Return (Local.indexed (O.result-arity signature) refl)",
        )
    } else {
        ("Local.Sites 4096 tt", "Open.Return Local.identity")
    };
    let paths = seq(sites.iter().map(Leaf::path))?;
    let report = seq(prefix.iter().zip(sites).map(|(visit, site)| {
        let telescope = visit.telescope(&site.groups)?;
        let (x, y) = visit.pair;
        Some(format!(
            "({} , {x} , {y})",
            seq(telescope.into_iter().map(|(_, t)| schema.carrier(t)))?
        ))
    }))?;
    writeln!(
        out,
        "  module Open = {judgment}
  module Return = {result}
  sourcePaths : Open.paths ≡ {paths}
  sourcePaths = refl
  applications : Open.positions ≡ Positions.labels [] layout
  applications = refl"
    )
    .ok()?;
    if let Some(i) = failed {
        let at = sites.get(i)?.path()?;
        if let Some(failure) = rejected_operand {
            if let Failure::Block(span, escaping) = failure {
                let site = sites.get(i)?;
                let indexed = source.indexed.as_ref()?;
                let (position, field) = blocks::position(site, indexed, span, escaping)?;
                let mode = indexed.mode();
                let log = seq(prefix
                    .iter()
                    .enumerate()
                    .map(|(j, v)| recorded(v, field && i == j)))?;
                if field && prefix.last()?.parameters.last()?.same_family_and_fields {
                    return None;
                }
                return writeln!(
                    out,
                    "  indices = Open.verify tt
  resultMode = {mode}
  module Blocks = Positions.Blocks signature resultMode layout
  failedOperand : Blocks.failure ≡ hit ({at} , {position})
  failedOperand = refl
  throughError : Blocks.report ≡ {log}
  throughError = refl
  noTransfer : ¬ Blocks.Typed
  noTransfer = Blocks.refute _ failedOperand"
                )
                .ok();
            }
            let j = match failure {
                Failure::Block(..) => return None,
                Failure::Family(i) => format!("(O.family-at {i})"),
                Failure::Operand(i) => format!("(O.operand-at {i})"),
                Failure::Post(i, path) => format!(
                    "(O.post-at {i} {})",
                    seq(path.iter().map(|x| Some(x.to_string())))?
                ),
            };
            // The independent data query still checks. Do not
            // synthesize the unvisited suffix or run a failed caller.
            writeln!(
                out,
                "  indices = Open.verify tt
  module Suffix = Positions.Suffix signature layout
  failedOperand : Suffix.failure ≡ hit ({at} , {j})
  failedOperand = refl
  noTransfer : ¬ Suffix.Typed
  noTransfer = Suffix.refute {at} {j} failedOperand"
            )
            .ok()?;
            if matches!(failure, Failure::Post(..)) {
                let visit = prefix.get(i)?;
                // Suffix ignores the leading data index. A disagreement
                // only there must go through Open.reject instead.
                if visit.parameters.last()?.same_family_and_fields {
                    return None;
                }
                let checks = field_checks(visit)?;
                writeln!(out,"  throughError : Suffix.through-error failedOperand ≡ {checks}\n  throughError = refl").ok()?;
            }
            if let Failure::Family(i) = failure {
                writeln!(
                    out,
                    "  noArguments = Suffix.no-arguments {at} {i} failedOperand"
                )
                .ok()?;
            }
            return Some(());
        }
        writeln!(
            out,
            "  localFailure = Open.reject tt
  failedPath : Open.failed-path localFailure ≡ {at}
  failedPath = refl
  localStatus : Open.failed-report localFailure ≡ {report}
  localStatus = refl
  denied : ¬ Open.Converted
  denied = Open.refute localFailure
  badResult : ¬ Return.Checked
  badResult = Return.denied localFailure"
        )
        .ok()
    } else {
        writeln!(
            out,
            "  localProof = Open.verify tt
  resultTyping : Return.Checked
  resultTyping = Return.build localProof
  underSubstitution = Return.substitute resultTyping
  localStatus : Open.report localProof ≡ {report}
  localStatus = refl"
        )
        .ok()
    }?;
    if source.branching() {
        failed.is_none().then_some(())?;
        let log = seq(prefix.iter().map(field_checks))?;
        let mode = source.indexed.as_ref()?.mode();
        writeln!(
            out,
            "  resultMode = {mode}
  module Blocks = Positions.Blocks signature resultMode layout
  fieldChecks : Blocks.report ≡ {log}
  fieldChecks = refl"
        )
        .ok()?;
    } else if source.changing() {
        if let Some(i) = failed {
            // A nested child can fail on the leading index itself.
            // Only that exact occurrence is covered by the data
            // refutation above. A different suffix needs Suffix.refute.
            let earlier = sites.get(i)?.post.as_ref()?.inserted?;
            let (child, prior) = prefix.get(i)?.parameters.split_last()?;
            return (prior.len() == source.indexed.as_ref()?.count() + earlier
                && child.same_family_and_fields
                && !child.equal)
                .then_some(());
        }
        let log = seq(prefix.iter().map(field_checks))?;
        writeln!(
            out,
            "  fieldChecks : Positions.Suffix.report signature layout ≡ {log}\n  fieldChecks = refl"
        )
        .ok()?;
    } else if source.indexed.is_some() {
        let log = seq(prefix.iter().map(|v| {
            seq(v.parameters.iter().map(|p| {
                let fields = seq(p.fields.iter().map(|t| match t {
                    super::indexed::Operand::Arg(i) => Some(i.to_string()),
                    _ => None,
                }))?;
                Some(format!("({} , {fields} , {})", p.family, p.equal))
            }))
        }))?;
        let proof = if failed.is_some() {
            "Parameters.failed-check localFailure"
        } else {
            "Parameters.complete-check resultTyping"
        };
        writeln!(
            out,
            "  module Parameters = Open.Parameters fieldCount refl
  fieldChecks : Parameters.Trace {log}
  fieldChecks = {proof}"
        )
        .ok()?;
    }
    Some(())
}

#[test]
fn only_a_stable_checked_prefix_can_be_exported() {
    let read = |pair| Visit {
        arguments: None,
        slots: vec![("x".into(), T::builtin("Int"))],
        parameters: vec![],
        pair,
    };
    let mut trace = Trace {
        sites: vec![Span::default(); 3],
        prefix: Vec::new(),
        invalid: false,
    };
    trace.visit(0, Some(read((true, true))));
    trace.visit(0, Some(read((true, true))));
    assert!(trace.validate(None).is_none());
    trace.visit(1, Some(read((false, true))));
    assert!(trace.validate(Some(0)).is_none());
    assert_eq!(
        trace.validate(Some(1)).unwrap(),
        [read((true, true)), read((false, true))]
    );
    trace.visit(2, Some(read((true, true))));
    assert!(trace.validate(Some(1)).is_none());
    for bad in [
        None,
        Some(read((true, false))),
        Some(Visit {
            arguments: Some(vec![]),
            ..read((true, true))
        }),
        Some(Visit {
            arguments: None,
            slots: vec![("x".into(), T::builtin("Bool"))],
            parameters: vec![],
            pair: (true, true),
        }),
    ] {
        trace.invalid = false;
        trace.visit(0, bad);
        assert!(trace.invalid);
    }
    trace.invalid = false;
    trace.prefix.clear();
    trace.visit(1, Some(read((true, true))));
    assert!(trace.invalid);
}
