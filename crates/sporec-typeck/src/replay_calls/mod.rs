//! Emit safe Agda obligations for selected first-order calls. No source
//! substring, compiler diagnostic or pretty-printed term enters Agda.
mod readback;
mod source;

use crate::{World, elaborate};
use sporec_parser::{Module, parse};
use std::{collections::BTreeMap, env, fmt::Write, fs, path::PathBuf};

// Compare the checker's public verdict to the proof for this depth.
// The last list element in the depth probe detects a change to it.
const COMPARISON_DEPTH: usize = 48;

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
    Pair(usize, usize),
}

// Numbers are local to one table. In the source table every
// dependency precedes its uses. Core programs have their own table.
#[derive(Default)]
struct Schemas(BTreeMap<String, usize>);

impl Schemas {
    fn register(&mut self, declaration: String) -> usize {
        let n = self.0.len() + 1;
        *self.0.entry(declaration).or_insert(n)
    }

    fn ordered(self) -> Vec<(String, usize)> {
        let mut entries: Vec<_> = self.0.into_iter().collect();
        entries.sort_unstable_by_key(|(_, n)| *n);
        entries
    }
}

#[derive(Default)]
struct Replay {
    schemas: Schemas,
    programs: Schemas,
    definitions: BTreeMap<usize, readback::Observation>,
    libraries: Vec<Vec<(usize, usize)>>,
    examples: String,
    counts: readback::Audit,
    count: usize,
}

impl Replay {
    fn record(&mut self, case: &str, text: &str, callers: &[(&str, Site)]) {
        let module = parse(text).unwrap_or_else(|p| panic!("parse failure in {case}: {p:?}"));
        let mut deps = source::Dependencies::new(&mut self.schemas);
        let inputs: Vec<_> = callers
            .iter()
            .map(|&(name, site)| {
                let caller = &module.items[key(&module, name).expect("missing caller")];
                let query = source::project(&module, caller, site, &mut deps)
                    .unwrap_or_else(|| panic!("unsupported syntax in {case}/{name}"));
                (caller, site, query)
            })
            .collect();

        // Same elaborator as check_package, retaining the Checker to
        // query conversion in the original module and caller context.
        let checked =
            World::package(std::slice::from_ref(&module), &["input".into()]).and_then(elaborate);
        assert_eq!(
            checked.is_ok(),
            case.starts_with("accept/"),
            "verdict changed in {case}: {:?}",
            checked.as_ref().err()
        );
        // The instruction used by callers must come from the same
        // derivation that accounts for the actual, unreduced open body.
        if let Ok(checker) = &checked {
            let library: Vec<_> = deps.resolved().collect();
            for &(pos, n) in &library {
                let decl = &module.items[pos];
                let obs = readback::project(
                    &module,
                    decl,
                    Site::Body,
                    checker,
                    &mut self.programs,
                    &mut self.counts,
                )
                .unwrap_or_else(|| panic!("unsupported definition in {case}/{}", decl.name.node));
                assert!(
                    obs.cutoffs.is_empty(),
                    "limited conversion in definition {n}"
                );
                if let Some(previous) = self.definitions.insert(n, obs) {
                    assert_eq!(
                        previous, self.definitions[&n],
                        "open definition {n} in {case}"
                    );
                }
            }
            self.libraries.push(library);
        }
        let lib = self.libraries.len();
        for (caller, site, query) in inputs {
            let (proof, observation, entries) = match &checked {
                Ok(checker) => readback::project(
                    &module,
                    caller,
                    site,
                    checker,
                    &mut self.programs,
                    &mut self.counts,
                )
                .map(|obs| {
                    (
                        "certificate",
                        format!(" {{o = ({})}}", obs.result),
                        Some(obs),
                    )
                })
                .unwrap_or_else(|| panic!("unsupported core in {case}/{}", caller.name.node)),
                Err(p)
                    if p.file.is_none_or(|file| file == 0)
                        && query.contains(p.span)
                        && matches!(
                            p.code,
                            "ambiguous_argument" | "ambiguous_list" | "type_mismatch"
                        ) =>
                {
                    ("impossible", String::new(), None)
                }
                Err(p) => panic!("unexpected rejection in {case}: {p:?}"),
            };
            self.count += 1;
            let n = self.count;
            // Applying the equality constructor here checks the exact
            // observation once. Re-comparing expanded types of two
            // aliases of the same large derivation is expensive.
            // Give the source arguments names so a client can apply
            // the selected kernel theorem without copying the tree.
            // Opening every Kernel submodule eagerly is expensive.
            let mut cmd = query.rule.to_owned();
            self.examples.push('\n');
            for (name, value) in query.inputs {
                writeln!(self.examples, "{name}{n} = {value}").unwrap();
                write!(cmd, " {name}{n}").unwrap();
            }
            let context = if checked.is_ok() {
                format!(" context{n}")
            } else {
                String::new()
            };
            writeln!(
                self.examples,
                "module Case{n} = {cmd} using (locals; {proof})
context{n} = Case{n}.locals tt
evidence{n} = Case{n}.{proof}{observation} refl{context}"
            )
            .unwrap();
            if let Some(obs) = entries {
                writeln!(self.examples,
                    "audit{n} = A.audit {{h = evidence{n}}} {{parameters = {}}} {{reported = {}}} refl refl
module Links{n} = A.Audit.Links audit{n} lib{lib} refl using (unfold-at)",
                    obs.parameters, obs.labels
                ).unwrap();
                let limit = COMPARISON_DEPTH + usize::from(!obs.cutoffs.is_empty());
                writeln!(
                    self.examples,
                    "depth{n} = A.Audit.fits audit{n} {limit} refl"
                )
                .unwrap();
                for (i, j) in obs.cutoffs {
                    writeln!(self.examples,
                        "module Limit{n}At{i}And{j} = A.Audit.Between audit{n} {i} {j} refl refl using (retry)
retry{n}At{i}And{j} = Limit{n}At{i}And{j}.retry {COMPARISON_DEPTH} {limit} refl refl refl").unwrap();
                }
            }
        }
    }

    fn agda(self) -> String {
        let mut out = "{-# OPTIONS --safe --without-K --two-level #-}
module ObservedCalls where
open import Cartesian.ExpressionFaces
import Cartesian.CallContext as K
import Cartesian.ExpressionCore
import Cartesian.ExpressionAudit as A
import Cartesian.ExpressionDefinition as D
import Inference.Conversion as C
"
        .to_owned();
        for (src, n) in self.schemas.ordered() {
            writeln!(
                out,
                "\nmodule Source{n} = {src}
module Body{n} = Source{n}.CheckedBody tt tt
module Export{n} = Body{n}.Export refl (λ _ → refl) tt
schema{n} : K.Elaborated Export{n}.compiled
schema{n} = K.elaborate Export{n}.compiled"
            )
            .unwrap();
        }
        for (decl, n) in self.programs.ordered() {
            writeln!(out, "\nprogram{n} : Program\nprogram{n} = {decl}").unwrap();
        }
        for (n, obs) in self.definitions {
            writeln!(
                out,
                "\nimage{n} : D.Image
image{n} = ({})
def{n} = Source{n}.Query.certificate {{o = image{n}}} refl Body{n}.locals-ok
binding{n} = Export{n}.publish def{n}
params{n} = A.audit {{h = def{n}}} {{parameters = {}}} {{reported = {}}} refl refl
declDepth{n} = A.Audit.fits params{n} {COMPARISON_DEPTH} refl",
                obs.result, obs.parameters, obs.labels
            )
            .unwrap();
        }
        for (index, entries) in self.libraries.iter().enumerate() {
            let lib = index + 1;
            writeln!(out, "\nlib{lib} : D.Library").unwrap();
            for (pos, n) in entries {
                writeln!(out, "lib{lib} {pos} = hit (image{n} , binding{n})").unwrap();
            }
            writeln!(out, "lib{lib} _ = miss").unwrap();
            for (pos, n) in entries {
                writeln!(out,
                    "module Decl{lib}At{pos} = D.Link.Declared lib{lib} {pos} binding{n} refl using (at-declaration)
module Uses{lib}At{pos} = A.Audit.Links params{n} lib{lib} refl using (unfold-at)").unwrap();
            }
        }
        out.push_str(&self.examples);
        out
    }
}

const CASES: &[(&str, &[(&str, Site)])] = {
    use Site::*;
    &[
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
        (
            "accept/dependent-implicit-tree",
            &[
                ("nested", Body),
                ("convert", Refl),
                ("witnesses", Refl),
                ("indices", Body),
                ("supplied", Body),
                ("repeated", Body),
                ("hinted", Body),
                ("left", Refl),
                ("right", Refl),
                ("face", Body),
                ("dead", Body),
            ],
        ),
        (
            "accept/dependent-implicit-siblings",
            &[
                ("values", Body),
                ("values", Pair(0, 1)),
                ("values", Pair(1, 2)),
                ("proofs", Body),
                ("proofs", Pair(2, 3)),
                ("proofs", Pair(3, 4)),
                ("mixed", Body),
                ("mixed", Pair(0, 1)),
            ],
        ),
        ("reject/dependent-implicit-unused-child", &[("wrong", Body)]),
        ("reject/dependent-implicit-hidden-child", &[("wrong", Body)]),
        (
            "reject/dependent-implicit-nested-witness",
            &[("wrong", Refl)],
        ),
        (
            "reject/dependent-implicit-nested-conversion",
            &[("wrong", Refl)],
        ),
        ("reject/dependent-implicit-nested-face", &[("wrong", Body)]),
        (
            "accept/dependent-implicit-literal-hints",
            &[
                ("later", Body),
                ("earlier", Body),
                ("output", Body),
                ("twice", Body),
                ("annotated", Body),
                ("same", Refl),
                ("inner", Body),
                ("nested", Body),
            ],
        ),
        (
            "reject/dependent-implicit-missing-literal",
            &[("wrong", Body)],
        ),
        (
            "accept/dependent-implicit-proof-values",
            &[
                ("generic", Body),
                ("explicit", Body),
                ("back", Body),
                ("introduced", Body),
                ("higher", Refl),
                ("double", Body),
                ("level", Body),
                ("proofs", Body),
            ],
        ),
        (
            "reject/dependent-implicit-distinct-proofs",
            &[("wrong", Refl)],
        ),
        (
            "accept/dependent-implicit-type-trees",
            &[
                ("annotated", Body),
                ("types", Body),
                ("expected", Body),
                ("supplied", Body),
                ("literal", Body),
                ("proof", Body),
                ("nested", Body),
                ("computed", Body),
                ("typed", Body),
                ("equal_types", Refl),
            ],
        ),
        ("reject/dependent-implicit-type-tree", &[("wrong", Body)]),
        (
            "accept/dependent-implicit-parameter-trees",
            &[
                ("exposed", Body),
                ("returned", Body),
                ("chained", Refl),
                ("diagonal", Body),
                ("unused", Body),
                ("chained", Parameter(3)),
            ],
        ),
        (
            "reject/dependent-implicit-parameter-type",
            &[("wrong", Parameter(2))],
        ),
        (
            "reject/dependent-implicit-parameter-conversion",
            &[("wrong", Refl)],
        ),
        (
            "reject/dependent-implicit-result-annotation",
            &[("wrong", Body)],
        ),
        (
            "reject/dependent-implicit-equation-operand",
            &[("wrong", Refl)],
        ),
        (
            "reject/dependent-implicit-type-conversion",
            &[("wrong", Refl)],
        ),
        (
            "accept/dependent-implicit-list-elements",
            &[
                ("pair", Body),
                ("from_later", Body),
                ("from_output", Body),
                ("nested", Body),
                ("discarded", Body),
                ("types", Body),
                ("both", Refl),
                ("indices", Body),
            ],
        ),
        (
            "reject/dependent-implicit-list-conversion",
            &[("wrong", Refl)],
        ),
        ("reject/dependent-implicit-list-element", &[("wrong", Body)]),
        (
            "accept/dependent-implicit-open-trees",
            &[
                ("behind", Body),
                ("behind", Parameter(2)),
                ("open_ends", Refl),
                ("open_lists", Body),
                ("explicit", Body),
                ("from_implicit", Body),
            ],
        ),
        ("reject/dependent-implicit-open-tree", &[("wrong", Refl)]),
        (
            "accept/dependent-implicit-definition-trees",
            &[
                ("use_open", Body),
                ("equal_end", Refl),
                ("equal_proof", Refl),
                ("equal_blank", Refl),
                ("by_type", Body),
                ("sides", Body),
            ],
        ),
        (
            "reject/dependent-implicit-definition-conversion",
            &[("wrong", Refl)],
        ),
    ]
};

#[test]
#[ignore = "requires a trusted spec checkout and scratch directory via mise run replay:calls"]
fn emit() {
    let root = PathBuf::from(env::var_os("SPORE_SPEC").expect("missing spec checkout"))
        .join("spec/conformance/cases/static");
    let dir = PathBuf::from(env::var_os("SPORE_REPLAY_DIR").expect("missing scratch directory"));
    let mut output = Replay::default();
    for &(case, callers) in CASES {
        let text = fs::read_to_string(root.join(case).with_extension("sp")).expect("missing case");
        output.record(case, &text, callers);
    }
    assert_eq!(output.counts.limited, 0);
    output.record(
        "accept/depth",
        &depth_probe(COMPARISON_DEPTH, "keep(x)"),
        &[("probe", Site::Body)],
    );
    // The second argument is compared with the first and with the
    // enclosing application, which exposes the first argument.
    assert_eq!(output.counts.limited, 2);
    eprintln!(
        "Generated {} expression and {} declaration obligations ({} observed open bodies)",
        output.count,
        output.schemas.0.len(),
        output.definitions.len()
    );
    eprintln!("{:?}", output.counts);
    let mut file = fs::File::create_new(dir.join("ObservedCalls.agda")).unwrap();
    std::io::Write::write_all(&mut file, output.agda().as_bytes()).unwrap();
}

#[test]
fn nested_conversions() {
    let mut replay = Replay::default();
    let src = "fn keep[A: Type@<0>](x: A) -> A { x }
        fn first[A: Type@<0>](x: A, y: A, z: A) -> A { x }
        fn run(x: Int, y: Int) { first(keep(keep(x)), keep(x), keep(y)) }";
    replay.record(
        "accept/tree",
        src,
        &[
            ("run", Site::Body),
            ("run", Site::Pair(0, 1)),
            ("run", Site::Pair(0, 2)),
        ],
    );
    assert!(replay.counts.equal > 0);
    assert!(replay.counts.distinct > 0);
    assert!(replay.counts.different_types > 0);
    let image = replay.agda();
    let mut pairs = image.lines().filter(|line| line.contains(", comparison "));
    assert!(pairs.next().unwrap().contains(" true)} refl"));
    assert!(pairs.next().unwrap().contains(" false)} refl"));
    assert!(pairs.next().is_none());
}

#[test]
fn parameter_indices_survive_renaming() {
    let run = |src| {
        let mut replay = Replay::default();
        replay.record("accept/binders", src, &[("run", Site::Body)]);
        replay.agda()
    };
    let text = "fn keep[A: Type@<0>](x: A) -> A { x }
        fn finish[A: Type@<0>, x: A, y: A](q: Id[A, x, y]) -> A { y }
        fn run(alpha: Int, beta: Int, q: Id[Int, keep(alpha), keep(beta)]) { finish(q) }";
    let same = text.replace("alpha", "left").replace("beta", "right");
    let swapped = text.replace("keep(alpha), keep(beta)", "keep(beta), keep(alpha)");
    let output = run(text);
    assert_eq!(output, run(&same));
    assert_ne!(output, run(&swapped));
}

#[test]
fn rejects_only_errors_in_the_selected_expression() {
    let src = "fn keep[A: Type@<0>](x: A) -> A { x }
        fn run(x: Int, b: Bool) -> Id[Int, keep(x), keep(b)] { refl(x) }";
    let module = parse(src).unwrap();
    let caller = &module.items[1];
    let problem = World::package(std::slice::from_ref(&module), &["input".into()])
        .and_then(elaborate)
        .err()
        .unwrap();
    let query = |site| {
        source::project(
            &module,
            caller,
            site,
            &mut source::Dependencies::new(&mut Schemas::default()),
        )
        .unwrap()
    };
    assert!(query(Site::Body).contains(problem.span));
    assert!(!query(Site::Parameter(0)).contains(problem.span));
}

// Build a comparison in a well-typed body. Only the final item
// needs a head reduction. The preceding tails spend the budget.
fn depth_probe(length: usize, last: &str) -> String {
    let prefix = "x, ".repeat(length - 1);
    format!(
        "fn keep[A: Type@<0>](x: A) -> A {{ x }}
        fn first[A: Type@<0>](x: A, y: A) -> A {{ x }}
        fn probe(x: Int) {{ first([{prefix}{last}], [{prefix}x]) }}"
    )
}

#[test]
fn conversion_depth_is_spent_on_children() {
    let mut replay = Replay::default();
    let mut limited = |n| {
        let before = replay.counts.limited;
        replay.record(
            "accept/depth",
            &depth_probe(n, "keep(x)"),
            &[("probe", Site::Body)],
        );
        replay.counts.limited - before
    };
    assert_eq!(limited(COMPARISON_DEPTH - 1), 0);
    assert_eq!(limited(COMPARISON_DEPTH), 2);
    // An identical suffix is accepted even at depth zero.
    let same = depth_probe(COMPARISON_DEPTH, "x");
    let before = replay.counts.limited;
    replay.record("accept/identical", &same, &[("probe", Site::Body)]);
    assert_eq!(replay.counts.limited, before);
}

#[test]
fn same_instruction_preserves_distinct_definitions() {
    let src = "fn twice[A: Type@<0>](x: A) -> A { keep(keep(x)) }
        fn keep[A: Type@<0>](x: A) -> A { x }
        fn run[A: Type@<0>](x: A) -> A { twice(x) }";
    let mut replay = Replay::default();
    replay.record("accept/definitions", src, &[("run", Site::Body)]);
    // The inner call is only reachable via twice. The declaration
    // preceding keep in the module must follow it in proof order.
    assert_eq!(replay.libraries[0], [(0, 2), (1, 1)]);
    assert_eq!(replay.programs.0.len(), 1);
    assert_eq!(replay.definitions.len(), 2);
    assert_ne!(replay.definitions[&1].result, replay.definitions[&2].result);
}

#[test]
fn cycles_are_outside_the_source_fragment() {
    let src = "fn f[A: Type@<0>](x: A) -> A { g(x) }
        fn g[A: Type@<0>](x: A) -> A { f(x) }";
    let module = parse(src).unwrap();
    assert!(
        source::project(
            &module,
            &module.items[0],
            Site::Body,
            &mut source::Dependencies::new(&mut Schemas::default())
        )
        .is_none()
    );
}

#[test]
fn contextual_literals_and_ordinary_calls_use_different_hints() {
    let run = |case: &str, body: &str| {
        let text = format!(
            "fn keep[A: Type@<0>](x: A) -> A {{ x }}
            fn empty[A: Type@<0>]() -> List[A] {{ [] }}
            fn run() -> List[Int] {{ {body} }}"
        );
        Replay::default().record(case, &text, &[("run", Site::Body)]);
    };
    run("accept/literal", "keep([])");
    run("accept/supplied", "keep[List[Int]](empty())");
    run("reject/ambiguous", "keep(empty())");
}

#[test]
fn side_reuses_the_body_with_each_endpoint_type() {
    let mut replay = Replay::default();
    let src = "fn empty[A: Type@<0>]() -> List[A] { [] }
        fn blank[A: Type@<0>]() -> List[A] { empty[A]() }
        fn f(p: Path[Type@<0>, List[Int], List[Bool]],
            t: @(i, j) -> p@i @[(i = 1 & j = 0) | i = 0 => blank()]) { t }";
    replay.record("accept/wall", src, &[("f", Site::Parameter(1))]);
    let image = replay.agda();
    let rows = image
        .lines()
        .find(|s| s.starts_with("evidence1 ="))
        .unwrap();
    assert_eq!(rows.matches("invoke 1 ").count(), 2);
    let (first, second) = rows.split_once("((0 , false) ∷ [])").unwrap();
    assert!(first.contains("(0 , true) ∷ (1 , false)"));
    assert!(first.contains("(hit (nil bool))"));
    assert!(second.contains("(hit (nil int))"));
    assert!(image.contains("Side side1 using"));
}

#[test]
fn comparison_reads_the_witness_before_reduction() {
    let read = |witness: &str| {
        let mut replay = Replay::default();
        let text = format!(
            "fn keep[A: Type@<0>](x: A) -> A {{ x }}
            fn law(x: Int) -> (keep([x]) ~= [keep(x)]) {{ refl({witness}) }}"
        );
        replay.record("accept/law", &text, &[("law", Site::Refl)]);
        replay.agda()
    };
    let direct = read("[x]");
    let expanded = read("keep[_]([x])");
    let observation = |s: &str| {
        s.lines()
            .find(|l| l.starts_with("evidence1 ="))
            .unwrap()
            .to_owned()
    };
    assert!(expanded.contains("Compare caller1 lhs1 rhs1 witness1"));
    assert!(expanded.contains("witness1 = (apply 0 schema1 (hole omitted)"));
    assert_ne!(observation(&direct), observation(&expanded));
    assert_eq!(observation(&expanded).matches("invoke 0 ").count(), 3);
}

#[test]
fn proof_values_and_type_indices_keep_their_slots() {
    let mut replay = Replay::default();
    let src = "fn keep[A: Type@<0>](x: A) -> A { x }
        fn id(x: Int) -> Type@<0> { keep(x) ~= x }
        fn both(x: Int) -> Id[Int, x, keep(x)] { keep[Id[Int, x, x]](refl(x)) }
        fn empty[A: Type@<0>]() -> List[A] { [] }
        static xs: List[Int] = empty();";
    replay.record(
        "accept/indices",
        src,
        &[("id", Site::Body), ("both", Site::Body), ("xs", Site::Body)],
    );
    let image = replay.agda();
    assert!(image.contains("goal1 = small-universe"));
    assert!(image.contains("input1 = (equation "));
    assert!(image.contains("(self int (local 0))"));
    assert!(image.contains("(hit (nil int))"));
}
