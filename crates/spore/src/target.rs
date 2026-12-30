use sporec_driver::{
    CheckFailure,
    check::ParsedFiles,
    platform::{CheckedScript, ResolvedScript, Snapshot, Tool},
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub(crate) fn project(file: &str) -> Option<&Path> {
    let path = Path::new(file);
    if path.file_name().is_some_and(|name| name == "spore.toml") {
        return Some(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        );
    }
    path.join("spore.toml").is_file().then_some(path)
}

pub(crate) fn is_inline_script(file: &str) -> bool {
    sporec_driver::platform::is_inline_script(Path::new(file))
}

pub(crate) fn script_mode(file: &str, explicit: bool) -> bool {
    explicit || is_inline_script(file)
}

pub(crate) fn resolve(file: &str, inline: bool) -> Result<ResolvedScript, CheckFailure> {
    if inline {
        ResolvedScript::load(Path::new(file))
    } else if let Some(root) = project(file) {
        Snapshot::load(root).map(ResolvedScript::Application)
    } else {
        ParsedFiles::read(&[file]).map(ResolvedScript::Standalone)
    }
}

pub(crate) fn resolve_with_host(
    file: &str,
    inline: bool,
    host: Option<&Path>,
) -> Result<ResolvedScript, CheckFailure> {
    match (resolve(file, inline)?, host) {
        (target, None) => Ok(target),
        (ResolvedScript::Application(s), Some(path)) => {
            s.with_host(path).map(ResolvedScript::Application)
        }
        (_, Some(_)) => Err(CheckFailure::Message(
            "--host requires a platform project".into(),
        )),
    }
}

pub(crate) fn tool(
    target: &str,
    fetch: bool,
    host: Option<&Path>,
) -> Result<(Snapshot, Tool), CheckFailure> {
    let (snapshot, tool) = Snapshot::tool(target, fetch)?;
    let snapshot = match host {
        Some(path) => snapshot.with_host(path)?,
        None => snapshot,
    };
    Ok((snapshot, tool))
}

pub(crate) fn checked(file: &str, script: bool) -> Result<CheckedScript, CheckFailure> {
    resolve(file, script_mode(file, script))?.check()
}

const SKIPPED_DIRS: &[&str] = &[
    ".git",
    ".agents",
    ".artifacts",
    "target",
    "dist",
    "node_modules",
];

fn collect_sp_files_in_dir(dir: &Path, out: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read `{}`: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read `{}`: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| SKIPPED_DIRS.contains(&name))
            {
                continue;
            }
            collect_sp_files_in_dir(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "sp") {
            out.insert(path);
        }
    }
    Ok(())
}

pub(crate) fn resolve_sp_targets(inputs: &[String], cwd: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = BTreeSet::new();
    if inputs.is_empty() {
        collect_sp_files_in_dir(cwd, &mut found)?;
        if found.is_empty() {
            return Err(format!("no `.sp` files found in `{}`", cwd.display()));
        }
        return Ok(found.into_iter().collect());
    }
    for raw in inputs {
        let path = PathBuf::from(raw);
        if path.is_dir() {
            collect_sp_files_in_dir(&path, &mut found)?;
        } else if path.is_file() {
            found.insert(path);
        } else {
            return Err(format!("path `{raw}` does not exist"));
        }
    }
    if found.is_empty() {
        return Err("no `.sp` files found in the specified target(s)".into());
    }
    Ok(found.into_iter().collect())
}
