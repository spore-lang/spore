use crate::{
    target::{project, resolve_sp_targets},
    util::fail_message,
};
use sporec_driver::{CheckedFiles, cli, platform::Checked};
use std::process::ExitCode;

pub(crate) fn exec_check(files: &[String], verbose: bool, json: bool, deny: bool) -> ExitCode {
    let single = match files {
        [] => Some("."),
        [file] => Some(file.as_str()),
        _ => None,
    };
    if let Some(root) = single.and_then(project) {
        let checked = match Checked::load(root) {
            Ok(checked) => checked,
            Err(err) => return cli::report_failure(err, json),
        };
        if verbose && !json {
            println!(
                "checked platform {} ({})",
                checked.origin().package,
                checked.origin().target
            );
        }
        return cli::report_check(&checked.sources, &checked.warnings, json, deny);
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
    cli::check(&path_refs, verbose, json, deny)
}

pub(crate) fn exec_check_fill(file: &str, id: &str, expression: &str) -> ExitCode {
    let result = if let Some(root) = project(file) {
        Checked::check_fill(root, id, expression)
    } else {
        CheckedFiles::check_fill(file, id, expression)
    };
    match result {
        Ok(edit) => {
            sporec_diagnostics::print_json(&edit);
            ExitCode::SUCCESS
        }
        Err(err) => cli::report_failure(err, true),
    }
}

pub(crate) fn exec_test(file: &str) -> ExitCode {
    let result = if let Some(root) = project(file) {
        Checked::load(root).map(|checked| checked.tests())
    } else {
        CheckedFiles::check(&[file]).map(|checked| checked.tests())
    };
    let tests = match result {
        Ok(tests) if tests.is_empty() => return fail_message("no test_ functions found", false),
        Ok(tests) => tests,
        Err(err) => return cli::report_failure(err, false),
    };
    let mut status = ExitCode::SUCCESS;
    for (name, test) in tests {
        match test {
            Ok(true) => println!("ok {name}"),
            other => {
                status = ExitCode::FAILURE;
                eprintln!(
                    "FAILED {name}: {}",
                    other.err().as_deref().unwrap_or("returned false")
                );
            }
        }
    }
    status
}
