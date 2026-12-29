#[path = "support/cache.rs"]
mod cache;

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

fn copy_platform(root: &Path) {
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
}

#[cfg(unix)]
#[test]
fn cached_project_checks_still_validate_private_files_and_platform_selection() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    copy_platform(root);
    let check = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(root)
            .env("SPORE_HOME", root.join("home"))
            .envs(cache::env(root, "report = true"))
            .arg("check")
            .args(args)
            .arg("spore.toml")
            .output()
            .unwrap()
    };
    assert!(check(&[]).status.success());
    let hit = check(&[]);
    assert!(
        hit.status.success() && String::from_utf8_lossy(&hit.stderr).contains("hit check"),
        "{hit:?}"
    );
    let verbose = check(&["--verbose"]);
    assert!(verbose.status.success(), "{verbose:?}");
    assert!(
        String::from_utf8_lossy(&verbose.stdout)
            .contains("checked platform console (spore-console-v1)")
    );
    let hidden = root.join("src/hidden.sp");
    fs::write(&hidden, "fn private() -> Bool { () }").unwrap();
    let bad = check(&[]);
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("type_mismatch"),
        "{bad:?}"
    );
    fs::remove_file(hidden).unwrap();
    let manifest = root.join("console/spore.toml");
    let old = fs::read_to_string(&manifest).unwrap();
    fs::write(
        manifest,
        old.replace(
            "adapter-function = \"connect\"",
            "adapter-function = \"missing\"",
        ),
    )
    .unwrap();
    let bad = check(&[]);
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("platform_contract"),
        "{bad:?}"
    );
}

#[test]
fn checking_and_pure_tests_do_not_require_the_selected_host() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    copy_platform(root);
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
    for args in [&["test"][..], &["test", "--native"]] {
        let run = invoke(root, args);
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"ok laws.test_size\n");
    }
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
    assert_eq!(
        invoke(dir.path(), &["run", "--interpret", "--script", "answer.sp"]).stdout,
        b"42\n"
    );
    let custom = dir.path().join("custom.sp");
    fs::write(
        &custom,
        format!(
            "# /// script\n# requires-spore = '>={}'\n# entry = 'compute'\n# ///\nfn compute() -> Int {{ 99 }}\n",
            env!("CARGO_PKG_VERSION")
        ),
    )
    .unwrap();
    for args in [
        &["run", "--script", "custom.sp"][..],
        &["run", "custom.sp"][..],
        &["run", "--interpret", "--script", "custom.sp"][..],
    ] {
        let out = invoke(dir.path(), args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert_eq!(out.stdout, b"99\n");
    }
    for header in [
        "# /// script\n# platform = 'oops'\n",
        "# /// script\n# requires-spore = '>999.0.0'\n# ///\n",
        "# /// script\n# requires-spore = 'bad'\n# ///\n",
        "# /// script\n# entry = 'bad-name'\n# ///\n",
        "# /// script\n# allow-argv-read = true\n# ///\n",
        "# /// script\n# [dependencies]\n# console = '*'\n# ///\n",
        "# /// script\n# platform-packages = ['helper']\n# ///\n",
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
fn manifest_requires_spore_and_script_platform_packages_with_custom_entry() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let console = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/platform/console");
    fs::create_dir_all(root.join("console/src")).unwrap();
    for file in ["spore.toml", "src/bridge.sp", "src/cli.sp", "src/native.sp"] {
        fs::copy(console.join(file), root.join("console").join(file)).unwrap();
    }
    fs::create_dir_all(root.join("helper/src")).unwrap();
    fs::write(
        root.join("helper/spore.toml"),
        format!(
            "[package]\nname = 'helper'\nversion = '0.1.0'\ntype = 'package'\nrequires-spore = '>={}'\n\n[project]\nplatform = 'console'\n\n[dependencies]\nconsole = {{ path = '../console' }}\n",
            env!("CARGO_PKG_VERSION")
        ),
    )
    .unwrap();
    fs::write(
        root.join("helper/src/out.sp"),
        "import cli;\npub fn say(text: Str) ~> cli.Exit { cli.print(text); cli.Exit.Success {} }\n",
    )
    .unwrap();
    let script = root.join("greet.sp");
    fs::write(
        &script,
        r#"# /// script
# platform = "console"
# entry = "start"
# platform-packages = ["helper"]
#
# [dependencies]
# console = { path = "console" }
# helper = { path = "helper" }
# ///
import cli;
import out;

fn start(args: List[Str]) ~> cli.Exit {
    out.say("hi")
}
"#,
    )
    .unwrap();
    for args in [
        &["check", "greet.sp"][..],
        &["run", "--script", "greet.sp"][..],
        &["run", "greet.sp"][..],
        &["run", "--interpret", "--script", "greet.sp"][..],
    ] {
        let out = invoke(root, args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        if args[0] == "run" {
            assert_eq!(out.stdout, b"hi");
        }
    }
    let why = invoke(root, &["why", "--script", "console", "greet.sp", "--json"]);
    assert!(why.status.success(), "{why:?}");
    let report: serde_json::Value = serde_json::from_slice(&why.stdout).unwrap();
    assert_eq!(report["name"], "console");
    let why_auto = invoke(root, &["why", "console", "greet.sp", "--json"]);
    assert!(why_auto.status.success(), "{why_auto:?}");
    assert_eq!(why_auto.stdout, why.stdout);

    // Unmet requires-spore in spore.toml is rejected cleanly.
    fs::write(
        root.join("helper/spore.toml"),
        "[package]\nname = 'helper'\nversion = '0.1.0'\ntype = 'package'\nrequires-spore = '>999.0.0'\n\n[project]\nplatform = 'console'\n\n[dependencies]\nconsole = { path = '../console' }\n",
    )
    .unwrap();
    let unmet = invoke(root, &["check", "--script", "greet.sp"]);
    assert!(!unmet.status.success(), "{unmet:?}");
    assert!(
        String::from_utf8_lossy(&unmet.stderr).contains("requires Spore"),
        "{unmet:?}"
    );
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
    for args in [
        &["check", "--script", script][..],
        &["test", "--script", script],
        &["test", "--native", "--script", script],
    ] {
        let out = invoke(root, args);
        assert!(out.status.success(), "{out:?}");
    }
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(root)
            .env_clear()
            .envs(cache::env(root, "report = true"))
            .args(["run", "--script", script])
            .output()
            .unwrap()
    };
    let out = run();
    assert_eq!(out.stdout, b"hello", "{out:?}");
    let out = run();
    assert_eq!(out.stdout, b"hello", "{out:?}");
    #[cfg(unix)]
    assert!(String::from_utf8_lossy(&out.stderr).contains("hit project"));
    let sibling = root.join("scripts/main.sp");
    let original = fs::read_to_string(&sibling).unwrap();
    fs::write(&sibling, original.replace("hello", "world")).unwrap();
    assert_eq!(run().stdout, b"world");
    fs::write(&sibling, format!("{original} static invalid = 1 / 0;")).unwrap();
    let invalid = run();
    assert!(!invalid.status.success() && invalid.stdout.is_empty());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("missing_evidence"));
    fs::write(sibling, original).unwrap();
    let manifest = root.join("scripts/console/spore.toml");
    let config = fs::read_to_string(&manifest).unwrap();
    let mut hidden_cli: toml::Table = config.parse().unwrap();
    hidden_cli["platform"]["exposes"] = toml::Value::Array(vec![]);
    fs::write(&manifest, toml::to_string(&hidden_cli).unwrap()).unwrap();
    let hidden = run();
    assert!(
        String::from_utf8_lossy(&hidden.stderr).contains("invalid_import"),
        "{hidden:?}"
    );
    assert!(
        !hidden.status.success() && hidden.stdout.is_empty(),
        "{hidden:?}"
    );
    fs::write(
        &manifest,
        config.replace("spore-console-v1", "unknown-host"),
    )
    .unwrap();
    let unknown = run();
    assert!(!unknown.status.success() && unknown.stdout.is_empty());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("no compatible provider"));
    fs::write(manifest, config).unwrap();
    assert_eq!(run().stdout, b"hello");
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
        let plain = invoke(dir.path(), &["test", "tests.sp"]);
        let native = invoke(dir.path(), &["test", "--native", "tests.sp"]);
        assert_eq!(plain.stderr, native.stderr);
        for run in [plain, native] {
            assert!(!run.status.success(), "{run:?}");
            let message = if source.contains("main") {
                "no test_ functions found"
            } else {
                "a test must have type () -> Bool"
            };
            assert!(
                String::from_utf8_lossy(&run.stderr).contains(message),
                "{run:?}"
            );
        }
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

#[test]
fn native_tests_share_code_and_report_each_result_in_discovery_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("suite.sp"),
        r#"
        type Pair { field x: Int; field y: Int; }
        fn pair(n: Int) -> Pair { Pair { x: n - 1, y: n + 1 } }
        fn test_z() -> Bool { pair(20).x == 19 }
        fn test_bad() ~> Bool { true }
        fn test_arg(i: Int) -> Bool { i == 0 }
        fn test_a() -> Bool { pair(40).y == 41 }
        fn test_false() -> Bool { pair(2).y == 2 }
        axiom static unavailable: Int;
        fn main() -> Int { unavailable }
    "#,
    )
    .unwrap();
    let baseline = invoke(root, &["test", "suite.sp"]);
    let native = invoke(root, &["test", "--native", "suite.sp"]);
    assert_eq!(native.status.code(), Some(1), "{native:?}");
    assert_eq!(native.stdout, b"ok test_a\nok test_z\n");
    assert_eq!(native.stdout, baseline.stdout);
    assert_eq!(native.stderr, baseline.stderr);
    assert_eq!(String::from_utf8_lossy(&native.stderr).lines().count(), 3);
}

#[test]
fn native_tests_do_not_admit_an_executable_axiom() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("suite.sp"),
        "axiom static missing: Bool; fn test_ok() -> Bool { true } fn test_bad() -> Bool { missing }"
    ).unwrap();
    let run = invoke(root, &["test", "--native", "suite.sp"]);
    assert!(!run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"ok test_ok\n");
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("runtime axiom"),
        "{run:?}"
    );
}

#[test]
fn native_tests_isolate_incompatible_demands_on_a_shared_record() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("suite.sp"),
        r#"
        axiom static ghost: Int;
        type Row { pub field number: Int; pub field extra: Int = ghost; }
        fn forward(r: Row) -> Row { r }
        fn test_number() -> Bool { forward(Row {number: 42}).number == 42 }
        fn test_extra() -> Bool { forward(Row {number: 9, extra: 7}).extra == 7 }
    "#,
    )
    .unwrap();
    for args in [&["test", "suite.sp"][..], &["test", "--native", "suite.sp"]] {
        let run = invoke(root, args);
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"ok test_extra\nok test_number\n");
    }
}
