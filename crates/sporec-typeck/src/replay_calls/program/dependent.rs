//! Replay dependent matches at the real checker sites. The declarations
//! and syntax are inputs, the lexical facts and conversions are outputs.
//! Their only join is a proof in Inference.Program.Observation.
mod checked;
mod family;
mod formation;
mod signature;
mod syntax;
mod tests;

use super::{bare, seq};
use checked::Report;
use family::{Split, Target};
use signature::{Code, Scope, parameters};
use sporec_parser::{Kind, parse};
use std::{collections::BTreeMap, fmt::Write, fs, path::Path};
use syntax::{Body, Head, Layout, Shapes, path};

const CASES: &[(&str, bool)] = &[
    ("tuple-family", true),
    ("tuple-inferred", true),
    ("tuple-let", true),
    ("tuple-inverse", true),
    ("tuple-permuted", false),
    ("record-family", true),
    ("record-field", true),
    ("record-domain", false),
    ("record-other", false),
    ("proof-field", true),
    ("proof-other", false),
    ("case-family", true),
    ("case-other", false),
    ("case-result", true),
    ("bool-family", true),
    ("bool-other", false),
    ("case-result-other", false),
    ("case-projections", true),
    ("case-projections-other", false),
    ("tuple-tag", true),
    ("tuple-tag-other", false),
    ("tuple-tag-family", true),
    ("tuple-tag-family-other", false),
    ("record-tag", true),
    ("record-tag-other", false),
    ("case-tag-family", true),
    ("case-tag-family-other", false),
    ("case-tag-value", true),
    ("case-tag-value-other", false),
    ("record-motive", true),
    ("record-motive-other", false),
    ("record-id", true),
    ("record-id-other", false),
    ("tuple-motive", true),
    ("tuple-motive-other", false),
    ("case-tag-motive", true),
    ("case-tag-motive-other", false),
    ("tuple-tag-motive", true),
    ("tuple-tag-motive-other", false),
    ("tuple-motive-inverse", true),
    ("tuple-motive-inverse-other", false),
    ("record-values", true),
    ("record-values-other", false),
    ("record-order", true),
    ("record-order-other", false),
    ("tuple-order", true),
    ("tuple-order-other", false),
    ("record-prefix", true),
    ("record-prefix-other", false),
    ("record-prefix-pair", true),
    ("record-prefix-pair-other", false),
    ("record-prefix-repeat", true),
    ("record-prefix-repeat-other", false),
    ("record-rebind", true),
    ("record-rebind-other", false),
    ("record-revisit", true),
    ("record-revisit-other", false),
];

const OPTIONS: &str = "{-# OPTIONS --safe --without-K --two-level #-}";

const PRELUDE: &str = "open import Foundation
open import Data.Decision using (prepend)
open import Inference.Program.Syntax renaming (closed-program to D)
open Language ⊥ hiding (body; result; domains)
open import Inference.Program.Motive D
import Inference.Program.Clauses D as Rows′
open import Inference.Program.Observation D
import Cartesian.ProgramElimination D as Bridge
import Cartesian.ProgramGoal D as Goals
import Cartesian.ProgramBranches D as Branches
import Cartesian.ProgramResult D as Result
import Inference.Program.TypeFamily D as Families
import Cartesian.ProgramIndexed D as Indexed
import Cartesian.ProgramTagged D as Tagged
import Inference.Program.Instantiation D as Instance
import Cartesian.ProgramSignature D as S
import Syntax as K
import Kernel.Pattern as P
search-depth = 96
";

// Check the correspondence independently of the general derivations.
// Even an internally valid example must fail here if it drifts from
// the source term, constructor order or live checker observations.
const EXAMPLES: &str = "
open import Foundation using (_≡_; refl)
import Cartesian.ProgramExamples as Examples

order : ObservedProducts.eliminate-tuple-inverse.query ≡ Examples.Order.good
order = refl

shape : ObservedProducts.eliminate-tuple-inverse.Arm0.ctor ≡ Examples.Order.shape
shape = refl

visits : ObservedProducts.eliminate-tuple-inverse.Arm0.observed ≡ Examples.Order.original
visits = refl

inferred : ObservedProducts.eliminate-tuple-inferred.query ≡ Examples.Inferred.query
inferred = refl

inferred-shape : ObservedProducts.eliminate-tuple-inferred.Arm0.ctor ≡ Examples.Inferred.shape
inferred-shape = refl

indexed : ObservedTagTests.eliminate-tuple-tag.query ≡ Examples.Tagged.reader
indexed = refl

payload : ObservedTagPayloads.eliminate-case-tag-family.query ≡ Examples.Payload.query
payload = refl

classifier : ObservedTagPayloads.eliminate-case-tag-family.family ≡ Examples.Payload.Family.definition
classifier = refl
";

// Export only the evidence used by the enclosing proof. A whole
// module alias would specialize every internal theorem at every row.
const ROWS: &str = "using (Certificate; checked; Row; refute; certify)";

fn view(layouts: &[Layout<'_>], domains: &[String]) -> Option<String> {
    Some(match domains {
        [p] => format!("(Rows′.record′ {p})"),
        [_, _] if matches!(layouts[0].head, Head::Boolean(_)) => "Rows′.bool′".into(),
        [a, b] => format!("(Rows′.cases {a} {b})"),
        _ => return None,
    })
}

fn audit(out: &mut String, module: &str, query: &str, ctor: &str, report: &Report) -> Option<()> {
    writeln!(
        out,
        "  module {module} where
    ctor = {ctor}
    module Selected = Review.Found search-depth {query} ctor tt using (evidence; computes)
    module Audit = Compare Selected.evidence
    observed = {}
    agreement : Audit.Agrees observed
    agreement = Audit.agrees refl refl refl refl refl refl refl",
        report.term
    )
    .ok()?;
    if report.ok {
        out.push_str("    accepted = Audit.Agrees.decision agreement\n    derivation = Audit.Agrees.proof agreement refl\n    module AtInputs = Instance.Checked Selected.evidence derivation\n      using (source-fields; source-subject; source-arguments; actual-motive; fields-after; converted)\n");
    } else {
        out.push_str("    denied = Audit.Agrees.refutation agreement refl\n");
    }
    Some(())
}

// Reuse each observed branch derivation. Agda checks the constructor
// indices, the selection and full site coverage of this exact list.
fn certify(
    out: &mut String,
    check: &str,
    name: &str,
    arms: &str,
    body: &Body,
    width: usize,
) -> Option<()> {
    (body.rows.len() == width).then_some(())?;
    writeln!(out, "  {name} = {check}.certify").ok()?;
    for side in 0..width {
        let row = body.arm(side)?;
        let arm = format!("{arms}{row}");
        writeln!(
            out,
            "    (prepend {{P = {check}.Row}} {{x = {arm}.ctor}}
      ({check}.checked {{c = {arm}.ctor}} {arm}.Selected.evidence refl {arm}.derivation)"
        )
        .ok()?;
    }
    writeln!(out, "      (λ ()){} refl", ")".repeat(width)).ok()
}

fn group(src: &str, accept: bool, name: &str) -> Option<(&'static str, String)> {
    let module = parse(src).ok()?;
    // Trailing static assertions exercise the same definition at
    // concrete inputs. The checker sees the entire module. Only the
    // defining match contributes result sites to this projection.
    let last = module.items.iter().rposition(|d| d.kind != Kind::Static)?;
    let (item, items) = module.items[..=last].split_last()?;
    let (layouts, family, target) = family::read(items, item)?;
    let indexed = family.as_ref().is_some_and(|f| f.indexed);
    let params = parameters(&item.params)?;
    let (&(subject, _), args) = params.split_first()?;
    let tags = family.as_ref().map_or(&[][..], family::Family::tags);
    let shapes = Shapes {
        layouts: &layouts,
        tags,
    };
    let scope = Scope {
        generics: &item.generics,
        shapes,
    };
    let declarations = if indexed { tags } else { &layouts };
    let types = declarations
        .iter()
        .map(|l| Some(scope.telescope(l.fields.iter().copied())?.1))
        .collect::<Option<Vec<_>>>()?;
    let domains = types
        .iter()
        .map(|ts| seq(ts.iter().map(signature::Code::pattern)))
        .collect::<Option<Vec<_>>>()?;
    let callbacks = seq(args.iter().map(|(_, ty)| scope.declaration(ty)))?;
    let body = Body::read(item, shapes, &[])?;
    let form_rows = family.as_ref().map_or(&[][..], |f| f.body.rows.as_slice());
    let visits = checked::observe(&module, form_rows.iter().chain(&body.rows), accept)?;
    let (earlier, mut rest) = visits.split_at_checked(form_rows.len())?;
    let mut out = format!(
        "\nmodule eliminate-{name} where\n  callbacks : List T.Declaration\n  callbacks = {callbacks}\n  program = {}\n",
        body.term()
    );
    let v = if indexed {
        "Suffix.view".to_owned()
    } else {
        view(&layouts, &domains)?
    };
    let split = match &family {
        Some(f) => f.declare(&mut out, &types, &domains, earlier)?,
        None => Split::Plain,
    };
    let unit = match split {
        Split::Cases(..) => "ObservedTagPayloads",
        Split::Boolean(..) => "ObservedTagTests",
        Split::Plain if declarations.len() == 1 => "ObservedProducts",
        Split::Plain => "ObservedAlternatives",
    };
    let mut direct = None;
    let goal = match target {
        Target::First => "Tag.at-first".to_owned(),
        Target::Whole => "(computed names family)".to_owned(),
        Target::Direct => {
            let m = scope.motive(item.annotation.as_ref()?, subject)?;
            writeln!(out, "  goal = {}", m.goal.pattern()?).ok()?;
            direct = Some(m);
            "(direct goal)".into()
        }
    };
    writeln!(
        out,
        "  query = source callbacks {goal} program\n  module Whole = Rows′.Check search-depth query {v} {ROWS}"
    )
    .ok()?;
    for (j, row) in body.rows.iter().enumerate() {
        if rest.is_empty() {
            break;
        }
        let (prefix, later) = rest.split_at(row.sites.len().min(rest.len()));
        let projection = direct.as_ref().and_then(|m| m.projection.as_ref());
        let report = checked::report(
            item,
            shapes,
            j,
            row,
            prefix,
            &[],
            projection.map(|p| p.family),
        )?;
        rest = later;
        (indexed == row.tested.is_some()).then_some(())?;
        let ctor = match row.tested {
            Some(1) => "Suffix.upper".to_owned(),
            Some(0) => "Suffix.lower".to_owned(),
            Some(_) => return None,
            None => format!(
                "form {} {}",
                layouts[row.shape].head.constructor(),
                domains[row.shape]
            ),
        };
        audit(&mut out, &format!("Arm{j}"), "query", &ctor, &report)?;
        if let Some(p) = projection {
            p.audit(&mut out, report.header.as_ref()?)?;
        }
        if !report.ok {
            let at = if row.position() == 0 {
                "here"
            } else {
                "(there here)"
            };
            writeln!(out,"    rejected : ¬ Whole.Certificate\n    rejected = Whole.refute {at} {{x = Selected.evidence}} refl denied").ok()?;
        } else if let Some(b) = row.tested {
            match target {
                Target::First => {
                    let n = types[b].len();
                    writeln!(out,
                        "    position = Compute.Reduction.i (reduction Selected.computes)
    selected : Result.Selection search-depth names (match Tag.first clauses) program ctor position (neutral {n})
    selected = Result.selected tt accepted tt refl refl refl refl").ok()?;
                }
                Target::Direct => handler(&mut out, &report, types[b].len() + 1)?,
                Target::Whole => return None,
            }
        } else {
            if target == Target::Whole {
                let t = family.as_ref()?.body.arm(row.shape)?;
                formation::computed(&mut out, &types[row.shape], report.operator, t)?;
            } else {
                bridge(
                    &mut out,
                    direct.as_ref()?,
                    &layouts[row.shape],
                    &types[row.shape],
                    &report,
                )?;
            }
        }
    }
    if accept {
        certify(
            &mut out,
            "Whole",
            "complete",
            "Arm",
            &body,
            declarations.len(),
        )?;
        if declarations.len() == 2 {
            assemble(
                &mut out,
                &layouts[0].head,
                &body,
                split,
                target,
                direct.as_ref().map(|m| &m.goal),
            )?;
        }
    }
    rest.is_empty().then_some((unit, out))
}

// Constructor identity, not source order, pairs each use with its
// definition and with the kernel branch that will be invoked.
fn assemble(
    out: &mut String,
    head: &Head,
    body: &Body,
    split: Split,
    target: Target,
    goal: Option<&Code>,
) -> Option<()> {
    let (a, b) = (body.arm(0)?, body.arm(1)?);
    let schemas = format!("(Arm{a}.Fields.schema {{Γ = Γ}}) (Arm{b}.Fields.schema {{Γ = Γ}})");
    let arms = format!("Arm{a}.step Arm{b}.step");
    match target {
        Target::Whole => writeln!(out,
            "  module Eliminate {{g}} {{Γ : K.Ctx g}}
      (xs : Bridge.Codecs (S.Layout.telescope (Arm{a}.Fields.schema {{Γ = Γ}})))
      (ys : Bridge.Codecs (S.Layout.telescope (Arm{b}.Fields.schema {{Γ = Γ}}))) (σ : Substitution) where
    open Result.Cases (Arm{a}.Fields.checked {{Γ = Γ}} xs σ) (Arm{b}.Fields.checked {{Γ = Γ}} ys σ) public using (module AfterBoth)"
        ).ok(),
        Target::First => {
            let (path, inputs) = split.kernel()?;
            writeln!(out, "  module Eliminate {{g}} {{Γ : K.Ctx g}} where
    eliminate = {path}.Project.After.eliminate {inputs}
      Arm{a}.selected Arm{b}.selected").ok()
        }
        Target::Direct => {
            writeln!(out, "  module Eliminate {{g k r : Level}} {{Γ : K.Ctx g}} where").ok()?;
            if let Some((path, inputs)) = split.kernel() {
                let origin = formation::family(out, "    ", goal?, "(P.more P.last)", 2)?;
                let args = format!("{inputs}\n      {{k = k}} {{r = r}} {arms} {origin}");
                writeln!(out, "    eliminate = λ F → {path}.Branches.With.After.Realized.checked {args}").ok()?;
                if matches!(split, Split::Cases(..)) {
                    writeln!(out,"    from-fields = λ F → {path}.Branches.FromBranches.After.Realized.checked {args}").ok()?;
                }
            } else {
                let origin = formation::family(out, "    ", goal?, "P.last", 0)?;
                let args = format!("{arms} {{g}} {{k}} {{r}} {{Γ}}");
                match head {
                    Head::Boolean(_) => writeln!(out,
                        "    eliminate = λ F → Branches.Boolean.After.checked {args} {origin}"),
                    Head::Case(..) => writeln!(out,
                        "    eliminate = λ F → Branches.Cases.With.After′.Realized.checked {args}\n      {schemas} {origin}"),
                    _ => return None,
                }.ok()?;
            }
            Some(())
        }
    }
}

fn handler(out: &mut String, r: &Report, n: usize) -> Option<()> {
    r.operands.iter().copied().eq(0..n).then_some(())?;
    writeln!(out,
        "    step : Branches.Handler search-depth query ctor goal\n    step = Branches.handler tt accepted {} refl refl refl refl",
        r.operator?.checked_sub(n)?
    ).ok()
}

fn bridge(
    out: &mut String,
    goal: &signature::Motive,
    layout: &Layout<'_>,
    types: &[Code],
    r: &Report,
) -> Option<()> {
    let n = types.len();
    let op = r.operator?;
    let mut bind = formation::layout(types)?;
    if op < n && r.operands.is_empty() {
        let pos = formation::position(op);
        writeln!(bind,"      module Branch (fs : Bridge.Codecs (S.Layout.telescope schema)) = Bridge.Source.Fields.Select {{fuel = search-depth}} query ctor tt accepted schema fs {op} {pos} refl refl refl using (module After)").ok()?;
    } else if r.operands == [1, 0] {
        matches!(layout.head, Head::Tuple | Head::Record(_)).then_some(())?;
        bind.push_str(&formation::product(goal, types, Some(op.checked_sub(n)?))?);
    } else {
        handler(out, r, n)?;
        if matches!(layout.head, Head::Tuple | Head::Record(_)) {
            bind.push_str(&formation::product(goal, types, None)?);
        }
    }
    out.push_str(&bind);
    Some(())
}

pub(super) fn emit(root: &Path, dir: &Path) {
    // Give each elimination rule an independent Agda interface. This
    // bounds the amount of specialized syntax kept during checking.
    let mut units = BTreeMap::<_, String>::new();
    let mut failures = vec![];
    for &(name, accept) in CASES {
        let src = root
            .join(if accept { "accept" } else { "reject" })
            .join(format!("eliminate-{name}.sp"));
        let source = fs::read_to_string(src).unwrap_or_else(|e| panic!("reading {name}: {e}"));
        if let Some((unit, read)) = group(&source, accept, name) {
            units.entry(unit).or_default().push_str(&read);
        } else {
            failures.push(name);
        }
    }
    assert!(
        failures.is_empty(),
        "unsupported dependent matches or divergent checker traces: {failures:?}"
    );
    let write = |name: &str, src: &str| {
        let mut file = fs::File::create_new(dir.join(format!("{name}.agda"))).unwrap();
        let module = format!("{OPTIONS}\nmodule {name} where\n{src}");
        std::io::Write::write_all(&mut file, module.as_bytes()).unwrap();
    };
    let mut imports = String::new();
    for (unit, source) in units {
        writeln!(imports, "import {unit}").unwrap();
        write(unit, &format!("{PRELUDE}{source}"));
    }
    imports.push_str(EXAMPLES);
    write("ObservedEliminations", &imports);
    eprintln!("Exported {} dependent match groups", CASES.len());
}
