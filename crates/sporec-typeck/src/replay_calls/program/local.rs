//! Observe both endpoint comparisons in the lexical scope of each
//! source refl. Only this test world records sites. It retains the
//! names and types, never the checker, local values or branch equations.
use super::{Leaf, compare, global, seq, types::Types};
use crate::{
    Checker, Env, World,
    core::{Form, T},
    elaborate,
};
use sporec_parser::{Module, Span};
use std::{cell::RefCell, fmt::Write, rc::Rc};

#[derive(Clone)]
pub(crate) struct LeafChecks(Rc<RefCell<Trace>>);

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
fn context(c: &Checker, env: &Env) -> Option<Vec<(String, T)>> {
    let mut slots = Vec::new();
    for value in env.locals.values().chain(env.shadowed.values()) {
        let Form::Local(key) = &*value.term else {
            return None;
        };
        let (serial, name) = key.split_once('#')?;
        slots.push((
            serial.parse::<usize>().ok()?,
            (name.to_owned(), c.resolve_levels(&value.ty)),
        ));
    }
    slots.sort_unstable_by_key(|(i, _)| *i);
    Some(slots.into_iter().map(|(_, slot)| slot).collect())
}

struct Trace {
    sites: Vec<Span>,
    prefix: Vec<Visit>,
    invalid: bool,
}

impl Trace {
    fn visit(&mut self, i: usize, pair: Option<Visit>) {
        match pair {
            Some(p) if i == self.prefix.len() => self.prefix.push(p),
            // Re-elaboration must repeat the same observations. Never
            // fill gaps out of order or record exhaustion as inequality.
            Some(p) if self.prefix.get(i) == Some(&p) => {}
            _ => self.invalid = true,
        }
    }

    fn validate(&self, failed: Option<usize>) -> Option<Vec<Visit>> {
        let expected = failed.map_or(self.sites.len(), |i| i + 1);
        let first_bad = self.prefix.iter().position(|p| p.pair != (true, true));
        (!self.invalid && self.prefix.len() == expected && first_bad == failed)
            .then(|| self.prefix.clone())
    }
}

impl LeafChecks {
    pub(super) fn run(module: &Module, sites: &[Leaf]) -> (crate::Result<Checker>, Self) {
        let trace = Self(Rc::new(RefCell::new(Trace {
            sites: sites.iter().map(|s| s.span).collect(),
            prefix: Vec::new(),
            invalid: false,
        })));
        let checked = World::package(std::slice::from_ref(module), &["input".into()]).and_then(
            |mut world| {
                world.leaf_checks = Some(trace.clone());
                elaborate(world)
            },
        );
        (checked, trace)
    }

    pub(crate) fn record(&self, c: &Checker, env: &Env, span: Span, target: &T, term: &T) {
        if env.trusted || env.file != 0 {
            return;
        }
        let Some(i) = self.0.borrow().sites.iter().position(|s| *s == span) else {
            return;
        };
        let verdict = (|| {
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
        })();
        self.0.borrow_mut().visit(i, verdict);
    }

    pub(super) fn validate(&self, failed: Option<usize>) -> Option<Vec<Visit>> {
        self.0.borrow().validate(failed)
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
