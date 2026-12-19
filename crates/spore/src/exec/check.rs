use crate::{exec::console, target::resolve_sp_targets, util::fail_message};
use std::process::ExitCode;

pub(crate) fn exec_check(files: &[String], verbose: bool, json: bool, deny: bool) -> ExitCode {
    if let [file] = files
        && let Some(project) = console::project(file)
    {
        return console::check(project, verbose, json, deny);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let paths = match resolve_sp_targets(files, &cwd) {
        Ok(paths) => paths,
        Err(message) => return fail_message(&message, json),
    };
    let path_strings: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let path_refs: Vec<&str> = path_strings.iter().map(String::as_str).collect();
    sporec_driver::cli::check(&path_refs, verbose, json, deny)
}
