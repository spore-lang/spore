use sporec_driver::{CheckFailure, NextFiles, source_file};
use sporec_parser::next::parse;

fn check(source: &str) -> NextFiles {
    NextFiles::from_sources(vec![source_file("sample.sp", source)])
        .unwrap_or_else(|e| panic!("{e}"))
}
fn reject(source: &str, code: &str) {
    let Err(CheckFailure::Diagnostics { diagnostics, .. }) =
        NextFiles::from_sources(vec![source_file("sample.sp", source)])
    else {
        panic!("expected {code}: {source}");
    };
    assert_eq!(diagnostics[0].code, code, "{diagnostics:?}");
}
const TICK: &str = "effect Tick { fn tick() -> Int; }";
fn tick(source: &str) -> String {
    format!("{TICK}\n{source}")
}

#[test]
fn arrows_associate_right_and_keep_their_own_effects() {
    let alias = |ty: &str| {
        parse(&format!("static F = {ty};"))
            .unwrap()
            .aliases
            .remove(0)
            .1
    };
    assert_eq!(
        alias("Int -[A]-> Bool -[B]-> Int"),
        alias("Int -[A]-> (Bool -[B]-> Int)")
    );
    assert_ne!(
        alias("Int -[A]-> Bool -> Int"),
        alias("Int -> Bool -[A]-> Int")
    );
    assert_eq!(alias("Int -[]-> Bool"), alias("Int -> Bool"));
    for bad in [
        "fn x() - [A]-> Int { 0 }",
        "fn x() -[A] -> Int { 0 }",
        "fn x() -> Int uses [A] { 0 }",
        "effect E {fn x() -[]-> Int;}",
        "effect E {fn x() -> Int {0}}",
        "axiom fn x(n: Nat) -> Int decreases n;",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn warnings_belong_only_to_explicit_outer_definition_arrows() {
    let source = tick(
        r#"
        fn fixed() -[Tick, Diverge, Tick]-> Int { 4 }
        fn keep(f: () -[Tick]-> Int) -> (() -[Tick]-> Int) { f }
        type Box { field run: () -[Tick]-> Int; method value() -[Tick]-> Int = 0;  }
        static Action = () -[Tick]-> Int;
        axiom fn outside() -[Tick]-> Int;
        fn inferred() { perform Tick.tick() }
        fn closure() -> Action { () => 3 }
        fn caller() -[Tick, Diverge]-> Int { fixed() }
    "#,
    );
    let program = check(&source);
    let spans: Vec<_> = program
        .warnings
        .iter()
        .map(|w| {
            assert_eq!(w.code, "unused_effect");
            &source[w.primary_span.as_ref().unwrap().byte_range().unwrap()]
        })
        .collect();
    assert_eq!(spans, ["Tick", "Diverge", "Tick"]);
    assert_eq!(
        program.warnings[0]
            .primary_span
            .as_ref()
            .unwrap()
            .byte_range()
            .unwrap()
            .start,
        source.find("[Tick").unwrap() + 1
    );
    assert!(program.warnings[2].message.contains("Box.value"));
    assert_eq!(
        program.signatures["inferred"].to_string(),
        "() -[Tick]-> Int"
    );
    assert!(program.signatures["fixed"].to_string().contains("Diverge"));
}
#[test]
fn callbacks_use_the_union_of_minimal_rows_even_when_evaluating_arguments() {
    let program = check(&tick(
        r#"
        effect Read { fn read() -> Int; }
        fn both[E: Effects](f: () -[E]-> Int,g: () -[E]-> Int) -[E]-> Int { f()+g() }
        fn add(a:Int,b:Int) -> Int {a+b}
        fn work() { both(() => perform Tick.tick(), () => perform Read.read()) }
        fn sum() { add(perform Tick.tick(), perform Read.read()) }
        fn again() -[Diverge]-> Int {again()}
        fn later() { both(again, () => 1) }
        fn make() -[Tick]-> (() -[Read]-> Int) { let x = perform Tick.tick(); () => x + perform Read.read() }
        fn force() { make()() }
    "#,
    ));
    for n in ["work", "sum", "force"] {
        assert_eq!(program.signatures[n].to_string(), "() -[Read, Tick]-> Int");
    }
    assert_eq!(
        program.signatures["later"].to_string(),
        "() -[Diverge]-> Int"
    );
    assert!(program.warnings.is_empty());
    reject(
        &tick(
            "fn go[E: Effects,F: Effects](f: () -[E,F]-> Int) -[E,F]-> Int {f()} fn x(){go(() => perform Tick.tick())}",
        ),
        "ambiguous_effect",
    );
}
#[test]
fn function_variance_preserves_latent_effects() {
    check(&tick(
        "fn use_it(f: () -[Tick]-> Int) -[Tick]-> Int { f() } fn pure() -> Int { 0 } fn ok() -[Tick]-> Int { use_it(pure) }",
    ));
    reject(
        &tick(
            "fn use_it(f: () -> Int) -> Int { f() } fn bad() -> Int { use_it(() => perform Tick.tick()) }",
        ),
        "type_mismatch",
    );
    reject(
        &tick("fn pure() -> Int {perform Tick.tick()}"),
        "undeclared_effect",
    );
}
#[test]
fn instances_are_distinct_and_operation_types_are_instantiated() {
    let state = r#"effect Cell[T: Type] {fn load() -> T; fn put(x:T) -> T;}"#;
    let program = check(&format!(
        r#"{state}
        fn main() -> Int {{
            handle {{perform Cell[Int].put(perform Cell[Int].load())}} with {{
                on Cell[Int].load() => 10, on Cell[Int].put(let x) => x+2
            }}
        }}"#
    ));
    assert_eq!(program.run().unwrap(), "12");
    reject(
        &format!("{state} fn x() -[Cell[Bool]]-> Int {{perform Cell[Int].load()}}"),
        "undeclared_effect",
    );
    reject(
        &format!("{state} fn x() -[Cell[Bool]]-> Bool {{perform Cell[Bool].put(1)}}"),
        "type_mismatch",
    );
    reject(
        "effect Counter {fn read() -> Int;fn read() -> Bool;}",
        "duplicate_operation",
    );
    reject("effect Diverge {fn halt() -> Int;}", "duplicate_name");
    reject(
        "fn x() -[Diverge]-> Int {perform Diverge.halt()}",
        "invalid_operation",
    );
}
#[test]
fn index_substitution_does_not_replay_effectful_calls() {
    check(
        r#"
        type Item[key:Str];
        effect Fetch {fn read(x:Str) -> Item[x];}
        fn load(name:Str) -[Fetch]-> Item[name] {perform Fetch.read(name)}
    "#,
    );
    reject(
        &tick(
            "type Item[key:Int]; fn read() -[Tick]-> Int {perform Tick.tick()} fn bad(x:Item[read()]) -> Unit {()}",
        ),
        "effectful_index",
    );
}
#[test]
fn structural_recursion_warns_but_ordinary_recursion_needs_permission() {
    let program = check(
        r#"
        fn count(n:Nat) -[Diverge]-> Int decreases n {
            match n { Nat.Zero {} => 0, Nat.Succ {previous: let p} => count(p)+1 }
        }
        fn spin(n:Nat) -[Diverge]-> Int {spin(n)}
        fn main() -[Diverge]-> Int {count(Nat.Succ {previous: Nat.Zero {}})}
    "#,
    );
    assert_eq!(program.warnings.len(), 1);
    assert!(program.warnings[0].message.contains("count"));
    assert_eq!(program.run().unwrap(), "1");
    reject("fn spin() -> Int {spin()}", "undeclared_effect");
    reject(
        "fn spin(n:Nat) -[Diverge]-> Int decreases n { spin(n) }",
        "invalid_decreases",
    );
    reject(
        "fn spin(n:Int) -[Diverge]-> Int decreases n { spin(n-1) }",
        "invalid_decreases",
    );
}
#[test]
fn prove_every_repeatable_parameter_path_not_just_one_local_descent() {
    let group = r#"
        fn left(a:Nat,b:Nat) -[Diverge]-> Int {
            match a {Nat.Zero {} => 0,Nat.Succ {previous: let p} => right(b,p)}
        }
        fn right(a:Nat,b:Nat) -[Diverge]-> Int { left(b,a) }
    "#;
    assert_eq!(check(group).warnings.len(), 2);
    assert!(
        check(&group.replace("left(b,a)", "left(a,a)"))
            .warnings
            .is_empty()
    );
    let hidden_reset = group.replace("right(b,p)", "{let p = a; right(b,p)}");
    assert!(check(&hidden_reset).warnings.is_empty());
}
#[test]
fn lexicographic_measures_and_external_divergence_are_independent() {
    let program = check(
        r#"
        fn spin() -[Diverge]-> Int {spin()}
        fn walk(n:Nat,m:Nat) -[Diverge]-> Int decreases (n,m) {
            match m {Nat.Zero {} => spin(), Nat.Succ {previous: let p} => walk(n,p)}
        }
    "#,
    );
    assert!(program.warnings.is_empty());
    reject(
        "fn go(a:Nat,b:Nat) -> Int decreases (a,b) {match b {Nat.Zero {} => 0, Nat.Succ {previous: let p} => go(b,p)}}",
        "invalid_decreases",
    );
}
#[test]
fn solve_recursive_effects_without_relying_on_the_declared_rows() {
    let src = tick(
        r#"
        fn a(n:Nat) -[Tick,Diverge]-> Int { b(n) }
        fn b(n:Nat) -[Tick,Diverge]-> Int {
            match n {Nat.Zero {} => perform Tick.tick(),Nat.Succ {previous: let p} => a(p)}
        }
    "#,
    );
    let result = check(&src);
    assert_eq!(result.warnings.len(), 2);
    assert!(
        result
            .warnings
            .iter()
            .all(|d| d.message.contains("Diverge"))
    );
    assert_eq!(
        check(&src.replace("perform Tick.tick()", "0"))
            .warnings
            .len(),
        4
    );
}
#[test]
fn abort_resumption_and_implicit_reply_have_different_control_flow() {
    for (arm, expected) in [
        ("=> 6", "17"),
        ("resume _ => 6", "6"),
        ("resume k => k(6)+2", "19"),
    ] {
        let source = tick(&format!(
            "static answer:Int=handle {{perform Tick.tick()+1}} with {{on Tick.tick() {arm},return(let x)=>x+10}};"
        ));
        assert_eq!(check(&source).run().unwrap(), expected);
    }
}
#[test]
fn resumption_reinstalls_nested_handlers_and_can_change_answer_type() {
    let source = tick(
        r#"
        effect Read {fn get() -> Int;}
        fn main() -> Bool {
            handle {
                handle {perform Tick.tick() + perform Read.get() + perform Tick.tick()} with {
                    on Read.get() => 6
                }
            } with {
                on Tick.tick() resume k => k(2),
                return(let n) => n == 10
            }
        }
    "#,
    );
    assert_eq!(check(&source).run().unwrap(), "true");
}
#[test]
fn arm_requests_escape_to_the_next_handler_and_return_is_not_reapplied() {
    let source = tick(
        r#"
        fn relay() -[Tick]-> Int {
            handle {perform Tick.tick()} with {on Tick.tick() => perform Tick.tick()+1}
        }
        fn main() -> Int { handle {relay()} with {on Tick.tick() => 8} }
    "#,
    );
    let p = check(&source);
    assert!(p.warnings.is_empty());
    assert_eq!(p.run().unwrap(), "9");
    let local = check(&source.replace("=> perform Tick.tick()+1", "=> 7"));
    assert_eq!(local.warnings.len(), 1);
}
#[test]
fn continuations_are_affine_and_scoped_to_the_arm() {
    let program = |body: &str| {
        tick(&format!(
            "fn main() -> Int {{handle {{perform Tick.tick()}} with {{on Tick.tick() resume k => {body}}}}}"
        ))
    };
    assert_eq!(
        check(&program("if true {k(1)} else {k(2)}")).run().unwrap(),
        "1"
    );
    reject(&program("k(1)+k(2)"), "resume_twice");
    reject(&program("k(k(1))"), "resume_twice");
    reject(&program("{let f = k; f(3)}"), "resume_escape");
    reject(&program("{let f = () => k(1); f()}"), "resume_escape");
    reject(&program("k(true)"), "type_mismatch");
}
#[test]
fn reject_incomplete_duplicate_and_divergence_handlers() {
    reject(
        "effect E {fn x() -> Int; fn y() -> Int;} fn main() -> Int {handle {perform E.x()} with {on E.x()=>1}}",
        "incomplete_handler",
    );
    reject(
        &tick(
            "fn main() -> Int {handle {perform Tick.tick()} with {on Tick.tick()=>1,on Tick.tick()=>2}}",
        ),
        "duplicate_operation",
    );
    reject(
        "fn main() -> Int {handle {1} with {on Diverge.stop()=>1}}",
        "invalid_operation",
    );
}
#[test]
fn a_once_resumed_request_can_still_generate_an_infinite_tree() {
    let src = r#"
        static Tail = () -[Stream]-> Int;
        effect Stream {fn pull() -> Tail;}
        fn step() -[Stream]-> Int {perform Stream.pull()()}
        fn main() -> Int {handle {step()} with {on Stream.pull() resume k => k(step)}}
    "#;
    reject(src, "undeclared_effect");
    assert!(
        check(&src.replace("main() ->", "main() -[Diverge]->"))
            .warnings
            .is_empty()
    );
}
#[test]
fn type_errors_and_missing_evidence_never_turn_into_unused_warnings() {
    reject(
        &tick("fn go() -[Tick]-> Int { unknown() }"),
        "unknown_value",
    );
    reject(&tick("fn go() -[Tick]-> Int { true }"), "type_mismatch");
    reject(&tick("fn go() -[Missing]-> Int { 0 }"), "unknown_effect");
}

#[test]
fn constructing_a_closure_does_not_execute_its_recursive_body() {
    let p = check("fn build() -[Diverge]-> (() -[Diverge]-> Int) { () => build()() }");
    assert_eq!(p.warnings.len(), 1);
    assert!(p.warnings[0].message.contains("build"));
    reject(
        "fn build() -> (() -> Int) { () => build()() }",
        "type_mismatch",
    );
    let p = check(
        "fn spin() -[Diverge]-> Int {spin()} fn delayed() -[Diverge]-> (() -[Diverge]-> Int) { () => spin() }",
    );
    assert_eq!(p.warnings.len(), 1);
    assert!(p.warnings[0].message.contains("delayed"));
}

#[test]
fn infer_rows_for_recursive_results_constrained_by_a_branch() {
    let p = check(
        r#"
        fn depth(n: Nat) {match n {Nat.Zero {} => 0,Nat.Succ {previous: let p} => depth(p)+1}}
        fn retry(stop: Bool) {if stop {0} else {retry(stop)}}
    "#,
    );
    assert_eq!(p.signatures["depth"].to_string(), "Nat -> Int");
    assert_eq!(p.signatures["retry"].to_string(), "Bool -[Diverge]-> Int");
    assert!(p.warnings.is_empty());
}

#[test]
fn keep_type_parameters_and_effect_set_binders_distinct() {
    reject(
        "effect Bad[T: Type] {fn x() -> (() -[T]-> Int);}",
        "unknown_effect",
    );
    reject("axiom fn bad[E: Effects]() -> E;", "unknown_type");
    check("fn perform(handle:Int) -> Int { handle } fn main() -> Int {perform(1)}");
}

#[test]
fn forward_signatures_keep_their_contract_without_owning_a_warning() {
    let p = check(&tick(
        r#"
        fn sample() -[Tick]-> Int;
        fn sample() { 9 }
        fn main() -> Int { handle {sample()} with {on Tick.tick() => 2} }
    "#,
    ));
    assert!(p.warnings.is_empty());
    assert_eq!(p.signatures["sample"].to_string(), "() -[Tick]-> Int");
    assert_eq!(p.run().unwrap(), "9");
    let p = check(&tick(
        "fn sample() -[Tick]-> Int {9} fn sample() -[Tick]-> Int;",
    ));
    assert_eq!(p.warnings.len(), 1);
    assert_eq!(
        p.warnings[0].primary_span.as_ref().unwrap().range.start.col,
        15
    );
    reject(
        &tick("fn x() -> Int; fn x() {perform Tick.tick()}"),
        "undeclared_effect",
    );
    reject("fn x() -> Int;", "missing_definition");
    reject(
        "fn x() -> Int; fn x() -> Bool {true}",
        "incompatible_signature",
    );
    reject(
        "pub fn x() -> Int; fn x() -> Int {1}",
        "incompatible_signature",
    );
    reject("primitive fn x() -> Int;", "unknown_primitive");
}

#[test]
fn require_results_and_method_bodies_and_keep_contextual_names() {
    for src in [
        "fn x() {}",
        "fn f() { let n = 1; }",
        "type T {method read() -> Int;}",
        "fn x(){handle {1} with {}}",
        "static _ = 1;",
        "static field = 1;",
        "static when = 2;",
        "static cases = 1;",
        "static axiom = 1;",
    ] {
        assert!(parse(src).is_err(), "{src}");
    }
    let p = check(
        "# comment with a quote \" and braces {}\nfn resume(_: Int) -> Int { 8 }\nfn main() -> Int {resume(1)}",
    );
    assert_eq!(p.run().unwrap(), "8");
}
