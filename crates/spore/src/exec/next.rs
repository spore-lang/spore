use super::check::report_warnings;
use crate::{
    report::{report_batch_check, report_batch_failure},
    target::resolve_sp_targets,
    util::fail_message,
};
use sporec_driver::{CheckReport, NextFiles};
use std::process::ExitCode;

pub(crate) fn exec_next_check(files: &[String], verbose: bool, json: bool, deny: bool) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let paths = match resolve_sp_targets(files, &cwd) {
        Ok(paths) => paths,
        Err(message) => return fail_message(&message, json),
    };
    let paths = paths
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>();
    let paths = paths.iter().map(|p| p.as_ref()).collect::<Vec<_>>();
    let checked = match NextFiles::check(&paths) {
        Ok(checked) => checked,
        Err(e) => return report_batch_failure(e, json),
    };
    if verbose && !json {
        for (name, ty) in &checked.signatures {
            println!("{name}: {ty}");
        }
    }
    report_batch_check(
        CheckReport::Success {
            sources: checked.sources,
            warnings: checked.warnings,
        },
        json,
        deny,
        &format!("no errors ({} files)", paths.len()),
    )
}

pub(crate) fn exec_next_run(file: &str, json: bool) -> ExitCode {
    let program = match NextFiles::check(&[file]) {
        Ok(checked) => checked,
        Err(e) => return report_batch_failure(e, json),
    };
    report_warnings(&program.sources, &program.warnings, json, false);
    match program.run() {
        Ok(value) => {
            if json {
                sporec_diagnostics::print_json(&serde_json::json!({"status":"ok","value":value}));
            } else {
                println!("{value}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => fail_message(&e, json),
    }
}
