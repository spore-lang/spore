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
    assert_eq!(
        observe_condition("if seen: (false,before(log,2)) {4}else{let denied=seen;0}"),
        "20"
    );
    reject(
        &format!(
            "{TEST} fn bad(log:Ref[Int]) ~> Unit {{ let escape=if seen: before(log,1) {{seen}}else{{()}}; () }}"
        ),
        "escaping_index",
    );
}

#[test]
fn the_whole_subject_runs_before_the_selected_branch() {
    assert_eq!(
        observe_condition("if before(log,1),before(log,2),before(log,3) {1}else{4}"),
        "1234"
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
    check(&format!("{inner}{duplicate}{use_it}"));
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
fn contradiction_search_checks_the_complete_condition_and_accepts_alternatives() {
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
    check("fn conflict(b:Bool,h:when(b),n:when(b)->Empty,m:when(b)->Empty) -> Empty { _ }");
    check("fn pick(b:Bool,h:when(b),k:when(b)) -> when(b) { _ }");
}

#[test]
fn checking_a_saved_condition_keeps_its_original_decision() {
    // A neutral decision can still be compared with another spelling
    // of the same input. Its positive premise must not erase the input.
    let aliases = "fn keep(i: Int) -> Int { i }
        fn valid(i: Int) -> Bool { match i { 0 => false, _ => true, } }
        fn proof(i: Int, j: Int) -> Int {
            let a = keep(i);
            let b = keep(a);
            if h: valid(b) {
                let _: when (valid(keep(a))) = h;
                1
            } else { 0 }
        }";
    check(aliases);
    reject(
        &aliases.replace("valid(keep(a))", "valid(keep(j))"),
        "type_mismatch",
    );

    // Even the successful arm of an impossible test must be checked.
    // Its bound proof has type Empty because the condition computes.
    let known = "fn absurd(erased e: Empty) -> Int { match e {} }
        type Switch { pub field on: Bool; }
        fn wrap(b: Bool) -> Switch { Switch { on: b } }
        fn smaller(x: Int) -> Bool { match x { 2 => false, _ => true, } }
        fn main() -> Int {
            if h: wrap(smaller(2)).on { absurd(h) } else { 7 }
        }";
    check(known);
    reject(&known.replace("smaller(2)", "smaller(1)"), "type_mismatch");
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
    check("fn choose(p: Empty) -> Int { if h: false { let e: Empty = _; 1 } else { 2 } }");
}

#[test]
fn division_uses_the_same_premise_as_other_refinements() {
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
        assert_eq!(run(&format!("fn main() -> Int {{ {body} }}")), "1");
    }
    reject("fn bad() -> Int { 1 / 0 }", "missing_evidence");
    reject(
        "axiom static fake: Empty; static main = Int.divide(1, Int.NonZero {value: 0, valid: fake});",
        "unproved_precondition",
    );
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
    check(
        "fn multiple(d: Int, p: when (Int.is_nonzero(d)), q: when (Int.is_nonzero(d))) -> Int {
            let e = { p }; 12 / d
        }",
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
fn transparent_decisions_keep_their_identity() {
    check("fn holds(b: Bool) -> Type { if b { Unit } else { Empty } }
           static Yes = Unit;
           fn by_alias(b: Bool, h: when(b)) -> (if b { Yes } else { holds(false) }) { h }
           fn forward(b: Bool, erased h: when (b)) -> holds(b) { h }
           fn reverse(b: Bool, h: holds(b)) -> when (b) { h }
           fn same(b: Bool) -> (when (b) ~= holds(b)) { refl(when (b)) }
           fn both(a:Bool,b:Bool) -> (when(a,b) ~= (if a,b { Unit } else { Empty })) { refl(when(a,b)) }");
    reject(
        "fn bad(b:Bool, h:when(b)) -> (if b { Empty } else { Unit }) { h }",
        "type_mismatch",
    );
    check(
        "fn equal(x:Int,y:Int) -> Bool { if Int.le(x,y) { Int.le(y,x) } else { false } }
           fn use(x:Int, h:when(equal(x,7))) -> when(7 = x) { _ }",
    );
    for test in ["Int.is_nonzero(d)", "d != 0"] {
        check(&format!(
            "fn divide(d:Int) -> Int {{
            let ok = {test};
            if ok {{ let same: ok ~= {test} = refl(ok); 12 / d }} else {{ 0 }}
        }}"
        ));
    }
    check(
        "fn nz(d:Int) -> Int { let zero=0; if d == zero {0} else {1/d} }
           fn mixed(d:Int,b:Bool) -> Int { let ok=d!=0; let p=(b,ok); if p {1/d} else {0} }
           fn guarded(d:Int,b:Bool) -> Int { let ok=d!=0; let p=(b,ok); match b { _ when p => 1/d, _ => 0 } }
           fn split(d:Int,b:Bool) -> Int { let ok=d!=0; let p=(b,ok); match p { (Bool.True {},Bool.True {}) => 1/d, _ => 0 } }
           fn nested(d:Int,b:Bool) -> Int { if ((b,d!=0),true) {1/d} else {0} }",
    );
    reject(
        "fn wrong(d:Int, x:Int) -> Int { let ok = d != 0; if ok { let d = x; 12 / d } else { 0 } }",
        "missing_evidence",
    );
}

#[test]
fn recursive_subjects_keep_their_solved_levels_in_local_facts() {
    // Duplicating the accumulator makes unfolding the neutral fold exponential.
    let fold = "List.fold_left[Int, Int]((a, b) => a + b + a, 1, xs)";
    let proof = "if n > 0 { Positive { value: n, valid: _ } } else { fallback }";
    let positive = "type Positive { field value: Int; erased field valid: when (value > 0); }";
    let program = |body: &str| {
        format!("{positive} fn test(xs: List[Int], fallback: Positive) -> Positive {{ {body} }}")
    };
    for body in [
        format!("let n = {fold}; {proof}"),
        format!("let (let n, _) = ({fold}, 0); {proof}"),
        format!("if let n = {fold} {{ {proof} }} else {{ fallback }}"),
        format!("match {fold} {{ let n => {proof} }}"),
        format!("match true {{ Bool.True {{}} when (let n = {fold}) => {proof}, _ => fallback }}"),
    ] {
        check(&program(&body));
    }
    reject(
        &program(&format!(
            "let n = {fold};
             if n > 0 {{ let n = n - 1; Positive {{ value: n, valid: _ }} }} else {{ fallback }}"
        )),
        "missing_evidence",
    );
    assert_eq!(
        run(&format!(
            "{positive}
             fn test(xs: List[Int], fallback: Positive, r: Ref[Int]) ~> Positive {{
                 let (let n, _) = ({fold}, Ref.set(r, Ref.get(r) + 1));
                 {proof}
             }}
             fn main() ~> Int {{
                 let r = Ref.new(0);
                 let answer = test([2], Positive {{ value: 1, valid: _ }}, r);
                 answer.value * 10 + Ref.get(r)
             }}"
        )),
        "41"
    );
}

#[test]
fn unused_evidence_tracks_chosen_bindings_and_explicit_reads() {
    let input = "fn ratio(d:Int, z:when(d != 0), a:when(d != 0)) -> Int { 1 / d }";
    let warnings = check(input).warnings;
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "W_UNUSED_EVIDENCE");
    assert_eq!(
        &input[warnings[0]
            .primary_span
            .as_ref()
            .unwrap()
            .byte_range()
            .unwrap()],
        "a:when(d != 0)"
    );
    for program in [
        "fn f(b:Bool,h:when(b),q:h ~= h) -> Int { 1 }",
        "fn f(b:Bool,h:when(b)) -> when(b) { let h = h; h }",
        "fn f(d:Int,erased h:when(Int.is_nonzero(d))) -> Int { 1 / d }",
        "fn f(b:Bool,h:when(b)) -> (h ~= h) { refl(h) }",
    ] {
        assert!(check(program).warnings.is_empty(), "{program}");
    }
    let source = "fn f(b:Bool,h:when(b)) -> Int { let ignored = h; 1 }";
    let unused = check(source).warnings;
    assert_eq!(unused.len(), 1);
    assert_eq!(unused[0].code, "W_UNUSED_EVIDENCE");
    let span = unused[0].primary_span.as_ref().unwrap();
    assert_eq!(&source[span.byte_range().unwrap()], "ignored");
}

#[test]
fn selection_preserves_the_first_proof_not_just_its_type() {
    let prefix = "static Zero = Int when (0 = self);
        fn pick(x:Int,z:when(0 = x),a:when(0 = x)) -> Zero { x }";
    let proof = |name: &str| {
        format!("{prefix}
        fn chosen(x:Int,z:when(0 = x),a:when(0 = x)) -> (pick(x,z,a).valid ~= {name}) {{ refl({name}) }}")
    };
    check(&proof("z"));
    reject(&proof("a"), "type_mismatch");
    check(
        "type Checked { pub field x:Int; pub field z:when(x>0); pub field a:when(x>0); }
           static Positive = Int when self > 0;
           fn pick(c:Checked) -> Positive { c.x }
           fn chosen(c:Checked) -> (pick(c).valid ~= c.z) { refl(c.z) }",
    );
}

#[test]
fn empty_cases_allow_direct_search_and_close_only_impossible_gaps() {
    let program = |body: &str| {
        format!(
            "type Void {{ {body} }} type R {{ pub field p: Void; pub field b:Bool; }}
        fn eliminate(x:R) -> Int {{ match x {{ R {{ b:Bool.True {{}}, ... }} => 1 }} }}"
        )
    };
    check(&program("cases {}"));
    reject(&program(""), "non_exhaustive");
    check("type Void { cases {} } static Alias = Void; fn choose(x: Void) -> Alias { _ }");
    reject(
        "type Void { cases {} } fn no(x:Empty) -> Void { _ }",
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
        fn copied(d:Divisor) -> Int { let y=d.y; let v=y; 1 / v }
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
    check("fn multiple(y:Int, h:when(y != 0), k:when(y != 0)) -> Int { 1 / y }");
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
