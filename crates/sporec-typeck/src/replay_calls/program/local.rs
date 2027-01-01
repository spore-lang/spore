//! Observe a conversion at its own source site before `expect` can
//! change the synthesized type. Only the test world installs a reader.
use super::{Leaf, compare, global, seq, types::Types};
use crate::{
    Checker, Env, Value, World,
    core::{Form, T},
    elaborate,
};
use sporec_parser::{Module, Span};
use std::{cell::RefCell, fmt::Write, rc::Rc};

pub(crate) type LeafChecks = Rc<dyn Fn(&Checker, &Env, Span, &T, &Value)>;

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
    slots: Vec<(String, T)>,
    pub(super) pair: (bool, bool),
}

impl Visit {
    // Check spelling against the actual insertion order before erasing
    // names. Equal types alone cannot distinguish two swapped bindings.
    // A new block goes first, with its own written order unchanged.
    pub(super) fn telescope(&self, groups: &[Vec<String>]) -> Option<Vec<&T>> {
        let mut slots = self.slots.as_slice();
        let mut telescope = Vec::with_capacity(slots.len());
        for names in groups.iter().rev() {
            let (outer, block) = slots.split_at(slots.len().checked_sub(names.len())?);
            names
                .iter()
                .eq(block.iter().map(|(n, _)| n))
                .then_some(())?;
            telescope.extend(block.iter().map(|(_, ty)| ty));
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

fn context(c: &Checker, env: &Env) -> Option<Vec<(String, T)>> {
    slots(env)?
        .into_iter()
        .map(|(key, t)| Some((key.split_once('#')?.1.to_owned(), c.resolve_levels(t))))
        .collect()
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
        read: impl Fn(&Checker, &Env, &T, &Value) -> Option<V> + 'static,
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
                if let Some(i) = log.sites.iter().position(|s| *s == span) {
                    log.visit(i, read(c, env, target, value));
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

impl Trace {
    pub(super) fn validate(&self, failed: Option<usize>) -> Option<Vec<Visit>> {
        self.verified(failed, |p| p.pair == (true, true))
    }

    pub(super) fn run(module: &Module, sites: &[Leaf]) -> (crate::Result<Checker>, Self) {
        Self::collect(
            module,
            sites.iter().map(|s| s.span).collect(),
            |c, env, target, value| {
                let term = &value.term;
                let Form::Call(f, xs) = &**term else {
                    return None;
                };
                let [z] = xs.as_slice() else { return None };
                let ("builtin.refl", [_], [_]) = global(&c.resolve_levels(f), 0)? else {
                    return None;
                };
                let [_, x, y] = target.args() else {
                    return None;
                };
                target.is("builtin.Id").then_some(())?;
                Some(Visit {
                    slots: context(c, env)?,
                    pair: (compare(c, env, x, z)?, compare(c, env, y, z)?),
                })
            },
        )
    }
}

fn path(site: &Leaf) -> Option<String> {
    seq(site.path.iter().map(|i| Some(i.to_string())))
}

// Agda computes every source path independently. It must reproduce
// exactly the visited prefix and the location of the first error.
pub(super) fn emit(
    out: &mut String,
    schema: &Types,
    sites: &[Leaf],
    prefix: &[Visit],
    failed: Option<usize>,
) -> Option<()> {
    let paths = seq(sites.iter().map(path))?;
    let report = seq(prefix.iter().zip(sites).map(|(visit, site)| {
        let telescope = visit.telescope(&site.groups)?;
        let (x, y) = visit.pair;
        Some(format!(
            "({} , {x} , {y})",
            seq(telescope.into_iter().map(|t| schema.carrier(t)))?
        ))
    }))?;
    writeln!(
        out,
        "  module Cases = Arms group edges problem
  module Open = Cases.Local.Sites 4096 tt
  sourcePaths : Open.paths ≡ {paths}
  sourcePaths = refl"
    )
    .ok()?;
    if let Some(i) = failed {
        let at = path(sites.get(i)?)?;
        writeln!(
            out,
            "  localFailure = Open.reject tt
  failedPath : Cases.Local.failed-path localFailure ≡ {at}
  failedPath = refl
  localStatus : Cases.Local.failed-report localFailure ≡ {report}
  localStatus = refl
  denied : ¬ Open.Converted
  denied = Cases.Local.refute localFailure"
        )
        .ok()
    } else {
        writeln!(
            out,
            "  localProof = Open.verify tt
  localStatus : Open.report localProof ≡ {report}
  localStatus = refl"
        )
        .ok()
    }
}

#[test]
fn only_a_stable_checked_prefix_can_be_exported() {
    let read = |pair| Visit {
        slots: vec![("x".into(), T::builtin("Int"))],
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
            slots: vec![("x".into(), T::builtin("Bool"))],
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
