use std::{env::consts::EXE_SUFFIX, fs, path::Path, process::Command};

fn spore(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
    cmd.current_dir(root).arg("build");
    cmd
}

#[test]
fn native_project_runs_after_all_sources_are_gone() {
    let dist = tempfile::tempdir().unwrap();
    let app = dist.path().join(format!("relocated{EXE_SUFFIX}"));
    {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/platform");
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
            fs::copy(example.join(file), root.join(file)).unwrap();
        }
        let out = spore(root).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        fs::copy(root.join(format!("target/echo{EXE_SUFFIX}")), &app).unwrap();
        let manifest = root.join("console/spore.toml");
        fs::write(
            &manifest,
            fs::read_to_string(&manifest)
                .unwrap()
                .replace("spore-console-v1", "no-such-host"),
        )
        .unwrap();
        assert!(
            !spore(root)
                .arg("-o")
                .arg(&app)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let output = Command::new(&app)
        .current_dir(dist.path())
        .env_clear()
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"--help");
    assert_eq!(Command::new(app).output().unwrap().status.code(), Some(2));
}

#[test]
fn the_builder_no_longer_accepts_an_external_compiler() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("main.sp"), "static main = 42;").unwrap();
    let output = spore(root)
        .args(["--native", ".", "main.sp", "-o", "app"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!root.join("app").exists());
}

#[test]
fn native_build_rejects_cross_module_unfolding_before_emitting_code() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("api.sp"), "pub fn next(n: Int) -> Int { n + 1 }").unwrap();
    fs::write(
        root.join("main.sp"),
        "import api; static invalid: api.next(41) ~= 42 = refl(42); static main = 42;",
    )
    .unwrap();
    let out = spore(root).args(["main.sp", "-o", "app"]).output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("type_mismatch"),
        "{out:?}"
    );
    assert!(!root.join("app").exists());
}

#[test]
fn a_relocated_cli_builds_and_runs_offline_and_the_interpreter_is_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let cli = dir.path().join(format!("spore{EXE_SUFFIX}"));
    fs::copy(env!("CARGO_BIN_EXE_spore"), &cli).unwrap();
    fs::write(
        dir.path().join("main.sp"),
        "static main = 18446744073709551616 + 1;",
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(&cli)
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", "")
            .env("SPORE_NATIVE_CACHE_REPORT", "1")
            .env("SPORE_NATIVE_CACHE", dir.path().join("cache"))
            .args(args)
            .output()
            .unwrap()
    };
    let build = invoke(&["build", "main.sp"]);
    assert!(build.status.success(), "{build:?}");
    let run = invoke(&["run", "main.sp", "--json"]);
    let reference = invoke(&["run", "--interpret", "main.sp", "--json"]);
    assert!(
        run.status.success() && reference.status.success(),
        "{run:?} {reference:?}"
    );
    assert_eq!(run.stdout, reference.stdout);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&run.stdout).unwrap()["value"],
        "18446744073709551617"
    );
    #[cfg(unix)]
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("hit managed"),
        "{run:?}"
    );
    assert!(reference.stderr.is_empty());
    fs::remove_file(cli).unwrap();
    fs::remove_file(dir.path().join("main.sp")).unwrap();
    let app = Command::new(dir.path().join(format!("target/main{EXE_SUFFIX}")))
        .env_clear()
        .output()
        .unwrap();
    assert_eq!(app.stdout, b"18446744073709551617\n");
}

#[test]
fn standalone_entry_is_validated_but_not_executed_during_build() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let app = root.join(format!("result{EXE_SUFFIX}"));
    let script = root.join("main.sp");
    let build = || {
        spore(root)
            .arg("main.sp")
            .arg("-o")
            .arg(&app)
            .output()
            .unwrap()
    };
    fs::write(&script, "fn main(n: Int) -> Int { n }").unwrap();
    assert!(!build().status.success());
    assert!(!app.exists());
    fs::write(&script, "fn main() -> Int { 21 * 2 }").unwrap();
    assert!(
        !spore(root)
            .args(["main.sp", "-o", "main.sp"])
            .output()
            .unwrap()
            .status
            .success()
    );
    for n in [41, 42] {
        fs::write(&script, format!("fn main() -> Int {{ {n} }}")).unwrap();
        let out = build();
        assert!(out.status.success(), "{out:?}");
        fs::remove_file(&script).unwrap();
        let run = Command::new(&app)
            .current_dir(root)
            .env_clear()
            .output()
            .unwrap();
        assert_eq!(run.stdout, format!("{n}\n").as_bytes(), "{run:?}");
    }
}
