use crate::{
    target::{checked, project, resolve_sp_targets, script_mode},
    util::fail_message,
};
use sporec_driver::{cli, platform::CheckedScript};
use std::process::ExitCode;

pub(crate) fn exec_check(
    files: &[String],
    script: bool,
    verbose: bool,
    json: bool,
    deny: bool,
) -> ExitCode {
    let single = match files {
        [] => Some("."),
        [file] => Some(file.as_str()),
        _ => None,
    };
    let inline = single.is_some_and(|file| script_mode(file, script));
    if script || inline || single.and_then(project).is_some() {
        let Some(file) = single else {
            return fail_message("expected one script path", json);
        };
        let checked = match checked(file, inline) {
            Ok(CheckedScript::Application(app)) => app,
            Ok(CheckedScript::Standalone(plain)) => {
                return cli::report_files(&plain, verbose, json, deny);
            }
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

pub(crate) fn exec_test(file: &str, script: bool) -> ExitCode {
    let result = checked(file, script).map(|target| match target {
        CheckedScript::Application(app) => app.tests(),
        CheckedScript::Standalone(plain) => plain.tests(),
    });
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
