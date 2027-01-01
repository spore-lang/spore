//! Reconstruct S-visibility from resolved declarations. The owner
//! stays fixed when a private name is reached through an open body.
use super::{
    Form, Item, Probe, ReductionEvent, ReductionLog, T, empty_type, fin, global, instances,
    list_item, seq,
};
use crate::{
    normalize::{Comparison, EXPANSIONS},
    world,
};
use sporec_parser::Kind;
use std::fmt::Write;

pub(super) fn declarations(items: &[Item]) -> Option<(Vec<String>, Vec<&Item>)> {
    fn visit<'a>(
        scope: &str,
        items: &'a [Item],
        names: &mut Vec<String>,
        defs: &mut Vec<&'a Item>,
    ) -> Option<()> {
        for item in items {
            let name = world::join(scope, &item.name.node);
            if item.kind == Kind::Module {
                visit(&name, &item.members, names, defs)?;
            } else {
                super::project::helper(item).then_some(())?;
                names.push(name);
                defs.push(item);
            }
        }
        Some(())
    }
    let mut names = vec![];
    let mut defs = vec![];
    visit("#root", items, &mut names, &mut defs)?;
    Some((names, defs))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Transfer {
    Source,
    SameLookups(&'static str),
    SameReplies(&'static str),
    Aliases(&'static str),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Difference {
    Body(&'static str),
    Argument(&'static str),
}

impl Probe<'_> {
    // Keep body requests and committed arms in one order, whether
    // the caller reads data fields or stops at a suspended head.
    pub(super) fn events(&self, log: ReductionLog) -> Option<String> {
        seq(log.into_inner().into_iter().map(|event| match event {
            ReductionEvent::Lookup(name, args, allowed) => {
                let i = instances::index(self.names, &name, &args)?;
                Some(format!("(inl ({} , {allowed}))", fin(i)))
            }
            ReductionEvent::Commit(i) => Some(format!("(inr {i})")),
        }))
    }

    pub(super) fn foreign(&self) -> bool {
        self.names
            .iter()
            .any(|name| world::outer(&name.name) != "#root")
    }

    pub(super) fn boundary(&self) -> &'static str {
        if self.foreign() {
            "Reader.boundary"
        } else {
            "(Transparency.unrestricted group)"
        }
    }

    pub(super) fn emit_visibility(&self, out: &mut String) -> Option<()> {
        if !self.foreign() {
            return Some(());
        }
        let world = &self.ends.checker.world;
        let mut owners = vec![world.module(&self.env.scope)];
        writeln!(out, "  origin : Fin {} → ℕ × Bool", self.names.len()).ok()?;
        for (i, instance) in self.names.iter().enumerate() {
            let name = &instance.name;
            let decl = world.defs.get(name)?;
            let owner = world.module(world::outer(name));
            (owner == world.module(&decl.scope)).then_some(())?;
            let id = owners.iter().position(|&m| m == owner).unwrap_or_else(|| {
                owners.push(owner);
                owners.len() - 1
            });
            writeln!(out, "  origin {} = {id} , {}", fin(i), decl.item.open).ok()?;
        }
        writeln!(
            out,
            "  module Visibility = Transparency group
  module Reader = Visibility.Client (Visibility.policy origin) 0",
        )
        .ok()?;
        Some(())
    }

    // Inspect the outer head of the real reduction. Do not ask for the
    // fields of a record or reduce the arguments of a residual call.
    fn shape(&self, label: &str, head: &T) -> Option<String> {
        let mut root = head;
        let mut arity = 0;
        while let Form::Call(f, args) = &**root {
            arity += args.len();
            root = f;
        }
        let scope = format!("Read{label}");
        if matches!(&**root, Form::Match(..)) {
            return Some(format!("({scope}.matching {arity})"));
        }
        let atom = || match &**root {
            Form::Global(..) | Form::Instantiate(..) => {
                let (name, levels, args) = global(root, 0)?;
                levels.is_empty().then_some(())?;
                let i = instances::index(self.names, name, args)?;
                Some(format!("(global {})", fin(i)))
            }
            _ => self.scalar(root),
        };
        if matches!(&**head, Form::Call(..)) {
            return Some(format!("({scope}.pending {} {arity})", atom()?));
        }
        Some(match &**head {
            Form::Lambda(..) => format!("{scope}.closure-head"),
            Form::Record(tag, _) if tag.is("#tuple") => format!("({scope}.product-head tuple)"),
            _ if list_item(head).is_some() => format!("({scope}.product-head item)"),
            Form::Record(tag, _) if empty_type(head).is_none() => {
                let side = self.schema.record(tag)?.outer_tag();
                format!("({scope}.case-head {side})")
            }
            _ => format!("({scope}.atom {})", atom()?),
        })
    }

    // Exhaustion is replayable only when both comparisons actually
    // spend their credit on the same chain of suspended branch bodies.
    // A head reduction limit or any other path remains unsupported.
    fn verdict(&self, label: &str, x: &T, y: &T) -> Option<String> {
        let checker = &self.ends.checker;
        let decision = super::both_ways(checker, self.env, x, y)?;
        let scope = format!("Read{label}");
        if decision != Comparison::Exhausted {
            return Some(format!(
                "(hit ({scope}.decided {}))",
                decision == Comparison::Equal
            ));
        }

        let path = |a: &T, b: &T| {
            let (answer, trace) = checker.inspect_comparison(self.env, a, b);
            let rows = trace.cutoff?;
            (answer == decision && rows.len() == EXPANSIONS).then_some(())?;
            seq(rows.into_iter().rev().map(|(index, i)| {
                let visit = trace.visits.get(index)?;
                let (l, r) = visit.credits;
                let [Form::Match(a, xs), Form::Match(b, ys)] = visit.heads.each_ref().map(|t| &**t)
                else {
                    return None;
                };
                (a == b && xs.len() == ys.len() && i < xs.len())
                    .then(|| format!("({l} , {r} , {i})"))
            }))
        };
        let rows = path(x, y)?;
        (path(y, x)? == rows).then(|| format!("(hit ({scope}.cutoff-at {rows}))"))
    }

    // Compare complete replies across two programs with the same query.
    // A client cannot discharge an equality by reading a private body.
    // Use the unrestricted image separately to check that the value
    // really changed even though the client's proof still applies.
    pub(super) fn replacement(&self, out: &mut String, basis: Transfer) -> Option<()> {
        self.foreign().then_some(())?;
        let witness = self.ends.checker.report.image.whnf(&self.ends.terms[2]);
        writeln!(
            out,
            "  module Full = Review group edges problem using (verify; output-index)
  fullValue = Full.output-index (Full.verify 4096 tt)
  fullResult : fullValue ≡ {}
  fullResult = refl",
            self.scalar(&witness)?
        )
        .ok()?;
        let (case, evidence) = match basis {
            Transfer::Source => {
                out.push_str(
                    "  shared : OnCaller.Shared
  shared = refl , refl
  change = OnCaller.transfer shared
  module Saved = Arms.For.Client.Observation OnCaller.observation
  display = ReadOpen.report 4096 tt

publicView = Example.display
Retains = Example.Saved.Retains
replacement = Example.change
originalValue = Example.fullValue
byReplies = Example.Saved.reuse Example.shared
sameAnswers = Example.Saved.AgreesOn
rawReplies = Example.Saved.saved-replies
",
                );
                return Some(());
            }
            Transfer::SameLookups(case) => (
                case,
                "  transferred = Prior.replacement group edges Reader.boundary refl Open.typed",
            ),
            Transfer::SameReplies(case) | Transfer::Aliases(case) => (
                case,
                "  module Saved = Arms.For.Client.Observation OnCaller.observation
  differentBody : ¬ Prior.sameAnswers (Transparency.Access.lookup Reader.boundary)
  differentBody ()
  transferred = Prior.byReplies group edges Reader.boundary Saved.allowance Saved.recorded Open.typed",
            ),
        };
        writeln!(
            out,
            "  import ObservedProgram.{} as Prior\n{evidence}",
            case.replace('/', ".")
        )
        .ok()?;
        match basis {
            Transfer::Aliases(_) => out.push_str(
                "  changedArgs : ¬ (Prior.rawReplies ≡ Saved.saved-replies)
  changedArgs ()
",
            ),
            Transfer::SameReplies(_) => out.push_str(
                "  rawAgreement : Prior.rawReplies ≡ Saved.saved-replies
  rawAgreement = refl
",
            ),
            _ => {}
        }
        out.push_str(
            "  module UnderChange = OnCaller.Converted transferred
  import Cartesian.ProgramFields as Fields
  module Reused = Fields.Whole group edges problem Open.typed transferred using (Δ; target; proof; module Natural)
  replayedId : K.Tm Reused.Δ Reused.target
  replayedId = Reused.proof
  different : ¬ (Prior.originalValue ≡ fullValue)
  different ()
",
        );
        Some(())
    }

    // A private application can show the same head and access log
    // while retaining different arguments, either between endpoints
    // of one query or before and after changing a wrapper.
    pub(super) fn hidden_arguments(
        &self,
        out: &mut String,
        change: Option<Difference>,
    ) -> Option<()> {
        self.foreign().then_some(())?;
        let (case, refutation) = match change {
            None => {
                out.push_str(
                    "  display = ReadOpen.report 4096 tt
  sameHeads : let a , b , c = display in (a ≡ c) × (b ≡ c)
  sameHeads = refl , refl

publicView = Example.display
Shared = Example.OnCaller.Shared
transfer = Example.OnCaller.transfer
",
                );
                return Some(());
            }
            Some(Difference::Body(case)) => (
                case,
                "  noSharedReply : ¬ Prior.Shared
  noSharedReply together = invalid
    (Families.valid group edges problem (Prior.transfer together group edges Reader.boundary refl Open.typed))",
            ),
            Some(Difference::Argument(case)) => (
                case,
                "  changedArgument : ∀ n → ¬ Prior.Retains (Transparency.Access.lookup Reader.boundary) n
  changedArgument n same = invalid
    (Families.valid group edges problem (Prior.byReplies group edges Reader.boundary n same Open.typed))",
            ),
        };
        writeln!(
            out,
            "  import ObservedProgram.{} as Prior
  sameDisplay : ReadOpen.report 4096 tt ≡ Prior.publicView
  sameDisplay = refl
{refutation}",
            case.replace('/', ".")
        )
        .ok()
    }

    // Observe three ordinary head reductions and the three comparisons.
    // A denial has no data to print. It still has a precise head and can
    // be compared with a second application of the same opaque function.
    pub(super) fn probe(
        &self,
        out: &mut String,
        reader: &str,
        label: &str,
        args: &str,
        terms: &[T; 3],
    ) -> Option<()> {
        let events = |t| {
            let log = ReductionLog::default();
            let head = self.ends.checker.observe_head(self.env, t, &log)?;
            Some(format!(
                "({} , {})",
                self.events(log)?,
                self.shape(label, &head)?
            ))
        };
        let [x, y, z] = terms;
        let (a, b, c) = (events(x)?, events(y)?, events(z)?);
        writeln!(
            out,
            "  module Read{label} = {reader} {args} using (report; verdicts; decided; cutoff-at; module Replay; module AtInput; matching; atom; pending; product-head; case-head; closure-head)
  access{label} : Read{label}.report 4096 tt ≡ ({a} , {b} , {c})
  access{label} = refl
  comparison{label} : Read{label}.verdicts 4096 {EXPANSIONS} ≡ ({} , {} , {})
  comparison{label} = refl
  module Stability{label} = Read{label}.Replay 4096 tt",
            self.verdict(label, x, y)?,
            self.verdict(label, x, z)?,
            self.verdict(label, y, z)?
        )
        .ok()
    }
}
