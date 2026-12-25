use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn invoke(root: &Path, args: &[&str], success: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn only_the_original_hole_can_change_and_the_original_law_must_hold() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("main.sp");
    let source = "# 孢 @{}\nfn grow(n: Int) -> Int { @{} }\n\
                  fn law(n: Int) -> (grow(n) ~= n + 1) { refl(n + 1) }\n\
                  fn main() -> Int { grow(41) }";
    fs::write(&file, source).unwrap();
    let failure = invoke(root, &["check", "--json", "main.sp"], false);
    let diagnostic = &failure["diagnostics"][0];
    assert_eq!(diagnostic["code"], "unsolved_hole");
    let hole = &diagnostic["hole"];
    let start = source.rfind("@{}").unwrap();
    let id = hole["id"].as_str().unwrap();
    assert_eq!(hole["schema_version"], 1);
    assert_eq!(hole["byte_start"], start);
    assert_eq!(hole["byte_end"], start + 3);
    assert_eq!(hole["definition"], "grow");
    assert_eq!(hole["static_position"], false);
    assert_eq!(hole["expected_type"], "Int");
    assert_eq!(
        hole["bindings"],
        json!([{"name":"n", "ty":"Int", "erased":false}])
    );
    assert_eq!(
        hole["related_signatures"],
        json!([
            "fn grow(n: Int) -> Int",
            "fn law(n: Int) -> (grow(n) ~= n + 1)"
        ])
    );
    let run = || invoke(root, &["run", "--json", "main.sp"], false);
    assert_eq!(run()["diagnostics"][0]["hole"], *hole);
    let fill = |term: &str, success| {
        invoke(
            root,
            &["check-fill", "main.sp", "--hole", id, "--expr", term],
            success,
        )
    };
    fill(
        "{ let axiom = n; let primitive = 1; axiom + primitive }",
        true,
    );
    let edit = fill("n + 1 # comment", true);
    assert_eq!(
        edit,
        json!({"file":"main.sp", "byte_start":start, "byte_end":start+3, "replacement":"(n + 1)"})
    );
    assert_eq!(
        fill("n + 2", false)["diagnostics"][0]["code"],
        "type_mismatch"
    );
    for bad in [
        "@{}",
        "n + 1; n",
        "n } fn other() -> Int { n",
        "{ axiom static lie: Int; lie }",
        "{ axiom # comment\n fn lie() -> Int; n + 1 }",
        "Ref.get(Ref.new(n))",
    ] {
        assert_eq!(fill(bad, false)["status"], "error");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    fs::write(
        &file,
        source
            .replace("~= n + 1", "~= grow(n)")
            .replace("refl(n + 1)", "refl(grow(n))"),
    )
    .unwrap();
    assert_eq!(fill("n + 2", false)["status"], "error");
    let mut completed = source.to_owned();
    completed.replace_range(start..start + 3, edit["replacement"].as_str().unwrap());
    fs::write(&file, completed).unwrap();
    assert_eq!(
        invoke(root, &["run", "--json", "main.sp"], true)["value"],
        "42"
    );
}

#[test]
fn apply_authorizes_only_one_rechecked_fill_and_never_overwrites_a_stale_import() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("main.sp");
    let sibling = root.join("api.sp");
    let api = "pub static two = 2; pub fn is_two() -> (2 ~= two) { refl(2) }";
    let source = "# 孢 @{}\nimport api; fn f(n:Int) -> Int { @{} } fn law() -> (f(1) ~= api.two) { api.is_two() }";
    fs::write(&file, source).unwrap();
    fs::write(&sibling, api).unwrap();
    let report = invoke(root, &["check", "--json", "main.sp"], false);
    let id = report["diagnostics"][0]["hole"]["id"].as_str().unwrap();
    let apply = |expr: &str, ok| {
        invoke(
            root,
            &[
                "check-fill",
                "main.sp",
                "--hole",
                id,
                "--expr",
                expr,
                "--apply",
            ],
            ok,
        )
    };
    apply("n + 2", false);
    fs::write(&sibling, format!("{api} # changed")).unwrap();
    apply("n + 1", false);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    fs::write(&sibling, api).unwrap();
    let edit = apply("n + 1", true);
    assert_eq!(edit["replacement"], "(n + 1)");
    apply("n + 1", false);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        source.replace("{ @{} }", "{ (n + 1) }")
    );
}

#[cfg(unix)]
#[test]
fn apply_does_not_follow_symlinks_or_reinterpret_a_filename_as_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = "fn value() -> Int { @{} }";
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/main.sp"), source).unwrap();
    fs::write(root.join(r"src\main.sp"), source).unwrap();
    std::os::unix::fs::symlink("src/main.sp", root.join("alias.sp")).unwrap();
    for (target, ok) in [("alias.sp", false), (r"src\main.sp", true)] {
        let report = invoke(root, &["check", "--json", target], false);
        let id = report["diagnostics"][0]["hole"]["id"].as_str().unwrap();
        invoke(
            root,
            &["check-fill", target, "--hole", id, "--expr", "1", "--apply"],
            ok,
        );
        assert_eq!(
            fs::read_to_string(root.join("src/main.sp")).unwrap(),
            source
        );
    }
    assert!(root.join("alias.sp").is_symlink());
    assert_eq!(
        fs::read_to_string(root.join(r"src\main.sp")).unwrap(),
        "fn value() -> Int { (1) }"
    );
}

#[test]
fn script_fills_recheck_the_inline_platform_and_its_exact_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let console = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/platform/console");
    fs::create_dir_all(root.join("console/src")).unwrap();
    for file in ["spore.toml", "src/bridge.sp", "src/cli.sp", "src/native.sp"] {
        fs::copy(console.join(file), root.join("console").join(file)).unwrap();
    }
    let source = "# /// script\n# platform = 'console'\n# [dependencies]\n\
                  # console = { path = 'console' }\n# ///\n\
                  import cli; fn main(args: List[Str]) ~> cli.Exit { @{} }";
    let lock = "format = 1\n[root]\nconsole = { path = 'console' }\n[inputs.console]\n[packages]\n";
    fs::write(root.join("app.sp"), source).unwrap();
    fs::write(root.join("app.sp.lock"), lock).unwrap();
    let report = invoke(root, &["check", "--script", "--json", "app.sp"], false);
    let id = report["diagnostics"][0]["hole"]["id"].as_str().unwrap();
    let args = ["app.sp", "--hole", id, "--expr", "cli.Exit.Success {}"];
    let preview = invoke(root, &[&["check-fill"][..], &args].concat(), true);
    assert_eq!(preview["replacement"], "(cli.Exit.Success {})");
    fs::write(root.join("app.sp.lock"), format!("{lock}# changed")).unwrap();
    let apply = [&["check-fill", "--script", "--apply"][..], &args].concat();
    invoke(root, &apply, false);
    assert_eq!(fs::read_to_string(root.join("app.sp")).unwrap(), source);
    fs::write(root.join("app.sp.lock"), lock).unwrap();
    assert_eq!(invoke(root, &apply, true), preview);
    invoke(root, &["check", "--json", "app.sp"], true);
}

#[test]
fn holes_in_requirements_and_tests_are_report_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (source, expr) in [
        ("fn f(n: Int) -> @{} { n }", "Int"),
        ("fn law(n: Int) -> (n ~= @{}) { refl(n) }", "n"),
        ("fn test_ok() -> Bool { @{} }", "true"),
        (
            "fn f(n:Int) -> Int { fn g(x:Int) -> @{} { x } g(n) }",
            "Int",
        ),
    ] {
        fs::write(root.join("main.sp"), source).unwrap();
        let report = invoke(root, &["check", "--json", "main.sp"], false);
        let hole = &report["diagnostics"][0]["hole"];
        let id = hole["id"].as_str().unwrap();
        assert_eq!(hole["static_position"], expr != "true");
        invoke(
            root,
            &["check-fill", "main.sp", "--hole", id, "--expr", expr],
            false,
        );
        fs::write(root.join("main.sp"), source.replace("@{}", expr)).unwrap();
        invoke(root, &["check", "--json", "main.sp"], true);
    }
}

#[test]
fn branch_evidence_and_erasure_are_not_inferred_from_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("main.sp");
    let diagnostic =
        || invoke(root, &["check", "--json", "main.sp"], false)["diagnostics"][0].clone();
    fs::write(
        &file,
        "fn f(erased k: Int, d: Int) -> Int { if Int.is_nonzero(d) { @{} } else { 0 } }",
    )
    .unwrap();
    let d = diagnostic();
    let hole = &d["hole"];
    assert_eq!(hole["evidence"], json!(["when (Int.is_nonzero(d))"]));
    assert_eq!(
        hole["bindings"][1],
        json!({"name":"k", "ty":"Int", "erased":true})
    );
    let id = hole["id"].as_str().unwrap();
    invoke(
        root,
        &["check-fill", "main.sp", "--hole", id, "--expr", "10 / d"],
        true,
    );
    invoke(
        root,
        &["check-fill", "main.sp", "--hole", id, "--expr", "k"],
        false,
    );
    fs::write(&file, "static x = @{};").unwrap();
    assert_eq!(
        diagnostic()["hole"].get("expected_type"),
        Some(&Value::Null)
    );
    fs::write(&file, "static x: Int = _;").unwrap();
    let d = diagnostic();
    assert_eq!(d["code"], "unsolved_hole");
    assert!(d.get("hole").is_none());
}

#[test]
fn evidence_keeps_distinct_patterns_on_the_same_subject() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("main.sp"),
        "fn f(d: Int) -> Int {
            if let x = d, 0 = d { let law: d ~= 0 = @{}; x } else { 1 }
        }",
    )
    .unwrap();
    let report = invoke(root, &["check", "--json", "main.sp"], false);
    let hole = &report["diagnostics"][0]["hole"];
    assert_eq!(
        hole["evidence"],
        json!([
            "when (0 = d)",
            "when (let x = d)",
            "when (let x = d, 0 = d)"
        ])
    );
    let id = hole["id"].as_str().unwrap();
    for (proof, ok) in [("refl(0)", true), ("refl(1)", false)] {
        invoke(
            root,
            &["check-fill", "main.sp", "--hole", id, "--expr", proof],
            ok,
        );
    }
}

#[test]
fn fills_freeze_sibling_inputs_and_do_not_hide_another_hole() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("main.sp");
    let api = root.join("api.sp");
    fs::write(&file, "import api; static main: Int = @{};").unwrap();
    fs::write(&api, "pub static n = 42;").unwrap();
    let check = || invoke(root, &["check", "--json", "main.sp"], false);
    let id = |report: &Value| {
        report["diagnostics"][0]["hole"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let fill = |id: &str, ok| {
        invoke(
            root,
            &["check-fill", "main.sp", "--hole", id, "--expr", "api.n"],
            ok,
        )
    };
    let original = id(&check());
    fill(&original, true);
    fs::write(&api, "pub static n = 43;").unwrap();
    fill(&original, false);
    fs::write(
        &file,
        "import api; static main: Int = @{}; static other: Int = @{};",
    )
    .unwrap();
    assert_eq!(
        fill(&id(&check()), false)["diagnostics"][0]["code"],
        "unsolved_hole"
    );
}

#[test]
fn an_imported_hole_keeps_its_own_file_and_nested_law() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("main.sp"), "import api; static main = api.m.f();").unwrap();
    let api = "pub module m { pub fn f() -> Int { 2 * @{} } fn law() -> (f() ~= 6) { refl(6) } }";
    fs::write(root.join("api.sp"), api).unwrap();
    let report = invoke(root, &["check", "--json", "main.sp"], false);
    let d = &report["diagnostics"][0];
    assert_eq!(d["primary_span"]["file"], "api.sp");
    assert_eq!(
        d["hole"]["related_signatures"],
        json!(["pub fn f() -> Int", "fn law() -> (f() ~= 6)"])
    );
    let id = d["hole"]["id"].as_str().unwrap();
    let edit = invoke(
        root,
        &["check-fill", "main.sp", "--hole", id, "--expr", "1 + 2"],
        true,
    );
    assert_eq!(edit["file"], "api.sp");
    assert_eq!(edit["byte_start"], api.find("@{}").unwrap());
    assert_eq!(edit["replacement"], "(1 + 2)");
}
