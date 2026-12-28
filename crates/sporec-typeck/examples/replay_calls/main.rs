//! Emit safe Agda obligations for selected first-order calls. No source
//! substring, compiler diagnostic or pretty-printed term enters Agda.
mod readback;
mod source;

use sporec_parser::{Module, parse};
use sporec_typeck::check_package;
use std::{env, fs, path::PathBuf};

fn builtin(n: &str) -> Option<&'static str> {
    match n {
        "Type" => Some("type"),
        "Int" => Some("int"),
        "Bool" => Some("bool"),
        "List" => Some("list"),
        "Id" => Some("id-type"),
        _ => None,
    }
}

fn seq(items: impl Iterator<Item = Option<String>>) -> Option<String> {
    let mut parts = items.collect::<Option<Vec<_>>>()?;
    parts.push("[]".into());
    Some(format!("({})", parts.join(" ∷ ")))
}

fn key(module: &Module, name: &str) -> Option<usize> {
    let mut found = module
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.name.node == name);
    let (pos, _) = found.next()?;
    found.next().is_none().then_some(pos)
}

#[derive(Clone, Copy)]
enum Site {
    Body,
    Parameter(usize),
    Refl,
}

fn main() {
    use Site::*;
    let root = PathBuf::from(
        env::args_os()
            .nth(1)
            .expect("expected static case directory"),
    );
    let mut count = 0;
    let mut schemas = std::collections::BTreeMap::new();
    println!(
        "{{-# OPTIONS --safe --without-K --two-level #-}}
module ObservedCalls where
open import Cartesian.CallReplay
import Cartesian.CallContext as C"
    );
    let cases: &[(&str, &[(&str, Site)])] = &[
        (
            "accept/implicit-result-source",
            &[("xs", Body), ("ys", Body)],
        ),
        (
            "accept/boundary-implicit-result",
            &[("left", Parameter(1)), ("diagonal", Parameter(1))],
        ),
        (
            "accept/dependent-implicit-call",
            &[
                ("inferred", Body),
                ("supplied", Body),
                ("indexed", Body),
                ("partial", Body),
                ("line", Body),
                ("square", Body),
                ("recall_value", Refl),
                ("forward_proof", Refl),
                ("from_input", Body),
                ("other", Body),
                ("last_proof", Refl),
                ("reordered", Body),
                ("earlier", Refl),
                ("implicit_proof", Refl),
            ],
        ),
        ("reject/implicit-missing-context", &[("missing", Body)]),
        ("reject/boundary-implicit-neutral", &[("free", Body)]),
        ("reject/boundary-explicit-result", &[("fixed", Body)]),
        ("reject/dependent-implicit-index", &[("wrong", Body)]),
        ("reject/dependent-implicit-result", &[("wrong", Body)]),
        ("reject/dependent-implicit-conversion", &[("wrong", Refl)]),
        ("reject/dependent-implicit-witness", &[("wrong", Refl)]),
        ("reject/dependent-implicit-supplied", &[("wrong", Body)]),
        (
            "accept/dependent-implicit-endpoints",
            &[
                ("last", Body),
                ("last_value", Refl),
                ("parallel", Refl),
                ("chain", Refl),
                ("mixed", Refl),
                ("reversed", Body),
            ],
        ),
        ("reject/dependent-implicit-orientation", &[("wrong", Body)]),
        ("reject/dependent-implicit-middle", &[("wrong", Body)]),
        ("reject/dependent-implicit-reflection", &[("wrong", Refl)]),
    ];
    for &(case, callers) in cases {
        let text = fs::read_to_string(root.join(case).with_extension("sp")).expect("missing case");
        let module = parse(&text).expect("parse failure");
        let inputs: Vec<_> = callers
            .iter()
            .map(|&(name, site)| {
                let caller = &module.items[key(&module, name).expect("missing caller")];
                let query = source::project(&module, caller, site)
                    .unwrap_or_else(|| panic!("unsupported syntax in {case}/{name}"));
                (caller, site, query)
            })
            .collect();
        let checked = check_package(&["input".into()], std::slice::from_ref(&module));
        assert_eq!(
            checked.is_ok(),
            case.starts_with("accept/"),
            "verdict changed in {case}"
        );
        for (caller, site, query) in inputs {
            // Agda derives the binder structure once per declaration,
            // before seeing the caller, inputs or expected result.
            let next = schemas.len() + 1;
            let n = *schemas.entry(query.declaration).or_insert_with_key(|decl| {
                println!("\nprogram{next} : Program\nprogram{next} = {decl}");
                // Bind the checked declaration once. A module alias would
                // specialize every nested theorem for the entire telescope.
                println!(
                    "schema{next} : C.Elaborated program{next}\nschema{next} = C.elaborate program{next}"
                );
                next
            });
            let observed = match &checked {
                Ok(report) => readback::project(&module, caller, site, report)
                    .map(|value| format!("hit ({value})"))
                    .unwrap_or_else(|| panic!("unsupported core in {case}/{}", caller.name.node)),
                Err(p)
                    if p.span.start >= query.span.start
                        && p.span.end <= query.span.end
                        && matches!(p.code, "ambiguous_argument" | "type_mismatch") =>
                {
                    "miss".into()
                }
                Err(p) => panic!("unexpected rejection in {case}: {p:?}"),
            };
            count += 1;
            // Extract the typing derivation or its refutation from the
            // equality. The test never supplies such a derivation to Agda.
            let (proof, names) = if checked.is_ok() {
                ("verified", "verified; module Kernel")
            } else {
                ("impossible", "impossible")
            };
            println!(
                "\nmodule Case{count} = {} program{n} {} using (locals; replay; {names})",
                query.scope, query.application
            );
            // A malformed caller must not count as rejection of the call.
            println!("context{count} = Case{count}.locals tt");
            println!("example{count} : Case{count}.replay ≡ {observed}\nexample{count} = refl");
            println!("evidence{count} = Case{count}.{proof} example{count}");
            if checked.is_ok() {
                // The trace ties each solution to the same observed row.
                // Instantiate the declaration's readback theorem on it.
                println!(
                    "module Core{count} = Case{count}.Kernel ⦃ C.Elaborated.schema schema{n} _ ⦄ example{count} context{count} using (source-trace)"
                );
                println!(
                    "normal{count} : C.Elaborated.Exact schema{n} Core{count}.source-trace\nnormal{count} = C.Elaborated.exact schema{n} Core{count}.source-trace"
                );
            }
        }
    }
    eprintln!(
        "Generated {count} call and {} declaration obligations",
        schemas.len()
    );
}
