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
fn scaffold_check_and_run_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("demo");
    let new_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["new", app.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(new_out.status.success(), "{new_out:?}");

    let entry = app.join("src/main.sp");
    let check_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["check", entry.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(check_out.status.success(), "{check_out:?}");

    let run_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["run", entry.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run_out.status.success(), "{run_out:?}");
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "41");
}

#[test]
fn canonical_examples_check_and_run_with_expected_values() {
    let examples = repo_root().join("examples");
    let expected = [
        ("tick.sp", "23"),
        ("products.sp", "(1, 12, 12)"),
        ("tasks.sp", "41"),
        ("driver.sp", "(1256, 10)"),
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
