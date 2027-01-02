use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Output},
};

fn compiler(file: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(args)
        .arg(file)
        .output()
        .unwrap()
}

#[test]
fn check_distinguishes_shared_names_without_printing_internal_keys() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("members.sp");
    let source = "type T { property count: Int = 1; pub fn count() -> Int { 2 } }";
    std::fs::write(&file, source).unwrap();
    let check = |flag: &str| compiler(&file, &["check", flag]);
    let verbose = check("--verbose");
    assert!(verbose.status.success(), "{verbose:?}");
    let out = String::from_utf8(verbose.stdout).unwrap();
    assert!(out.lines().any(|l| l == "instance T.count: Int"), "{out}");
    assert!(out.lines().any(|l| l == "T.count: () -> Int"), "{out}");

    std::fs::write(&file, format!("{source} static bad = T {{}}.count;")).unwrap();
    let failed = check("--json");
    assert!(!failed.status.success());
    let report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(diagnostic["code"], "private_member");
    assert_eq!(diagnostic["message"], "'T.count' is private");
}

#[test]
fn colliding_instance_members_never_leak_internal_keys_in_types_holes_or_errors() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("colliding.sp");
    let check = |flag: &str| compiler(&file, &["check", flag]);

    // 1. --verbose signatures with dependent type mentioning colliding property.
    std::fs::write(
        &file,
        r#"
        type T {
            pub property step: Int = 1;
            pub static step = 10;
            pub method id_law(p: (step ~= 0)) -> (step ~= 0) { p }
        }
        "#,
    )
    .unwrap();
    let verbose = check("--verbose");
    assert!(verbose.status.success(), "{verbose:?}");
    let out = String::from_utf8(verbose.stdout).unwrap();
    assert!(out.contains("T.step"), "{out}");
    assert!(!out.contains("#instance:"), "{out}");

    // 2. HoleReport (expected_type, bindings, evidence, help) never leaks #instance:.
    std::fs::write(
        &file,
        r#"
        type T {
            pub property step: Int = 1;
            pub static step = 10;
            pub method hole_law(p: (step ~= 0)) -> (step ~= 0) {
                if step == 0 { @{} } else { p }
            }
        }
        "#,
    )
    .unwrap();
    let hole_out = check("--json");
    assert!(!hole_out.status.success());
    let hole_json = String::from_utf8(hole_out.stdout).unwrap();
    assert!(hole_json.contains("T.step"), "{hole_json}");
    assert!(!hole_json.contains("#instance:"), "{hole_json}");
    let report: Value = serde_json::from_str(&hole_json).unwrap();
    let diag = &report["diagnostics"][0];
    assert_eq!(diag["code"], "unsolved_hole");
    let hole = &diag["hole"];
    assert!(
        hole["expected_type"].as_str().unwrap().contains("T.step"),
        "{hole}"
    );
    assert!(diag["help"].as_str().unwrap().contains("T.step"), "{diag}");
    assert!(
        hole["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["ty"].as_str().unwrap().contains("T.step")),
        "{hole}"
    );
    assert!(
        hole["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e.as_str().unwrap().contains("T.step")),
        "{hole}"
    );

    // 3. Dependent type mismatch never leaks #instance:.
    std::fs::write(
        &file,
        r#"
        type T {
            pub property step: Int = 1;
            pub static step = 10;
            pub method bad_law() -> (step ~= 0) { refl(0) }
        }
        "#,
    )
    .unwrap();
    let mismatch = check("--json");
    assert!(!mismatch.status.success());
    let mismatch_json = String::from_utf8(mismatch.stdout).unwrap();
    assert!(mismatch_json.contains("T.step"), "{mismatch_json}");
    assert!(!mismatch_json.contains("#instance:"), "{mismatch_json}");
}

#[test]
fn json_check_and_run_emit_warnings_before_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.sp");
    std::fs::write(
        &file,
        "fn keep[A, unused:A](item:A) -> A { item } static main = 42;",
    )
    .unwrap();
    for verb in ["check", "run"] {
        let output = compiler(&file, &[verb, "--json"]);
        assert!(output.status.success(), "{output:?}");
        let events = serde_json::Deserializer::from_slice(&output.stdout)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["diagnostic"]["code"], "W_IMPLICIT_UNINFERABLE");
        assert_eq!(events[1]["status"], "ok");
        if verb == "run" {
            assert_eq!(events[1]["value"], "42");
        }
    }
}

#[test]
fn diagnostics_emit_targeted_help_for_common_mistakes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.sp");
    let check_diag = |source: &str| -> Value {
        std::fs::write(&file, source).unwrap();
        let output = compiler(&file, &["check", "--json"]);
        assert!(!output.status.success(), "expected failure for:\n{source}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        report["diagnostics"][0].clone()
    };

    // SP-003: empty match on a negation function `when (...) -> Empty` suggests applying evidence.
    let neg_match = check_diag("fn f(x: Int) -> Int { if hf: x == 0 { 1 } else { match hf {} } }");
    assert_eq!(neg_match["code"], "non_exhaustive");
    let neg_help = neg_match["help"].as_str().unwrap();
    assert!(neg_help.contains("apply evidence"), "{neg_match}");
    assert!(neg_help.contains("match hf(proof) {}"), "{neg_match}");

    let unnamed_neg = check_diag(
        "fn id[A: Type](x: A) -> A { x }\nfn f(x: Int) -> Int { if hf: x == 0 { 1 } else { match id(hf) {} } }",
    );
    assert_eq!(unnamed_neg["code"], "non_exhaustive");
    assert!(
        unnamed_neg["help"]
            .as_str()
            .unwrap()
            .contains("match neg(proof) {}"),
        "{unnamed_neg}"
    );

    // Non-negation empty match does not emit the negation help.
    let plain_match = check_diag("fn f(x: Int) -> Int { match x {} }");
    assert_eq!(plain_match["code"], "non_exhaustive");
    assert!(plain_match["help"].is_null(), "{plain_match}");

    // SP-016: Nat vs Int, Int vs Scalar, List[Scalar] vs List[Int], numeric width, Rat vs Int.
    let nat_int = check_diag("fn f(x: Int) -> Nat { x }");
    assert_eq!(nat_int["code"], "type_mismatch");
    assert!(
        nat_int["help"].as_str().unwrap().contains("Int.to_nat"),
        "{nat_int}"
    );

    let int_nat = check_diag("fn f(n: Nat) -> Int { n }");
    assert_eq!(int_nat["code"], "type_mismatch");
    assert!(
        int_nat["help"].as_str().unwrap().contains("Int.of_nat"),
        "{int_nat}"
    );

    let int_scalar = check_diag("fn f(c: Scalar) -> Int { c }");
    assert_eq!(int_scalar["code"], "type_mismatch");
    assert!(
        int_scalar["help"]
            .as_str()
            .unwrap()
            .contains("Scalar.to_int"),
        "{int_scalar}"
    );

    let scalar_int = check_diag("fn f(n: Int) -> Scalar { n }");
    assert_eq!(scalar_int["code"], "type_mismatch");
    assert!(
        scalar_int["help"]
            .as_str()
            .unwrap()
            .contains("Scalar.try_from_int"),
        "{scalar_int}"
    );

    let rat_int = check_diag("fn f(n: Int) -> Rat { n }");
    assert_eq!(rat_int["code"], "type_mismatch");
    assert!(
        rat_int["help"].as_str().unwrap().contains("Rat.of_int"),
        "{rat_int}"
    );

    let int_rat = check_diag("fn f(r: Rat) -> Int { r }");
    assert_eq!(int_rat["code"], "type_mismatch");
    assert!(
        int_rat["help"].as_str().unwrap().contains("Rat.floor"),
        "{int_rat}"
    );

    let list_scalar = check_diag("fn f(s: Str) -> List[Int] { Str.scalars(s) }");
    assert_eq!(list_scalar["code"], "type_mismatch");
    assert!(
        list_scalar["help"]
            .as_str()
            .unwrap()
            .contains("Scalar.to_int"),
        "{list_scalar}"
    );

    let list_to_scalar = check_diag("fn f(xs: List[Int]) -> List[Scalar] { xs }");
    assert_eq!(list_to_scalar["code"], "type_mismatch");
    let list_to_scalar_help = list_to_scalar["help"].as_str().unwrap();
    assert!(
        list_to_scalar_help.contains("Scalar.try_from_int")
            && !list_to_scalar_help.contains("Str.scalars"),
        "{list_to_scalar}"
    );

    let width_int = check_diag("import numeric;\nfn f(x: Int) -> numeric.U8 { x }");
    assert_eq!(width_int["code"], "type_mismatch");
    assert!(
        width_int["help"].as_str().unwrap().contains("0u8"),
        "{width_int}"
    );

    let int_width = check_diag("import numeric;\nfn f(x: numeric.U8) -> Int { x }");
    assert_eq!(int_width["code"], "type_mismatch");
    assert!(
        int_width["help"]
            .as_str()
            .unwrap()
            .contains("numeric.U8.to_int"),
        "{int_width}"
    );

    // SP-016: 0-candidate overload lists accepted candidate types.
    let overload = check_diag("fn f(b: Bool) -> Bool { b == false }");
    assert_eq!(overload["code"], "ambiguous_overload");
    let overload_help = overload["help"].as_str().unwrap();
    assert!(
        overload_help.contains("(Int, Int)") && overload_help.contains("(Str, Str)"),
        "{overload}"
    );

    // SP-016: unregistered boolean operators explain conditional alternatives.
    let bool_op = check_diag("fn f(a: Bool, b: Bool) -> Bool { a && b }");
    assert_eq!(bool_op["code"], "unknown_operator");
    assert!(
        bool_op["help"].as_str().unwrap().contains("if a { b }"),
        "{bool_op}"
    );

    let bool_or = check_diag("fn f(a: Bool, b: Bool) -> Bool { a || b }");
    assert_eq!(bool_or["code"], "unknown_operator");
    assert!(
        bool_or["help"]
            .as_str()
            .unwrap()
            .contains("if a { true } else { b }"),
        "{bool_or}"
    );

    let bool_not = check_diag("fn f(a: Bool) -> Bool { !a }");
    assert_eq!(bool_not["code"], "unknown_operator");
    assert!(
        bool_not["help"]
            .as_str()
            .unwrap()
            .contains("if cond { false } else { true }"),
        "{bool_not}"
    );

    // SP-016: missing nonzero evidence suggests guard or Int.nonzero_of_pos.
    let nonzero = check_diag("fn f(a: Int, b: Int) -> Int { a % b }");
    assert_eq!(nonzero["code"], "missing_evidence");
    let nonzero_help = nonzero["help"].as_str().unwrap();
    assert!(
        nonzero_help.contains("Int.is_nonzero") && nonzero_help.contains("Int.nonzero_of_pos"),
        "{nonzero}"
    );

    let byte_nonzero = check_diag(
        "import numeric;\nfn f(a: numeric.U8, b: numeric.U8) -> numeric.U8 { numeric.U8.divide(a, b) }",
    );
    assert_eq!(byte_nonzero["code"], "missing_evidence");
    assert!(
        byte_nonzero["help"]
            .as_str()
            .unwrap()
            .contains("numeric.U8.is_nonzero"),
        "{byte_nonzero}"
    );

    // SP-016: parser syntax hints flow through to CLI JSON and human output.
    let legacy_case = check_diag("type Prio { cases { case P2; } }");
    assert_eq!(legacy_case["code"], "parse-error");
    assert!(
        legacy_case["help"]
            .as_str()
            .unwrap()
            .contains("omit `case`"),
        "{legacy_case}"
    );

    // Human rendering includes the Ariadne Help line.
    std::fs::write(
        &file,
        "fn f(x: Int) -> Int { if hf: x == 0 { 1 } else { match hf {} } }",
    )
    .unwrap();
    let human = compiler(&file, &["check"]);
    assert!(!human.status.success());
    let stderr = String::from_utf8(human.stderr).unwrap();
    assert!(
        stderr.contains("Help") && stderr.contains("match hf(proof) {}"),
        "{stderr}"
    );
}
