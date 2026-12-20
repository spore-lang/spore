use std::{env::consts::EXE_SUFFIX, fs, path::Path, process::Command};

fn spore(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
    cmd.current_dir(root).arg("build");
    cmd
}

#[test]
fn bundled_project_runs_after_all_sources_are_gone() {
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
fn a_missing_sdk_never_falls_back_to_a_bundle() {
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
