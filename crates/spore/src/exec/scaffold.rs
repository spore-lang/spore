use crate::util::fail_message;
use std::path::Path;
use std::process::ExitCode;

pub(crate) fn exec_new(name: &str) -> ExitCode {
    let root = Path::new(name);
    if root.exists() {
        return fail_message(&format!("directory `{name}` already exists"), false);
    }
    let Some(pkg_name) = root.file_name().and_then(|n| n.to_str()).filter(|s| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    }) else {
        return fail_message("use letters, digits, '-' or '_' in the project name", false);
    };
    if pkg_name == "basic-cli" {
        return fail_message("the project name must differ from its platform", false);
    }
    let src_dir = root.join("src");
    if let Err(e) = std::fs::create_dir_all(&src_dir) {
        return fail_message(&format!("failed to create `{name}`: {e}"), false);
    }
    let manifest = include_str!("template/spore.toml").replace("app-name", pkg_name);
    let main_sp = include_str!("template/src/main.sp");
    let gitignore = "/target\n.artifacts/\n";
    if let Err(e) = std::fs::write(root.join("spore.toml"), manifest)
        .and_then(|()| std::fs::write(root.join("spore.lock"), include_str!("template/spore.lock")))
        .and_then(|()| std::fs::write(src_dir.join("main.sp"), main_sp))
        .and_then(|()| std::fs::write(root.join(".gitignore"), gitignore))
    {
        return fail_message(&format!("failed to write scaffold files: {e}"), false);
    }
    println!(
        "Created Spore project `{name}`. Run `spore fetch`, `spore test` and `spore run` inside it."
    );
    ExitCode::SUCCESS
}
