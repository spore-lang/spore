//! A recursive result has the declaration's entire argument telescope.
//! Specialize its written index, its resolved type and its termination
//! matrix independently. Agda rechecks all three at the selected site.
use super::{
    Probe, Source, bare,
    indexed::{Families, Indexed, Transfer},
    matrix, seq,
};
use crate::{
    core::{Slot, Subst, T},
    termination,
};
use sporec_parser::{Expr, Param, Pattern, Statement, Term};
use std::fmt::Write;
use std::rc::Rc;

pub(super) struct Caller<'a> {
    pub(super) name: &'a str,
    pub(super) params: &'a [Param],
    pub(super) goal: &'a Expr,
    pub(super) indexed: Option<&'a Indexed>,
}

impl Caller<'_> {
    pub(super) fn recursive(
        &self,
        f: &Expr,
        args: &[Expr],
    ) -> Option<(Expr, Vec<Expr>, Option<Transfer>)> {
        let (xs, families) = if let Some(i) = self.indexed {
            i.recursive(f, args, self.goal)?
        } else {
            (bare(f)? == self.name).then_some(())?;
            (args, Families::Retain)
        };
        (xs.len() == self.params.len()).then_some(())?;
        let mut index = self.goal.clone();
        if !families.constant() {
            Instantiation {
                formals: self.params,
                xs,
                bound: vec![],
            }
            .term(&mut index)?;
        }
        let transfer = match self.indexed {
            Some(i) => Some(i.transfer(families, &index, &args[xs.len()..])?),
            None => None,
        };
        Some((index, xs.to_vec(), transfer))
    }
}

// The written result may contain its own guards, lambdas and local
// bindings. A simultaneous substitution leaves actuals untouched and
// renames each binder to a slot outside the source identifier alphabet.
// The resulting syntax is checked against the compiler's key-based
// substitution and again against the measured arguments in Agda.
struct Instantiation<'a> {
    formals: &'a [Param],
    xs: &'a [Expr],
    bound: Vec<String>,
}

impl Instantiation<'_> {
    fn bind(&mut self, name: &mut String) {
        let fresh = format!("$index{}", self.bound.len());
        self.bound.push(std::mem::replace(name, fresh));
    }

    fn pattern(&mut self, pat: &mut Pattern) {
        match pat {
            Pattern::Bind(n) => self.bind(n),
            Pattern::Tuple(ps) => ps.iter_mut().for_each(|p| self.pattern(p)),
            Pattern::Record(_, ps, _) => ps.iter_mut().for_each(|(_, p)| self.pattern(p)),
            Pattern::Any | Pattern::Number(_) | Pattern::Default => {}
        }
    }

    fn term(&mut self, expr: &mut Expr) -> Option<()> {
        let start = self.bound.len();
        match &mut Rc::make_mut(expr).node {
            Term::Name(name, levels) if levels.is_empty() => {
                if let Some(i) = self.bound.iter().rposition(|n| n == name) {
                    *name = format!("$index{i}");
                } else if let Some(i) = self.formals.iter().position(|p| p.name.node == *name) {
                    *expr = self.xs.get(i)?.clone();
                }
            }
            // Only closed type arguments are admitted here. Scope::named
            // checks them against the resolved instance after substitution.
            Term::Specialize(f, _) => self.term(f)?,
            Term::Number(_) | Term::Member(..) => {}
            Term::Apply(f, args) => {
                self.term(f)?;
                args.iter_mut().try_for_each(|x| self.term(x))?;
            }
            Term::Tuple(args) | Term::List(args) => {
                args.iter_mut().try_for_each(|x| self.term(x))?
            }
            Term::Record(_, fields) => fields.iter_mut().try_for_each(|(_, e)| self.term(e))?,
            Term::Block(ss, Some(e)) => {
                for s in ss {
                    let Statement::Let {
                        pattern,
                        initializer: Some(v),
                        ..
                    } = s
                    else {
                        return None;
                    };
                    self.term(v)?;
                    self.pattern(&mut pattern.node);
                }
                self.term(e)?;
            }
            Term::Lambda { params, body, .. } => {
                for p in params {
                    self.bind(&mut p.name.node);
                }
                self.term(body)?;
            }
            Term::If(None, test, left, right) => {
                self.term(&mut test.subject)?;
                self.pattern(&mut test.pattern);
                self.term(left)?;
                self.bound.truncate(start);
                self.term(right)?;
            }
            Term::Match(x, arms) => {
                self.term(x)?;
                for arm in arms {
                    self.pattern(&mut arm.pattern);
                    if let Some(test) = &mut arm.guard {
                        self.term(&mut test.subject)?;
                        self.pattern(&mut test.pattern);
                    }
                    self.term(&mut arm.body)?;
                    self.bound.truncate(start);
                }
            }
            _ => return None,
        }
        self.bound.truncate(start);
        Some(())
    }
}

pub(super) fn specialize(formals: &[Slot], args: &[T]) -> Option<Subst> {
    (formals.len() == args.len()).then(|| crate::core::bind(formals, args))
}

impl Source {
    pub(super) fn recursive(&self) -> bool {
        self.leaves.iter().any(|leaf| {
            leaf.arguments.is_some() || leaf.block.as_ref().is_some_and(|b| b.recursive())
        })
    }

    pub(super) fn recursive_id(&self) -> bool {
        self.indexed.is_none() && self.recursive()
    }

    pub(super) fn iteration(
        &self,
        run: &Probe<'_>,
        out: &mut String,
        failure: Option<(&[usize], &[usize])>,
    ) -> Option<()> {
        let width = run.ends.slots.len() + self.indexed.as_ref().map_or(0, Indexed::width);
        let calls = termination::structural_inputs(
            &run.ends.checker,
            std::slice::from_ref(&self.owner),
            &[width],
            self.indexed.as_ref().map_or(1, Indexed::closure_inputs),
        )?;
        let [callbacks] = calls.captures.as_slice() else {
            return None;
        };
        // Only explicit data descent can license this transfer.
        // Never use a synthetic closure edge for a new callback.
        (!calls.calls.is_empty() && calls.rejected.is_empty() == failure.is_none()).then_some(())?;
        if self.indexed.is_some() {
            let slots = seq(callbacks.iter().map(|slot| {
                Some(slot.map_or_else(|| "miss".to_owned(), |j| format!("(hit {j})")))
            }))?;
            writeln!(
                out,
                "  module Saved = OperandFlow group edges signature layout
  capturedOperands : Saved.report ≡ {slots}
  capturedOperands = refl"
            )
            .ok()?;
            super::cycles(out, &calls, "Saved", "Saved", |_, i, j| {
                format!("(Saved.source {i} {j} refl)")
            })?;
        } else {
            (calls.cycles.is_empty() && callbacks.iter().all(Option::is_none)).then_some(())?;
        }
        let matrices = seq(calls
            .calls
            .iter()
            .map(|(x, y, m)| ((*x, *y) == (0, 0)).then(|| matrix(m))))?;
        let convention = if self.changing() {
            writeln!(out,"  module Recursion = Iteration group edges problem layout {} using (module Check; dependent)", run.boundary()).ok()?;
            "(Recursion.dependent signature)"
        } else if self.indexed.is_some() {
            writeln!(
                out,
                "  module Recursion = Iteration group edges problem layout {} using (module Check; with-fields)",
                run.boundary()
            )
            .ok()?;
            "(Recursion.with-fields fieldCount)"
        } else {
            out.push_str(
                "  module Recursion = Checking.Recursion using (module Check; by-identity)\n",
            );
            "Recursion.by-identity"
        };
        if self.branching() {
            writeln!(out,"  module Transfers = Recursion.Check declaration {convention} {matrices} using (module Branches; module Cycle)
  module Split = Transfers.Branches signature resultMode refl").ok()?;
            if let Some((leaf, call)) = failure {
                let path = |p: &[usize]| seq(p.iter().map(|i| Some(i.to_string())));
                let (owner, bad) = calls.rejected.first()?;
                (*owner == 0 && calls.rejected.len() == 1).then_some(())?;
                return writeln!(
                    out,
                    "  module Failed = Split.Refusal tt
  typed = Failed.checked
  nonDecreasing : Failed.address tt ≡ ({} , {})
  nonDecreasing = refl
  impossibleOrder = Failed.fails tt
  impossibleClosure = Transfers.Cycle.refute {} tt",
                    path(leaf)?,
                    path(call)?,
                    matrix(bad)
                )
                .ok();
            }
            let mut inputs = "Inlets.ordinary".to_owned();
            for slot in run.ends.slots.iter().rev() {
                if run.schema.binary(&slot.ty) {
                    inputs = format!("(Inlets.binary {inputs})");
                } else if inputs != "Inlets.ordinary" {
                    inputs = format!("(Inlets.prepend {inputs})");
                }
            }
            return writeln!(out,"  module Execution = Split.Accepted tt tt
  module Results = Tree.Verified group edges problem {inputs} declaration signature resultMode Execution.formed Execution.execute using (module Sample)").ok();
        }
        writeln!(
            out,
            "  module Transfers = Recursion.Check declaration {convention} {matrices} using (module Verified)
  module Execution = Transfers.Verified tt tt using (certified; suffix; module Equation)
  certified = Execution.certified"
        )
        .ok()
    }
}
