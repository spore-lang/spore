use super::*;

const TEST: &str = r#"
    fn before(log: Ref[Int], n:Int) ~> Bool {
        Ref.set(log, 10*Ref.get(log)+n); n < 2
    }
    fn body(a:Bool, h:when(a)) -> Int { 4 }
"#;

fn observe_condition(term: &str) -> String {
    run(&format!(
        "{TEST}
        fn main() ~> Int {{
            let log = Ref.new(0);
            let result = {{ {term} }};
            10*Ref.get(log)+result
        }}"
    ))
}

#[test]
fn a_named_test_proves_a_fact_about_the_saved_answer() {
    assert_eq!(
        observe_condition("if seen: before(log,1) {body(true,seen)}else{0}"),
        "14"
    );
    assert_eq!(
        observe_condition("if seen: (before(log,1),true) {let proof=seen;4}else{0}"),
        "14"
    );
    assert_eq!(
        observe_condition("if seen: before(log,2) {4}else{let denied=seen;0}"),
        "20"
    );
    reject(
        &format!(
            "{TEST} fn bad(log:Ref[Int]) ~> Int {{ if seen: (true,before(log,2)) {{4}}else{{0}} }}"
        ),
        "effectful_index",
    );
    reject(
        &format!(
            "{TEST} fn bad(log:Ref[Int]) ~> Unit {{ let escape=if seen: before(log,1) {{seen}}else{{()}}; () }}"
        ),
        "escaping_index",
    );
}

#[test]
fn only_reached_subjects_run_and_in_source_order() {
    assert_eq!(
        observe_condition("if before(log,1),before(log,2),before(log,3) {1}else{4}"),
        "124"
    );
    assert_eq!(
        observe_condition("if a: before(log,1) {if b: before(log,2) {1}else{2}}else{3}"),
        "122"
    );
}

#[test]
fn evidence_comes_from_the_observed_field_chain() {
    let inner = "type Inner { pub field ok: Bool; pub field proof: when(ok); }";
    let outer = "type Outer { pub field inner: Inner; }";
    let use_it = "fn holds(x:Outer) -> when(x.inner.ok) { _ }";
    let entry = "static main=holds(Outer {inner:Inner { ok:true, proof:() }});";
    assert_eq!(run(&format!("{inner}{outer}{use_it}{entry}")), "()");
    check(&format!(
        "{inner}{outer} fn test(x:Outer)->Bool {{ x.inner.ok }}
        fn through(x:Outer) -> when(test(x)) {{ _ }}"
    ));
    let duplicate = "type Outer { pub field inner:Inner; pub field too: when(inner.ok); }";
    reject(&format!("{inner}{duplicate}{use_it}"), "ambiguous_evidence");
    check(&format!(
        "{inner}{duplicate} fn use(x:Outer,h:when(x.inner.ok)) -> when(x.inner.ok) {{ _ }}"
    ));
    reject(
        "type Noise[b:Bool] { pub field proof: when(b); }
        fn bad(b:Bool,x:Noise[b]) -> when(b) { _ }",
        "missing_evidence",
    );
    reject(
        "type Noise[b:Bool] { pub field item: Bool; pub field proof: when(b); }
        fn bad(b:Bool,x:Noise[b],h:when(x.item)) -> when(x.item,b) { _ }",
        "missing_evidence",
    );
}

#[test]
fn contradiction_search_checks_the_complete_condition_and_uniqueness() {
    check("fn absurd(x:Empty) -> Empty { _ }");
    check("fn combine(a:Bool,b:Bool,l:when(a),r:when(b),no:when(a,b) -> Empty) -> Empty { _ }");
    check("fn extract(a:Bool,b:Bool,both:when(a,b),no:when(a) -> Empty) -> Empty { _ }");
    reject(
        "fn bad(a:Bool,b:Bool,no:when(a,b)->Empty) -> when(a)->Empty { _ }",
        "missing_evidence",
    );
    reject(
        "fn bad[A](k:A -> Empty) -> A -> Empty { _ }",
        "unsolved_hole",
    );
    reject(
        "fn bad(b:Bool,h:when(b),n:when(b)->Empty,m:when(b)->Empty) -> Empty { _ }",
        "ambiguous_evidence",
    );
    reject(
        "fn bad(b:Bool,h:when(b),k:when(b)) -> when(b) { _ }",
        "ambiguous_evidence",
    );
}

#[test]
fn decision_decomposition_uses_the_actual_tree_and_terminates() {
    check(
        "fn assertion(x:Bool) -> Type { if x { Unit } else { Empty } }
           fn use(x:Bool,h:assertion(x)) -> when(x) { _ }",
    );
    reject(
        "fn invert(x:Bool) -> Bool { if x {false}else{true} }
            fn wrong(x:Bool,h:when(invert(x))) -> when(x) { _ }",
        "missing_evidence",
    );
    let decision = format!("{}true{}", "if b {".repeat(50), "}else{false}".repeat(50));
    check(&format!(
        "fn nested(b:Bool,h:when(b)) -> when({decision}) {{ _ }}"
    ));
}
