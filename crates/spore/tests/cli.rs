use serde_json::Value;
use std::process::Command;

#[test]
fn check_distinguishes_shared_names_without_printing_internal_keys() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("members.sp");
    let source = "type T { property count: Int = 1; pub fn count() -> Int { 2 } }";
    std::fs::write(&file, source).unwrap();
    let check = |flag: &str| {
        Command::new(env!("CARGO_BIN_EXE_sporec"))
            .args(["check", flag])
            .arg(&file)
            .output()
            .unwrap()
    };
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
    let check = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_sporec"))
            .args(args)
            .arg(&file)
            .output()
            .unwrap()
    };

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
    let verbose = check(&["check", "--verbose"]);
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
    let hole_out = check(&["check", "--json"]);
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
    let mismatch = check(&["check", "--json"]);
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
        let output = Command::new(env!("CARGO_BIN_EXE_sporec"))
            .args([verb, "--json"])
            .arg(&file)
            .output()
            .unwrap();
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
