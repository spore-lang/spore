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
