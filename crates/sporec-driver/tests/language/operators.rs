use super::*;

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
