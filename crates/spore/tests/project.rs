use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spore"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn checking_and_pure_tests_do_not_require_the_selected_host() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for dir in ["src", "console/src"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for file in [
        "spore.toml",
        "src/main.sp",
        "console/spore.toml",
        "console/src/bridge.sp",
        "console/src/cli.sp",
        "console/src/native.sp",
    ] {
        fs::copy(examples.join("platform").join(file), root.join(file)).unwrap();
    }
    let run = invoke(root, &["run", "--", "--flag"]);
    assert_eq!(run.stdout, b"--flag", "{run:?}");
    let manifest = root.join("console/spore.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)
            .unwrap()
            .replace("spore-console-v1", "external-v1"),
    )
    .unwrap();
    fs::write(
        root.join("src/laws.sp"),
        "fn test_size() -> Bool { 6 * 7 == 42 }",
    )
    .unwrap();
    assert!(invoke(root, &["check"]).status.success());
    let run = invoke(root, &["test"]);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"ok laws.test_size\n");
    assert!(!invoke(root, &["run", "--", "hello"]).status.success());
}

#[test]
fn standalone_tests_execute_all_cases_and_reject_invalid_or_empty_suites() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tests.sp");
    for source in [
        "fn main() -> Int { 1 }",
        "fn test_num() -> Int { 1 }",
        "fn test_io() ~> Bool { true }",
    ] {
        fs::write(&file, source).unwrap();
        assert!(!invoke(dir.path(), &["test", "tests.sp"]).status.success());
    }
    fs::write(
        &file,
        "fn test_a() -> Bool { false } fn test_b() -> Bool { true }",
    )
    .unwrap();
    let result = invoke(dir.path(), &["test", "tests.sp"]);
    assert!(!result.status.success());
    assert_eq!(result.stdout, b"ok test_b\n");
    assert_eq!(result.stderr, b"FAILED test_a: returned false\n");
}
