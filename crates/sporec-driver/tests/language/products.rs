use super::*;

fn trace(body: &str, expected: &str) {
    let src = format!(
        r#"
        fn mark(log: Ref[Int], n: Int) ~> Bool {{
            Ref.set(log,10*Ref.get(log)+n);
            if n == 1 {{false}} else {{true}}
        }}
        fn main() ~> Int {{
            let log = Ref.new(0);
            let test = {body};
            Ref.get(log)
        }}
    "#
    );
    assert_eq!(run(&src), expected, "{src}");
}

#[test]
fn a_direct_product_only_runs_the_reached_prefix() {
    for condition in [
        "mark(log,1), mark(log,2)",
        "(mark(log,1), mark(log,2))",
        "(Bool.True {}, _) = (mark(log,1), mark(log,2))",
        "((mark(log,1), mark(log,2)), mark(log,3))",
    ] {
        trace(&format!("if {condition} {{1}} else {{2}}"), "1");
    }
    trace(
        "if (mark(log,2), mark(log,1), mark(log,3)) {0} else {1}",
        "21",
    );
    trace(
        "if (_,Bool.True {}) = (mark(log,1), mark(log,2)) {0} else {1}",
        "12",
    );
    trace(
        "{let p=(mark(log,1), mark(log,2)); if p {0} else {1}}",
        "12",
    );
    trace("(mark(log,1), mark(log,2)).0", "12");
    trace("[mark(log,1), mark(log,2)]", "12");
    trace("{ let (let x, _) = (mark(log,1), mark(log,2)); x }", "12");
}

#[test]
fn failed_arms_reuse_evaluations_but_discard_bindings() {
    let match_pair = |arms: &str, expected: &str| {
        trace(
            &format!("match (mark(log,1), (mark(log,2), mark(log,3))) {{ {arms} }}"),
            expected,
        );
    };
    match_pair("(Bool.True {}, _) => 0, _ => 1", "1");
    match_pair(
        "(Bool.True {}, _) => 0, let whole => if whole.0 {2} else {1}",
        "123",
    );
    match_pair("(Bool.False {}, (Bool.False {}, _)) => 0, _ => 1", "12");
    match_pair(
        "(Bool.False {}, (Bool.False {}, _)) => 0, (let b, (_, _)) => 1",
        "123",
    );
    match_pair("(Bool.False {}, _) => 0, _ => 1", "123");
    assert_eq!(
        run(r#"
        fn main() ~> Int {
            let x = 20;
            match (x+1, x+2) {
                (let x, 0) => x,
                (let x, let y) => x+y,
            }
        }
    "#),
        "43"
    );
}

#[test]
fn guards_resume_with_the_same_inputs_and_fresh_bindings() {
    trace(
        "match mark(log,2) {
        Bool.False {} when mark(log,3) => 0,
        let b when (b, mark(log,1), mark(log,4)) => 1,
        Bool.True {} when mark(log,5) => 2,
        _ when mark(log,6) => 3,
        _ => 4
    }",
        "215",
    );
    trace(
        "match (mark(log,1), mark(log,2)) {
        (Bool.True {}, _) => 0,
        _ when mark(log,3) => 1,
        (_,_) => 2
    }",
        "13",
    );
    trace(
        "match (mark(log,2), mark(log,3)) {
        (let a, let b) when mark(log,1) => 0,
        (let a, let b) when (a, b) => 1,
        _ => 2
    }",
        "231",
    );
}

#[test]
fn guards_contribute_evidence_but_never_coverage_or_pattern_refutations() {
    assert_eq!(
        run(r#"
        fn divide(x: Int, y: Int) -> Int {
            match y {
                let d when (Int.is_nonzero(d), let q = x / d, q > 0) => q,
                _ => 0
            }
        }
        static proof: divide(7,2) ~= 3 = refl(3);
        static main = (divide(7,2),divide(7,0),divide(7,-2));
    "#),
        "(3, 0, 0)"
    );
    reject(
        "fn f(x:Int)->Int {match x {let n when n>0 => 1, let n when n<=0 => 0}}",
        "non_exhaustive",
    );
    reject(
        "fn f(x:Int)->Int {match x {_ when Int.is_nonzero(x) => 1, _ => 7/x}}",
        "missing_evidence",
    );
    reject(
        "fn f(x:Int)->Int {match x {let n when n>0 => n, _ => n}}",
        "unknown_value",
    );
    reject(
        "fn f(x:Int)->Int {match x {0 when false => 0, _ => 7/x}}",
        "missing_evidence",
    );
    reject(
        "fn f(erased b:Bool)->Int {match 1 {_ when b => 1, _ => 2}}",
        "erased_read",
    );
    reject(
        "fn f(x:Bool)->Int {match x {_ when x => 1, _ => 2}} static bad: f(false) ~= 1 = refl(1);",
        "type_mismatch",
    );
}

#[test]
fn guarded_conditions_do_not_turn_into_unconditional_arithmetic_rules() {
    assert_eq!(
        run(r#"
        fn ratio(n: Int, d: Int) -> Int {
            match d {
                let x when x > 0 => {
                    let nz = Int.nonzero_of_pos(x, _);
                    n / x
                },
                _ => 0
            }
        }
        static main = (ratio(6, 2), ratio(6, 0));
    "#),
        "(3, 0)"
    );
    reject(
        r#"
        fn skip(x: Int) -> Bool { match x { 0 when false => false, _ => true } }
        fn bad(x: Int) -> Int { if skip(x) { 1 / x } else { 0 } }
    "#,
        "missing_evidence",
    );
    reject(
        "fn loop() -> Bool { match 0 { _ when loop() => true, _ => false } }",
        "purity_mismatch",
    );
}

#[test]
fn products_supply_evidence_only_on_success() {
    assert_eq!(
        run(r#"
        fn divides(n:Int,d:Int) -> Bool {
            if (Int.is_nonzero(d),n % d == 0) {true} else {false}
        }
        static main=(divides(7,0),divides(8,2),divides(9,2));
    "#),
        "(false, true, false)"
    );
    reject(
        "fn f(n:Int,d:Int) -> Bool { if (n % d == 0, Int.is_nonzero(d)) {true} else {false} }",
        "missing_evidence",
    );
    reject(
        "fn f() -> Int {if (let x = 4, x == 4) {1} else {x}}",
        "unknown_value",
    );
    reject(
        "fn f(x:Bool)->Int {let Bool.True {}=x; 1}",
        "non_exhaustive",
    );
    reject(
        "fn f(r:Ref[Bool])->when (Ref.get(r), true) {()}",
        "effectful_index",
    );
    assert_eq!(
        run("static main = if ((), (true,), (true, (true,))) {1} else {0};"),
        "1"
    );
}
