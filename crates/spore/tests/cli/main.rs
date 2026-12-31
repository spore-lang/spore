mod build;
#[path = "../support/cache.rs"]
mod cache;
mod commands;
mod compiler;
mod doc;
mod holes;
mod platform;
mod project;
mod self_cmd;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn spore(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
    cmd.current_dir(dir);
    cmd
}

fn invoke(dir: &Path, args: &[&str]) -> Output {
    spore(dir).args(args).output().unwrap()
}

fn copy_console(dir: &Path) {
    let src = repo_root().join("examples/platform/console");
    fs::create_dir_all(dir.join("src")).unwrap();
    for file in ["spore.toml", "src/bridge.sp", "src/cli.sp", "src/native.sp"] {
        fs::copy(src.join(file), dir.join(file)).unwrap();
    }
}

fn copy_platform(root: &Path) {
    let src = repo_root().join("examples/platform");
    fs::create_dir_all(root.join("src")).unwrap();
    for file in ["spore.toml", "src/main.sp"] {
        fs::copy(src.join(file), root.join(file)).unwrap();
    }
    copy_console(&root.join("console"));
}
