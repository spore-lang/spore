use super::*;

#[test]
fn subtype_propositions_are_fixed_operators() {
    assert_eq!(
        run("type Parent; type Child <: Parent; fn main() { Child <: Parent }"),
        "(Child <: Parent)"
    );
    assert_eq!(
        run("type A; type B <: A; fn main() { (A -> B) <: (B -> A) }"),
        "((A -> B) <: (B -> A))"
    );
    reject(r#"infix:40 "<:" = Int.add;"#, "reserved_operator");
    reject("static bad = 1 %% 2;", "unknown_operator");
}

#[test]
fn parentheses_separate_conflicting_fixities_but_prefixes_do_not() {
    reject(
        r#"prefix:1 "-" = Int.negate; infixr:60 "^" = Int.multiply; static main = 2 + -3 ^ 4;"#,
        "operator_grouping",
    );
    assert_eq!(
        run(
            r#"prefix:1 "-" = Int.negate; infixr:60 "^" = Int.multiply; static main = 2 + (-3 ^ 4);"#
        ),
        "-10"
    );
    reject(
        r#"static main = { infix:60 "+"=Int.add; 1 + 2 + 3 };"#,
        "operator_grouping",
    );
    reject(r#"static main = 1 < 2 + 4 <= 8;"#, "operator_grouping");
}

#[test]
fn priority_has_no_machine_word_bound_and_groups_before_resolution() {
    assert_eq!(
        run(r#"static main = 5 ^ 2 + 3; infixl:99999999999999999999999999999 "^" = Int.multiply;"#),
        "13"
    );
    assert_eq!(
        run(r#"infixr:0040 "^" = Int.subtract; static main = 9 ^ 4 ^ 1;"#),
        "6"
    );
    assert_eq!(
        run(r#"static main = { infixl:70 "*" = Int.subtract; 6 * 4 + 2 };"#),
        "4"
    );
}

#[test]
fn overloads_check_evidence_only_after_selecting_a_unique_input_group() {
    let divide = r#"overload divide { Int.divide; } infixl:70 "//" = overload { Int.divide; };"#;
    assert_eq!(
        run(&format!("{divide} static main = (divide(6, 2), 6 // 2);")),
        "(3, 3)"
    );
    reject(
        &format!("{divide} static bad = divide(6, 0);"),
        "missing_evidence",
    );
    reject(
        &format!("{divide} fn bad(n: Int) -> Int {{ divide(6, n) }}"),
        "missing_evidence",
    );
    reject(
        r#"fn on_zero(x: Int, y: Int when (0 = self)) -> Int { x }
           infixl:70 "//" = overload { Int.divide; on_zero; };
           static invalid = 6 // 2;"#,
        "ambiguous_overload",
    );
    let candidates = "fn small(x: Int when self < 10) -> Int { 1 }
                      fn big(x: Int when self > 10) -> Bool { true }";
    for order in ["small; big;", "big; small;"] {
        reject(
            &format!("{candidates} overload pick {{ {order} }} static n: Int = pick(3);"),
            "ambiguous_overload",
        );
    }
}

#[test]
fn overloads_prefer_upcasts_and_peel_only_refinement_inputs() {
    let defs = r#"
        type Raw {pub field n: Int; as super = n;}
        type Wrap[A: Type] {pub field x: A; refines x;}
        fn fallback(x: Wrap[Wrap[Int]]) -> Int { x.x }
        fn general(x: Int) -> Int { 7 }
        fn exact(x: Raw) -> Int { 8 }
        static raw = Raw { n: 3 };
    "#;
    assert_eq!(
        run(&format!(
            r#"{defs}
        overload up {{ fallback; general; }}
        overload best {{ fallback; general; exact; }}
        prefix:70 "!" = overload {{ fallback; }};
        static main = (up(raw), best(raw), !raw);
    "#
        )),
        "(7, 8, 3)"
    );
    reject(
        &format!("{defs} overload only {{ exact; }} static bad = only(3);"),
        "ambiguous_overload",
    );
}

#[test]
fn independent_operands_are_checked_against_the_selected_erasure_contract() {
    let source = |binder: &str| {
        format!(
            r#"
        fn keep({binder}:Int)->Int{{7}}
        overload select {{ keep; }}
        fn read(erased value:Int)->Int{{select(value)}}
        static main=read(29);
    "#
        )
    };
    assert_eq!(run(&source("erased x")), "7");
    reject(&source("x"), "erased_read");
}
