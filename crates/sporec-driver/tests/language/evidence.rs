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
fn a_false_condition_can_supply_empty_without_an_intermediate_binding() {
    assert_eq!(
        run("fn main() -> Int {
            if h: false { let e: Empty = _; match e {} } else { 7 }
        }"),
        "7"
    );
    check("fn f() -> Int { if h: 3 < 3 { let e: Empty = _; 9 } else { 7 } }");
    check("static Never = Empty; fn g() -> Int { if false { let e: Never = _; 1 } else { 2 } }");
    reject("fn missing() -> Empty { _ }", "missing_evidence");
    reject(
        "fn hidden(erased h: Empty) -> Empty { _ }",
        "missing_evidence",
    );
    reject(
        "fn bad(p: Empty) -> Int { if h: false { let e: Empty = _; 1 } else { 2 } }",
        "ambiguous_evidence",
    );
}

#[test]
fn a_contradiction_cannot_make_zero_a_divisor() {
    check(
        "fn divide(a: Int, b: Refined[Int, _ => Empty]) -> Int { a }
         fn f() -> Int { if false { divide(7, 0) } else { 1 } }",
    );
    for body in [
        "if false { 1 / 0 } else { 1 }",
        "if h: false { let e: Empty = h; 1 % 0 } else { 1 }",
        "let d = 0; if h: Int.is_nonzero(d) { 1 / d } else { 1 }",
        "if h: false { let d: Int when Int.is_nonzero(self) = 0; 1 / d } else { 1 }",
        "let n = 1; let a = n; let b = { a }; if false { 1 / (b - b) } else { 1 }",
        "if h: false { Int.divide(1, Int.NonZero { value: 0, valid: h }) } else { 1 }",
        "let rem = Int.remainder; if h: false { rem(1, 0) } else { 1 }",
    ] {
        reject(&format!("fn bad() -> Int {{ {body} }}"), "missing_evidence");
    }
}

#[test]
fn pure_blocks_do_not_duplicate_a_branch_proof() {
    assert_eq!(
        run("fn quotient(d: Int) -> Int {
            if Int.is_nonzero(d) {
                let h: when (Int.is_nonzero(d)) = _;
                let e = { h };
                let same: (e ~= h) = refl(h);
                12 / d
            } else { 9 }
        }
        fn remainder(d: Int) -> Int {
            match d {
                let k when Int.is_nonzero(k) => {
                    let h: when (Int.is_nonzero(k)) = _;
                    let e: when (Int.is_nonzero(k)) = { let copy = h; _ };
                    14 % k
                },
                _ => 7
            }
        }
        static main = (quotient(0), quotient(3), remainder(0), remainder(3));"),
        "(9, 4, 7, 2)"
    );
    reject(
        "fn bad(d: Int, p: when (Int.is_nonzero(d)), q: when (Int.is_nonzero(d))) -> Int {
            let e = { p }; 12 / d
        }",
        "ambiguous_evidence",
    );
}

#[test]
fn nonzero_guards_use_only_the_tested_value_and_the_selected_branch() {
    for body in [
        "if y != 0 { 12 / y } else { 9 }",
        "if y == 0 { 9 } else { 12 / y }",
        "if 0 = y { 9 } else { 12 / y }",
        "if Int.is_nonzero(y) { 12 / y } else { 9 }",
    ] {
        assert_eq!(
            run(&format!(
                "fn div(y: Int) -> Int {{ {body} }} static main = (div(0), div(3));"
            )),
            "(9, 4)"
        );
    }
    assert_eq!(
        run(
            "fn next(r: Ref[Int]) ~> Int { Ref.set(r, Ref.get(r) + 1); 3 }
             fn main() ~> Int {
                 let r = Ref.new(0);
                 let y = next(r);
                 let n = if y != 0 { 14 % y } else { 9 };
                 Ref.get(r) * 10 + n
             }"
        ),
        "12"
    );
    for guard in ["x != 0", "y != 1", "y == 0", "y > 0", "x != 0, y == 0"] {
        reject(
            &format!("fn bad(x: Int, y: Int) -> Int {{ if {guard} {{ 12 / y }} else {{ 0 }} }}"),
            "missing_evidence",
        );
    }
    reject(
        "fn bad(x:Int, y:Int) -> Int { if x == 0, y == 0 { 0 } else { 12 / y } }",
        "missing_evidence",
    );
}

#[test]
fn evidence_conversions_preserve_polarity_and_premises() {
    check(
        r#"
        fn invert(b:Bool) -> Bool { if b { false } else { true } }
        fn intro(b:Bool, h:when(b) -> Empty) -> when(invert(b)) { _ }
        fn elim(b:Bool, h:when(invert(b))) -> (when(b) -> Empty) { _ }
        fn double(b:Bool, h:when(invert(b)) -> Empty) -> when(b) { _ }
        fn nested(b:Bool, h:when(invert(b)) -> Empty) -> when(invert(invert(b))) { _ }
        fn opposite(b:Bool, h:when(b)) -> (when(invert(b)) -> Empty) { _ }
        fn by_pattern(y:Int, h:when(7 = y)) -> when(Int.same(y,7)) { _ }
        fn by_test(y:Int, h:when(y == 7)) -> when(7 = y) { _ }
        fn by_refutation(y:Int, h:when(7 = y) -> Empty) -> (when(y == 7) -> Empty) { _ }
        fn not_both(a:Bool,b:Bool) -> Bool { if a,b {false} else {true} }
        fn group(a:Bool,b:Bool,h:when(not_both(a,b))) -> when(a,b) -> Empty { _ }
        fn use_both(b:Bool,y:Int,p:when(b),n:when(y == 0) -> Empty) -> when(b,Int.is_nonzero(y)) { _ }
        fn extract(b:Bool,y:Int,h:when(b,y != 0)) -> Int { 1 / y }
        fn conflict(y:Int,h:when(y == 7),n:when(7 = y) -> Empty) -> Empty { _ }
        fn reverse(y:Int,h:when(7 = y),n:when(y == 7) -> Empty) -> Empty { _ }
        fn opposite_facts(b:Bool,p:when(b),n:when(invert(b))) -> Empty { _ }
        type Divisor { pub field y:Int; pub field ok:when(y != 0); }
        fn projected(d:Divisor) -> Int { 1 / d.y }
        fn direct(b:Bool,p:when(invert(b)),n:when(invert(b)) -> Empty) -> Empty { _ }
    "#,
    );
    reject(
        "fn take(b:Bool,p:when(b) -> Empty) -> Int { 0 }
         fn bad(b:Bool,erased h:when(if b {false} else {true})) -> Int { take(b, _) }",
        "missing_evidence",
    );
    reject(
        "fn same(y:Int,k:Int) -> Bool { false }
         fn bad(y:Int) -> Int { if same(y,0) { 0 } else { 1 / y } }",
        "missing_evidence",
    );
    reject(
        "fn bad(y:Int, h:when(y == 7)) -> when(7 = y) { h }",
        "type_mismatch",
    );
    reject(
        "fn bad(y:Int, h:when(y == 7)) -> when(8 = y) { _ }",
        "missing_evidence",
    );
    reject(
        "fn bad(y:Int, h:when(y != 0), k:when(y != 0)) -> Int { 1 / y }",
        "ambiguous_evidence",
    );
    reject(
        "axiom static lie: when(0 == 0) -> Empty;
            fn divide(y:Int, erased h:when(y == 0) -> Empty) -> Int { 12 / y }
            static main = divide(0, lie);",
        "unproved_precondition",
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
