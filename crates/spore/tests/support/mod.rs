use std::{path::Path, process::Command};

pub fn build(dir: &Path, name: &str, grants: &[&str]) {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let source = examples.join(name);
    let executable = Path::new(name).file_stem().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .env("PATH", "")
        .arg("build")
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
