use crate::util::fail_message;
use std::path::Path;
use std::process::ExitCode;

pub(crate) fn exec_new(name: &str) -> ExitCode {
    let root = Path::new(name);
    if root.exists() {
        return fail_message(&format!("directory `{name}` already exists"), false);
    }
    let src_dir = root.join("src");
    if let Err(e) = std::fs::create_dir_all(&src_dir) {
        return fail_message(&format!("failed to create `{name}`: {e}"), false);
    }
    let pkg_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("spore-app");
    let manifest = format!("[package]\nname = \"{pkg_name}\"\nversion = \"0.1.0\"\n");
    let main_sp = "pub fn add(a: Int, b: Int) -> Int {\n    a + b\n}\n\npub fn main() -> Int {\n    add(20, 21)\n}\n";
    let gitignore = "/target\n.artifacts/\n";
    if let Err(e) = std::fs::write(root.join("spore.toml"), manifest)
        .and_then(|()| std::fs::write(src_dir.join("main.sp"), main_sp))
        .and_then(|()| std::fs::write(root.join(".gitignore"), gitignore))
    {
        return fail_message(&format!("failed to write scaffold files: {e}"), false);
    }
    println!("Created Spore project `{name}`");
    ExitCode::SUCCESS
}
