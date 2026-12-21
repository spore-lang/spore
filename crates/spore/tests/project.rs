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
fn script_mode_accepts_plain_sources_but_rejects_invalid_metadata_before_running() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("answer.sp");
    let run = |header: &str| {
        fs::write(&path, format!("{header}fn main() -> Int {{ 42 }}\n")).unwrap();
        invoke(dir.path(), &["run", "--script", "answer.sp"])
    };
    assert_eq!(run("").stdout, b"42\n");
    assert_eq!(
        invoke(dir.path(), &["r", "--script", "answer.sp"]).stdout,
        b"42\n"
    );
    for header in [
        "# /// script\n# platform = 'oops'\n",
        "# /// script\n# requires-spore = '>999.0.0'\n# ///\n",
        "# /// script\n# requires-spore = 'bad'\n# ///\n",
        "# /// script\n# allow-argv-read = true\n# ///\n",
        "# /// script\n# [dependencies]\n# console = '*'\n# ///\n",
        "# /// script\n# platform = 'console'\n# ///\n",
        "# /// script\n# ///\n# /// script\n# ///\n",
        "# /// script\n# platform = [\n# ///\n",
    ] {
        let out = run(header);
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{header}: {out:?}"
        );
    }
    assert!(!invoke(dir.path(), &["run", "--script"]).status.success());
}

#[test]
fn inline_platform_loads_only_reachable_siblings_relative_to_the_script() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let console = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/platform/console");
    fs::create_dir_all(root.join("scripts/console/src")).unwrap();
    for file in ["spore.toml", "src/bridge.sp", "src/cli.sp", "src/native.sp"] {
        fs::copy(console.join(file), root.join("scripts/console").join(file)).unwrap();
    }
    let script = "scripts/console.sp";
    fs::write(
        root.join(script),
        r#"#!/usr/bin/env -S spore run --script
# /// script
# platform = "console"
# [dependencies]
# console = { path = "console" }
# ///
import cli;
import helper;
fn main(args: List[Str]) ~> cli.Exit {
    cli.print(helper.message());
    cli.Exit.Success {}
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("scripts/helper.sp"),
        "import main; pub fn message() -> Str { main.greeting() }",
    )
    .unwrap();
    fs::write(
        root.join("scripts/main.sp"),
        "pub fn greeting() -> Str { \"hello\" } fn test_text() -> Bool { greeting() != \"\" }",
    )
    .unwrap();
    fs::write(root.join("scripts/other.sp"), "invalid").unwrap();
    for cmd in ["check", "test"] {
        let out = invoke(root, &[cmd, "--script", script]);
        assert!(out.status.success(), "{out:?}");
    }
    let out = invoke(root, &["run", "--script", script]);
    assert_eq!(out.stdout, b"hello", "{out:?}");
    assert!(!root.join("scripts/spore.toml").exists());
    assert!(!root.join("scripts/console.sp.lock").exists());
    fs::rename(root.join(script), root.join("scripts/cli.sp")).unwrap();
    let out = invoke(root, &["run", "--script", "scripts/cli.sp"]);
    assert_eq!(out.stdout, b"hello", "{out:?}");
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
