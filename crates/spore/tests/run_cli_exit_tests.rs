use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct TempProject {
    root: tempfile::TempDir,
}

impl TempProject {
    fn new() -> Self {
        Self {
            root: tempfile::tempdir().expect("temp project"),
        }
    }

    fn root(&self) -> &Path {
        self.root.path()
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.root().join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent dirs");
        }
        fs::write(&path, content).expect("write project file");
        path
    }
}

fn spore_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_spore"))
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate should live under repo/crates/spore")
        .to_path_buf()
}

fn stdout_json_lines(output: &Output) -> Vec<Value> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("expected JSON line ({error}), got: {line}"))
        })
        .collect()
}

fn assert_help_succeeds(args: &[&str], expected: &str) {
    let output = spore_cmd().args(args).output().expect("run spore help");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains(expected), "stdout: {stdout}");
}

fn assert_build_succeeded(output: &Output, artifact: &Path) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        artifact.is_file(),
        "expected native artifact at {}",
        artifact.display()
    );
    let metadata = fs::metadata(artifact).expect("artifact metadata");
    assert!(metadata.len() > 0, "artifact should not be empty");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("built native object"), "stdout: {stdout}");
    assert!(
        !stdout.contains("interpreter mode"),
        "build output should not claim interpreter mode: {stdout}"
    );
}

fn write_cli_project(project: &TempProject) -> PathBuf {
    project.write(
        "spore.toml",
        r#"
        [package]
        name = "demo"
        type = "application"

        [project]
        platform = "cli"
        default-entry = "app"

        [entries.app]
        path = "app.sp"

        [entries.repl]
        path = "tools/repl.sp"
        "#,
    );
    project.write(
        "src/app.sp",
        r#"
        import util

        fn main() -> () {
            helper()
        }
        "#,
    );
    project.write(
        "src/util.sp",
        r#"
        pub fn helper() -> () {}
        "#,
    );
    project.write(
        "src/tools/repl.sp",
        r#"
        import util

        fn main() -> () {
            helper()
        }
        "#,
    )
}

#[test]
fn help_output_does_not_panic() {
    assert_help_succeeds(&["--help"], "spore — the Spore language toolkit");
    assert_help_succeeds(&["new", "--help"], "Create a new Spore project");
    assert_help_succeeds(
        &["init", "--help"],
        "Initialize Spore project in current directory",
    );
    assert_help_succeeds(
        &["explain", "--help"],
        "Explain a Spore language concept or diagnostic code",
    );
}

#[test]
fn explain_concept_json_returns_concept_doc() {
    let output = spore_cmd()
        .args(["explain", "budget", "--json"])
        .output()
        .expect("run spore explain");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let json = stdout_json_lines(&output)
        .into_iter()
        .next()
        .expect("one json object");
    assert_eq!(json["id"], "budget");
    assert_eq!(json["related_seps"], serde_json::json!(["SEP-0004"]));
}

#[test]
fn explain_diagnostic_json_links_concepts() {
    let output = spore_cmd()
        .args(["explain", "B0101", "--json"])
        .output()
        .expect("run spore explain diagnostic");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let json = stdout_json_lines(&output)
        .into_iter()
        .next()
        .expect("one json object");
    assert_eq!(json["code"], "B0101");
    assert_eq!(json["concept_refs"], serde_json::json!(["budget"]));
}

#[test]
fn standalone_run_ignores_return_value_by_default() {
    let project = TempProject::new();
    let file = project.write("main.sp", "fn main() -> I64 { 42 }\n");

    let output = spore_cmd()
        .args(["run", file.to_str().expect("utf-8 path")])
        .output()
        .expect("run spore");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).trim().is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn standalone_run_rejects_console_builtins() {
    // `println` is not available in standalone mode; it must be rejected at type-check time.
    let project = TempProject::new();
    let file = project.write(
        "main.sp",
        r#"
        fn main() -> () uses [Console] {
            println("hello");
            return
        }
        "#,
    );

    let output = spore_cmd()
        .args(["run", file.to_str().expect("utf-8 path")])
        .output()
        .expect("run spore");

    assert!(
        !output.status.success(),
        "expected failure because println is undefined in standalone mode"
    );
}

#[test]
fn standalone_run_json_omits_completion_value() {
    let project = TempProject::new();
    let file = project.write("main.sp", "fn main() -> I64 { 42 }\n");

    let output = spore_cmd()
        .args(["run", "--json", file.to_str().expect("utf-8 path")])
        .output()
        .expect("run spore");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("\"status\":\"ok\""), "stdout: {stdout}");
    assert!(!stdout.contains("\"value\""), "stdout: {stdout}");
}

#[test]
fn standalone_build_writes_native_object_file() {
    let project = TempProject::new();
    let file = project.write(
        "main.sp",
        r#"
        fn choose(flag: Bool) -> Bool {
            if flag { true } else { false }
        }

        fn main() -> Bool {
            choose(true)
        }
        "#,
    );
    let artifact = file.with_extension("o");

    let output = spore_cmd()
        .args(["build", file.to_str().expect("utf-8 path")])
        .output()
        .expect("run spore build");

    assert_build_succeeded(&output, &artifact);
}

#[test]
fn stdlib_property_suite_passes_via_cli() {
    let stdlib = repo_root().join("stdlib");
    let files = [
        "math.sp",
        "string.sp",
        "collections.sp",
        "char.sp",
        "set.sp",
        "dict.sp",
    ];
    let mut cmd = spore_cmd();
    cmd.args(["test", "--json"]);
    for file in files {
        cmd.arg(stdlib.join(file));
    }

    let output = cmd.output().expect("run spore test for stdlib properties");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let reports = stdout_json_lines(&output);
    let (summary, events) = reports
        .split_last()
        .expect("stdlib property run should emit a summary JSON line");
    assert!(
        events.iter().all(|event| event["severity"] == "warning"),
        "non-warning event before summary: {reports:?}"
    );
    let json = summary;
    assert_eq!(json["status"], "ok");
    assert_eq!(json["failed"].as_u64(), Some(0));
    assert!(
        json["passed"].as_u64().is_some_and(|passed| passed >= 100),
        "expected stdlib property coverage, got: {json}"
    );
}

#[test]
fn standalone_build_rejects_native_unsupported_source_explicitly() {
    let project = TempProject::new();
    let file = project.write("main.sp", "fn main() -> Str { \"hello\" }\n");

    let output = spore_cmd()
        .args(["build", file.to_str().expect("utf-8 path")])
        .output()
        .expect("run spore build");

    assert!(!output.status.success(), "expected native build failure");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("native build unavailable"),
        "stderr: {stderr}"
    );
    assert!(
        stderr.contains("unsupported native backend feature"),
        "stderr: {stderr}"
    );
}

#[test]
fn project_build_without_argument_uses_default_target() {
    let project = TempProject::new();
    write_cli_project(&project);
    let artifact = project.root().join("target/native/app.o");

    let output = spore_cmd()
        .arg("build")
        .current_dir(project.root())
        .output()
        .expect("run spore build");

    assert_build_succeeded(&output, &artifact);
}

#[test]
fn project_build_accepts_dot_for_project_root() {
    let project = TempProject::new();
    write_cli_project(&project);
    let artifact = project.root().join("target/native/app.o");

    let output = spore_cmd()
        .args(["build", "."])
        .current_dir(project.root())
        .output()
        .expect("run spore build");

    assert_build_succeeded(&output, &artifact);
}

#[test]
fn project_build_accepts_project_directory_argument() {
    let project = TempProject::new();
    write_cli_project(&project);
    let artifact = project.root().join("target/native/app.o");

    let output = spore_cmd()
        .args(["build", project.root().to_str().expect("utf-8 path")])
        .output()
        .expect("run spore build");

    assert_build_succeeded(&output, &artifact);
}

#[test]
fn project_build_file_in_project_writes_project_relative_artifact() {
    let project = TempProject::new();
    let module = write_cli_project(&project);
    let artifact = project.root().join("target/native/tools/repl.o");

    let output = spore_cmd()
        .args(["build", module.to_str().expect("utf-8 path")])
        .output()
        .expect("run spore build");

    assert_build_succeeded(&output, &artifact);
}

#[test]
fn project_build_surfaces_ambiguous_import_errors() {
    let project = TempProject::new();
    project.write(
        "spore.toml",
        r#"
        [package]
        name = "demo"
        type = "application"

        [project]
        platform = "cli"
        default-entry = "app"

        [entries.app]
        path = "app.sp"
        "#,
    );
    project.write(
        "src/app.sp",
        r#"
        import left
        import right

        fn main() -> () {
            helper()
        }
        "#,
    );
    project.write("src/left.sp", "pub fn helper() -> () {}\n");
    project.write("src/right.sp", "pub fn helper() -> () {}\n");

    let output = spore_cmd()
        .arg("build")
        .current_dir(project.root())
        .output()
        .expect("run spore build");

    assert!(
        !output.status.success(),
        "expected ambiguous project build failure"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("ambiguous native project import"),
        "stderr: {stderr}"
    );
    assert!(stderr.contains("helper"), "stderr: {stderr}");
}

#[test]
fn project_basic_cli_exit_returns_requested_code_without_printing_value() {
    let project = TempProject::new();
    project.write(
        "spore.toml",
        r#"
        [package]
        name = "demo"
        type = "application"

        [project]
        platform = "basic-cli"
        default-entry = "app"

        [dependencies]
        basic-cli = { path = "vendor/basic-cli" }

        [entries.app]
        path = "app.sp"
        "#,
    );
    project.write(
        "vendor/basic-cli/spore.toml",
        r#"
        [package]
        name = "basic-cli"
        type = "platform"

        [platform]
        contract-module = "platform_contract"
        startup-contract = "main"
        adapter-function = "main_for_host"
        handled-effects = ["Exit"]
        "#,
    );
    project.write(
        "vendor/basic-cli/src/platform_contract.sp",
        r#"
        pub fn main() -> () {
            ?platform_startup_contract
        }

        pub fn main_for_host(app_main: () -> ()) -> () {
            app_main();
            return
        }
        "#,
    );
    project.write(
        "vendor/basic-cli/src/basic_cli/cmd.sp",
        r#"
        @foreign
        pub fn exit(code: U8) -> Never uses [Exit];
        "#,
    );
    let entry = project.write(
        "src/app.sp",
        r#"
        import basic_cli.cmd

        fn exit_code() -> U8 { 7u8 }

        fn main() -> () uses [Exit] {
            exit(exit_code())
        }
        "#,
    );

    let output = spore_cmd()
        .args(["run", entry.to_str().expect("utf-8 path")])
        .output()
        .expect("run spore");

    assert_eq!(
        output.status.code(),
        Some(7),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).trim().is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn standalone_properties_use_declaring_module_bindings_and_run_once() {
    let project = TempProject::new();
    project.write("a_unrelated.sp", "pub fn value() -> I64 { 7 }\n");
    project.write("leaf.sp", "pub fn source() -> I64 { 42 }\n");
    project.write(
        "wanted.sp",
        "import leaf\npub fn value() -> I64 { source() }\n",
    );
    for (expected, passes) in [(42, true), (7, false)] {
        project.write(
            "consumer.sp",
            &format!(
                "import wanted\nfn source() -> I64 {{ 99 }}\npub fn answer() -> I64\nproperties {{ correct(): answer() == {expected} }}\n{{ value() }}\n"
            ),
        );
        let output = spore_cmd()
            .current_dir(project.root())
            .args(["test", "--json", "."])
            .output()
            .expect("run standalone properties");
        let reports = stdout_json_lines(&output);
        let summary = reports.last().expect("property summary");
        assert_eq!(output.status.success(), passes, "{reports:?}");
        assert_eq!(summary["passed"], u64::from(passes), "{reports:?}");
        assert_eq!(summary["failed"], u64::from(!passes), "{reports:?}");
    }
}

#[test]
fn properties_call_callbacks_in_their_declaring_module() {
    let project = TempProject::new();
    project.write(
        "helpers.sp",
        r#"
        pub fn value(x: I64) -> I64 { x + 42 }
        pub fn make() -> (I64) -> I64 { |x: I64| value(x) }
        pub fn named() -> (I64) -> I64 { value }
    "#,
    );
    project.write(
        "consumer.sp",
        r#"
        import helpers
        fn value(x: I64) -> I64 { x + 7 }
        fn invoke(value: (I64) -> I64) -> I64 { value(0) }
        fn checked() -> I64
        properties {
            closure(): invoke(make()) == 42
            function(): invoke(named()) == 42
        }
        { 0 }
    "#,
    );
    let output = spore_cmd()
        .current_dir(project.root())
        .args(["test", "--json", "."])
        .output()
        .unwrap();
    let reports = stdout_json_lines(&output);
    assert!(output.status.success(), "{reports:?}");
    assert_eq!(reports.last().unwrap()["passed"], 2);
}

#[test]
fn project_entries_test_shared_properties_once_per_project() {
    let project = TempProject::new();
    write_cli_project(&project);
    let shared = "pub fn helper() -> () {}\npub fn one() -> I64\nproperties { correct(): one() == 1 }\n{ 1 }\n";
    project.write("src/util.sp", shared);
    let other = TempProject::new();
    write_cli_project(&other);
    let other_module = other.write("src/util.sp", shared);
    let output = spore_cmd()
        .current_dir(project.root())
        .args([
            "test",
            "--json",
            "src/app.sp",
            "src/tools/repl.sp",
            "src/util.sp",
        ])
        .arg(other_module)
        .output()
        .expect("run both project entries and their shared module");
    let reports = stdout_json_lines(&output);
    assert!(output.status.success(), "{reports:?}");
    assert_eq!(reports.last().unwrap()["passed"], 2, "{reports:?}");
}

#[test]
fn properties_without_generated_inputs_are_reported_as_skipped() {
    let project = TempProject::new();
    for (sampled, status, passed, failed) in [
        (
            "sampled(x: I64 when self == 1): identity(x) == x",
            "ok",
            1,
            0,
        ),
        (
            "sampled(x: I64 when self == 1): identity(x) != x",
            "fail",
            0,
            1,
        ),
        ("", "skipped", 0, 0),
    ] {
        project.write("refined.sp", &format!(
            "fn identity(x: I64) -> I64\nproperties {{\n{sampled}\nunsampled(x: I64 when self == 2): identity(x) != x\n}}\n{{ x }}\n"
        ));
        let output = spore_cmd()
            .current_dir(project.root())
            .args(["test", "--json", "refined.sp"])
            .output()
            .expect("run refined properties");
        let reports = stdout_json_lines(&output);
        let summary = reports.last().expect("property summary");
        assert_eq!(output.status.success(), failed == 0, "{summary}");
        assert_eq!(summary["status"], status, "{summary}");
        assert_eq!(summary["passed"], passed, "{summary}");
        assert_eq!(summary["failed"], failed, "{summary}");
        assert_eq!(summary["skipped"], 1, "{summary}");
    }
    let output = spore_cmd()
        .current_dir(project.root())
        .args(["test", "--verbose", "refined.sp"])
        .output()
        .expect("show skipped property");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unsampled") && stderr.contains("no test inputs"),
        "{stderr}"
    );
}

#[test]
fn mixed_targets_keep_standalone_imports_and_project_properties() {
    let project = TempProject::new();
    project.write(
        "app/spore.toml",
        r#"
        [package]
        name = "app"
        type = "application"
        [project]
        platform = "cli"
        default-entry = "app"
        [entries.app]
        path = "main.sp"
        "#,
    );
    project.write(
        "app/src/main.sp",
        r#"
        import helper
        fn answer() -> I64
        properties { project_value(): answer() == 7 }
        { value() }
        fn main() -> () { return }
        "#,
    );
    project.write("app/src/helper.sp", "pub fn value() -> I64 { 7 }\n");
    project.write(
        "flat/consumer.sp",
        r#"
        import helper
        fn answer() -> I64
        properties { standalone_value(): answer() == 42 }
        { value() }
        "#,
    );
    project.write("flat/helper.sp", "pub fn value() -> I64 { 42 }\n");

    let paths = ["flat/consumer.sp", "app/src/main.sp", "flat/helper.sp"];
    for command in ["check", "test"] {
        let output = spore_cmd()
            .current_dir(project.root())
            .args([command, "--json"])
            .args(paths)
            .output()
            .expect("run spore on mixed targets");
        let reports = stdout_json_lines(&output);
        assert!(output.status.success(), "{command}: {reports:?}");
        let summary = reports.last().expect("command summary");
        assert_eq!(summary["status"], "ok");
        if command == "test" {
            assert_eq!(summary["passed"], 2);
            assert_eq!(summary["failed"], 0);
        }
    }
}

#[test]
fn project_test_reuses_project_aware_import_resolution() {
    let project = TempProject::new();
    project.write(
        "spore.toml",
        r#"
        [package]
        name = "basic-cli"
        type = "platform"

        [platform]
        contract-module = "platform_contract"
        startup-contract = "main"
        adapter-function = "main_for_host"
        handled-effects = ["Console"]
        "#,
    );
    project.write(
        "src/platform_contract.sp",
        r#"
        pub fn main() -> () {
            ?platform_startup_contract
        }

        pub fn main_for_host(app_main: () -> ()) -> () {
            app_main();
            return
        }
        "#,
    );
    project.write(
        "src/basic_cli/stdout.sp",
        r#"
        @foreign
        pub fn println(s: Str) -> () uses [Console];
        "#,
    );
    project.write(
        "examples/hello-app/spore.toml",
        r#"
        [package]
        name = "hello-app"
        type = "application"

        [project]
        platform = "basic-cli"
        default-entry = "app"

        [entries.app]
        path = "main.sp"

        [dependencies]
        basic-cli = { path = "../.." }
        "#,
    );
    project.write(
        "examples/hello-app/src/main.sp",
        r#"
        import basic_cli.stdout as stdout

        fn local_identity(x: I64) -> I64
        properties {
            basic(): local_identity(42) == 42
        }
        {
            x
        }

        fn main() -> () uses [Console] {
            println("hello");
            return
        }
        "#,
    );

    let output = spore_cmd()
        .arg("test")
        .current_dir(project.root())
        .output()
        .expect("run spore test");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("1 properties passed"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn project_test_runs_properties_in_imported_embedded_law_modules() {
    let project = TempProject::new();
    project.write(
        "spore.toml",
        r#"
        [package]
        name = "law-checks"
        type = "application"

        [project]
        platform = "cli"
        default-entry = "app"

        [entries.app]
        path = "main.sp"
        "#,
    );
    project.write(
        "src/main.sp",
        r#"
        import spore.laws

        fn main() -> () {
            canonical_members_i32([1i32, 1i32, 2i32]);
            sum3_left_assoc_i32(20i32, 10i32, 12i32);
            return
        }
        "#,
    );

    let output = spore_cmd()
        .arg("test")
        .current_dir(project.root())
        .output()
        .expect("run spore test");

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("properties passed"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn next_check_reports_the_definition_file_and_respects_deny_warnings() {
    let project = TempProject::new();
    let defs = project.write(
        "defs.sp",
        "effect Ask {fn get() -> Int;}\nfn read() -[Ask]-> Int {perform Ask.get()}",
    );
    let caller = project.write(
        "caller.sp",
        "fn answer() -[Ask]-> Int {handle {read()} with {on Ask.get() => 1}}",
    );
    for deny in [false, true] {
        let mut command = spore_cmd();
        command.args(["check", "--next", "--json"]);
        if deny {
            command.arg("--deny-warnings");
        }
        let output = command.arg(&caller).arg(&defs).output().unwrap();
        assert_eq!(output.status.success(), !deny);
        let rows = stdout_json_lines(&output);
        assert_eq!(rows[0]["diagnostic"]["code"], "unused_effect");
        let span = &rows[0]["diagnostic"]["primary_span"];
        assert!(span["file"].as_str().unwrap().ends_with("caller.sp"));
        assert_eq!(span["range"]["start"]["col"], 15);
    }
}

#[test]
fn next_run_checks_before_resuming_and_prints_the_answer() {
    let project = TempProject::new();
    let file = project.write(
        "reply.sp",
        r#"
        effect Read {fn get() -> Int;}
        fn main() -> Int {
            handle {perform Read.get()+1} with {on Read.get() resume reply => reply(3)*2}
        }
    "#,
    );
    let run = || {
        spore_cmd()
            .args(["run", "--next", "--json"])
            .arg(&file)
            .output()
            .unwrap()
    };
    let result = run();
    assert!(result.status.success());
    assert_eq!(stdout_json_lines(&result)[0]["value"], "8");
    fs::write(&file, "fn main() -> Int {main()}").unwrap();
    let failed = run();
    assert!(!failed.status.success());
    assert_eq!(
        stdout_json_lines(&failed)[0]["diagnostics"][0]["code"],
        "undeclared_effect"
    );
}
