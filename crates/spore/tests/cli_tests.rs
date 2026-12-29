use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn installed_commands_work_without_a_shell_or_path_lookup() {
    let examples = repo_root().join("examples");
    let run = |binary, args: &[&str]| {
        Command::new(binary)
            .current_dir(&examples)
            .env("PATH", "")
            .args(args)
            .output()
            .unwrap()
    };
    let sp = env!("CARGO_BIN_EXE_sp");
    for args in [
        ["c", "exprc.sp"],
        ["t", "exprc.sp"],
        ["fmt", "--help"],
        ["check-fill", "--help"],
        ["search", "--help"],
        ["install", "--help"],
    ] {
        let out = run(sp, &args);
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
    assert_eq!(run(sp, &["r", "grow.sp"]).stdout, b"42\n");
    let temp = tempfile::tempdir().unwrap();
    let output = temp
        .path()
        .join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let built = run(sp, &["b", "grow.sp", "-o", output.to_str().unwrap()]);
    assert!(built.status.success(), "{built:?}");
    assert_eq!(Command::new(output).output().unwrap().stdout, b"42\n");
    for compiler in [env!("CARGO_BIN_EXE_sporec"), env!("CARGO_BIN_EXE_spc")] {
        let result = run(compiler, &["run", "--json", "grow.sp"]);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["value"],
            "42"
        );
    }
    for runner in [env!("CARGO_BIN_EXE_spx"), env!("CARGO_BIN_EXE_sporex")] {
        assert_eq!(run(runner, &["grow.sp"]).stdout, b"42\n");
        for arg in [
            "--help",
            "--fetch",
            "--allow-argv-read",
            "--allow-argv-exec=0,:::",
            "a * $HOME",
        ] {
            let out = run(runner, &["./platform", arg]);
            assert!(out.status.success(), "{arg}: {out:?}");
            assert_eq!(out.stdout, arg.as_bytes());
        }
        assert_eq!(run(runner, &["./platform", "--", "--"]).stdout, b"--");
        assert_eq!(run(runner, &["./platform"]).status.code(), Some(2));
    }
    assert_eq!(run(sp, &["x", "./platform", "hello"]).stdout, b"hello");
}

#[test]
fn denied_warnings_keep_structured_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.sp");
    std::fs::write(&file, "fn keep[A, unused:A](item:A) -> A { item }").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["check", "--deny-warnings", "--json"])
        .arg(file)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let events = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter::<serde_json::Value>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(events[0]["diagnostic"]["code"], "W_IMPLICIT_UNINFERABLE");
    assert_eq!(events[1]["status"], "error");
    assert_eq!(events[1]["warning_diagnostics"][0], events[0]["diagnostic"]);
}

#[test]
fn scaffold_check_and_run_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("demo");
    let new_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["new", app.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(new_out.status.success(), "{new_out:?}");

    let invoke = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
        cmd.current_dir(&app);
        cmd
    };
    let empty = dir.path().join("empty");
    let cold = invoke()
        .env("SPORE_HOME", &empty)
        .arg("check")
        .output()
        .unwrap();
    assert!(!cold.status.success());
    assert!(!empty.exists());
    for verb in ["check", "test"] {
        let out = invoke().arg(verb).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    #[cfg(unix)]
    {
        let run = invoke().arg("run").output().unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"Hello, Spore!\n");
    }
    let manifest = app.join("spore.toml");
    let mut project: toml::Table = std::fs::read_to_string(&manifest).unwrap().parse().unwrap();
    std::fs::remove_file(app.join("spore.lock")).unwrap();
    for fields in [
        "rev = 'main'",
        "path = '.', rev = 'main'",
        "branch = 'main'",
    ] {
        let dep = format!("{{ git = 'https://github.com/spore-lang/basic-cli', {fields} }}");
        project["dependencies"]["basic-cli"] = dep.parse::<toml::Value>().unwrap();
        std::fs::write(&manifest, toml::to_string(&project).unwrap()).unwrap();
        let out = invoke()
            .env("SPORE_HOME", &empty)
            .arg("fetch")
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(!empty.exists());
    }
}

#[test]
fn canonical_examples_check_and_run_with_expected_values() {
    let examples = repo_root().join("examples");
    let expected = [
        ("calendar.sp", "146097"),
        (
            "exprc.sp",
            "(-41, List[Int].Item { value: -41, rest: List[Int].Empty {} })",
        ),
        (
            "float_bounds.sp",
            "Enclosure[tenth].Bounds { lower: F32.from_bits(1036831948), upper: F32.from_bits(1036831949) }",
        ),
        ("grow.sp", "42"),
        ("tick.sp", "23"),
        ("products.sp", "(12, 12, 12)"),
        ("tasks.sp", "41"),
        ("driver.sp", "(12356, 10)"),
        ("cancellation.sp", "(19, 197)"),
        ("plan.sp", "(125, 1253, 3)"),
        ("counter.sp", "1"),
        ("projection.sp", "7"),
        ("paths.sp", "9"),
        ("algebra.sp", "41"),
        (
            "monad.sp",
            "(Option[Int].Some { value: 41 }, Option[Int].None {})",
        ),
    ];
    for (file, want) in expected {
        let path = examples.join(file);
        let run_out = Command::new(env!("CARGO_BIN_EXE_spore"))
            .args(["run", path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(run_out.status.success(), "{file}: {run_out:?}");
        let reference = Command::new(env!("CARGO_BIN_EXE_spore"))
            .args(["run", "--interpret", path.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(reference.status.success(), "{file}: {reference:?}");
        assert_eq!(run_out.stdout, reference.stdout, "{file}");
        assert_eq!(
            String::from_utf8_lossy(&run_out.stdout).trim(),
            want,
            "unexpected output for {file}"
        );
    }
}

#[cfg(unix)]
#[test]
fn directory_example_requires_explicit_allow_file_read() {
    let path = repo_root().join("examples/directory.sp");
    let denied = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["run", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!denied.status.success());

    let allowed = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["run", "--allow-file-read", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(allowed.status.success(), "{allowed:?}");
    assert_eq!(String::from_utf8_lossy(&allowed.stdout).trim(), "true");
}

#[test]
fn format_check_diff_write_and_invalid_syntax() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.sp");
    let unformatted = "fn   add(a:Int,b:Int)->Int{a+b}\n";
    std::fs::write(&file, unformatted).unwrap();

    let check_fail = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["format", "--check", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!check_fail.status.success());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), unformatted);

    let diff_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["format", "--diff", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!diff_out.status.success());
    let diff_stdout = String::from_utf8_lossy(&diff_out.stdout);
    assert!(diff_stdout.contains("+fn add(a: Int, b: Int) -> Int { a + b }"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), unformatted);

    let write_ok = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["format", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(write_ok.status.success(), "{write_ok:?}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "fn add(a: Int, b: Int) -> Int { a + b }\n"
    );

    let check_ok = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["format", "--check", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(check_ok.status.success(), "{check_ok:?}");

    let broken = dir.path().join("broken.sp");
    std::fs::write(&broken, "fn bad(x: Int -> Int { x }\n").unwrap();
    let broken_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["format", broken.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!broken_out.status.success());
}
