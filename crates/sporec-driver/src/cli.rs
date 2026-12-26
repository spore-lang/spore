//! Shared check and run output for the `spore` and `sporec` entry points.
use crate::{CheckFailure, CheckedFiles, Host};
use sporec_diagnostics::{
    self as diagnostics, Diagnostic, JsonReport, ReportStatus, Severity, SourceFile, print_json,
};
use std::process::ExitCode;

#[cfg(feature = "native")]
pub fn cache_command() -> impl bpaf::Parser<bool> {
    use bpaf::*;
    let stats = pure(false)
        .to_options()
        .descr("Show native cache usage as JSON")
        .command("stats");
    let gc = long("dry-run")
        .help("Preview removal without writing")
        .switch()
        .map(|dry| !dry)
        .to_options()
        .descr("Trim the native cache to its byte budget")
        .command("gc");
    construct!([stats, gc])
        .to_options()
        .descr("Inspect the builder's SPORE_NATIVE_CACHE")
        .command("cache")
}

pub fn check(paths: &[&str], verbose: bool, json: bool, deny_warnings: bool) -> ExitCode {
    let checked = match CheckedFiles::check(paths) {
        Ok(checked) => checked,
        Err(err) => return report_failure(err, json),
    };
    report_files(&checked, verbose, json, deny_warnings)
}

pub fn report_files(
    checked: &CheckedFiles,
    verbose: bool,
    json: bool,
    deny_warnings: bool,
) -> ExitCode {
    if verbose && !json {
        for (name, ty) in &checked.signatures {
            if let Some((owner, member)) = name.rsplit_once(".#instance:") {
                println!("instance {owner}.{member}: {ty}");
            } else {
                println!("{name}: {ty}");
            }
        }
    }
    report_check(&checked.sources, &checked.warnings, json, deny_warnings)
}

pub fn run(file: &str, allow_file_read: bool, json: bool) -> ExitCode {
    let checked = match CheckedFiles::check(&[file]) {
        Ok(checked) => checked,
        Err(err) => return report_failure(err, json),
    };
    run_checked(&checked, allow_file_read, json)
}

pub fn run_checked(checked: &CheckedFiles, allow_file_read: bool, json: bool) -> ExitCode {
    report_warnings(&checked.sources, &checked.warnings, json);
    let host = if allow_file_read {
        Host::FileRead
    } else {
        Host::Pure
    };
    match checked.run_with(host) {
        Ok(value) => {
            if json {
                print_json(&serde_json::json!({ "status": "ok", "value": value }));
            } else {
                println!("{value}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => diagnostics::exit_with_message_error(&message, json),
    }
}

pub fn report_warnings(sources: &[SourceFile], warnings: &[Diagnostic], json: bool) {
    if json {
        for warning in warnings {
            print_json(
                &JsonReport::new()
                    .with_severity(Severity::Warning)
                    .with_message(diagnostics::diagnostic_message_line(warning))
                    .with_diagnostic(warning),
            );
        }
    } else if !warnings.is_empty() {
        diagnostics::render_diagnostics_human_with_sources(sources, warnings);
    }
}

pub fn report_check(
    sources: &[SourceFile],
    warnings: &[Diagnostic],
    json: bool,
    deny_warnings: bool,
) -> ExitCode {
    report_warnings(sources, warnings, json);
    if deny_warnings && !warnings.is_empty() {
        if !json {
            return diagnostics::exit_with_message_error("warnings are denied", false);
        }
        print_json(
            &JsonReport::new()
                .with_status(ReportStatus::Error)
                .with_message("warnings are denied")
                .with_warnings(&diagnostics::diagnostic_message_lines(warnings))
                .with_warning_diagnostics(warnings),
        );
        return ExitCode::FAILURE;
    }
    if json {
        print_json(
            &JsonReport::new()
                .with_status(ReportStatus::Ok)
                .with_errors(&[]),
        );
    } else {
        println!("no errors ({} files)", sources.len());
    }
    ExitCode::SUCCESS
}

pub fn report_failure(failure: CheckFailure, json: bool) -> ExitCode {
    match failure {
        CheckFailure::Diagnostics {
            sources,
            diagnostics,
        } => diagnostics::exit_with_diagnostics_error_with_sources(&sources, &diagnostics, json),
        CheckFailure::Message(message) => diagnostics::exit_with_message_error(&message, json),
    }
}
