use crate::{
    exec::console,
    report::{report_batch_check, report_batch_failure},
    target::resolve_sp_targets,
    util::fail_message,
};
use sporec_driver::{CheckReport, CheckedFiles};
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
    let checked = match CheckedFiles::check(&path_refs) {
        Ok(checked) => checked,
        Err(err) => return report_batch_failure(err, json),
    };
    if verbose && !json {
        for (name, ty) in &checked.signatures {
            println!("{name}: {ty}");
        }
    }
    let count = checked.sources.len();
    report_batch_check(
        CheckReport::Success {
            sources: checked.sources,
            warnings: checked.warnings,
        },
        json,
        deny,
        &format!("no errors ({count} files)"),
    )
}
