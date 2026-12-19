use std::{path::Path, process::Command};

pub fn build(dir: &Path, name: &str, grants: &[&str]) {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let source = examples.join(name);
    let executable = Path::new(name).file_stem().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
    cmd.arg("build");
    if let Some(sdk) = std::env::var_os("SPORE_TEST_NATIVE_SDK") {
        cmd.arg("--native").arg(sdk);
    }
    let out = cmd
        .args(grants)
        .arg(source)
        .arg("-o")
        .arg(dir.join(executable))
        .output()
        .unwrap();
    assert!(out.status.success(), "{name}: {out:?}");
}

pub fn app(dir: &Path, name: &str) -> Command {
    let mut command = Command::new(dir.join(name));
    command.current_dir(dir).env_clear();
    command
}
