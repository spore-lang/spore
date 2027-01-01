//! Shared check and run output for the `spore` and `sporec` entry points.
use crate::{
    CheckFailure, CheckedFiles, Host,
    check::ParsedFiles,
    platform::{CheckedScript, ResolvedScript},
};
use sporec_diagnostics::{
    self as diagnostics, Diagnostic, JsonReport, ReportStatus, Severity, SourceFile, print_json,
};
use std::process::ExitCode;

/// Interpreted and native cases share one ordered test report.
pub fn report_tests<N: std::fmt::Display>(
    tests: impl IntoIterator<Item = (N, Result<bool, String>)>,
) -> u8 {
    let mut status = 0;
    for (name, test) in tests {
        match test {
            Ok(true) => println!("ok {name}"),
            other => {
                status = 1;
                eprintln!(
                    "FAILED {name}: {}",
                    other.err().as_deref().unwrap_or("returned false")
                );
            }
        }
    }
    status
}

#[cfg(feature = "native")]
pub fn cache_command() -> impl bpaf::Parser<bool> {
    use bpaf::*;
    let stats = pure(false)
        .to_options()
        .descr("Show active caches, directory and usage as JSON")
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
        .descr("Inspect local check and native caches")
        .footer(
            "On Unix, check and native are enabled by default. Select a list under [cache] in \
             ~/.config/spore/config.toml (enabled = [\"check\"] or [] to disable). \
             SPORE_CACHE accepts comma-separated names (check,native), all or off. \
             SPORE_CACHE_DIR overrides the directory (default ~/.cache/spore).",
        )
        .command("cache")
}

pub fn check(paths: &[&str], verbose: bool, json: bool, deny_warnings: bool) -> ExitCode {
    check_target(
        ParsedFiles::read(paths).map(ResolvedScript::Standalone),
        verbose,
        json,
        deny_warnings,
    )
}

/// Only the CLI status path can use a previous success. Callers that need
/// signatures, an image or a fill must still consume the resolved target.
pub fn check_target(
    input: Result<ResolvedScript, CheckFailure>,
    verbose: bool,
    json: bool,
    deny_warnings: bool,
) -> ExitCode {
    check_target_with(input, verbose, json, deny_warnings, None)
}

/// A watch process can retain termination work across whole-target misses.
pub fn check_target_with(
    input: Result<ResolvedScript, CheckFailure>,
    verbose: bool,
    json: bool,
    deny_warnings: bool,
    session: Option<&mut crate::CheckSession>,
) -> ExitCode {
    let target = match input {
        Ok(target) => target,
        Err(err) => return report_failure(err, json),
    };
    #[cfg(feature = "native")]
    let pending = if verbose {
        None
    } else {
        use std::ops::ControlFlow;
        match crate::cache::check::lookup(&target) {
            ControlFlow::Break(sources) => return report_check(sources, &[], json, deny_warnings),
            ControlFlow::Continue(pending) => pending,
        }
    };
    #[cfg(feature = "native")]
    let session = session.filter(|_| !verbose && crate::cache::CACHE.enabled("check"));
    let (sources, warnings) = match target.check_with(session) {
        Ok(CheckedScript::Standalone(files)) => {
            if verbose {
                return report_files(&files, verbose, json, deny_warnings);
            }
            (files.sources, files.warnings)
        }
        Ok(CheckedScript::Application(app)) => {
            if verbose && !json {
                println!(
                    "checked platform {} ({})",
                    app.origin().package,
                    app.origin().target
                );
            }
            (app.sources, app.warnings)
        }
        Err(err) => return report_failure(err, json),
    };
    #[cfg(feature = "native")]
    if warnings.is_empty()
        && let Some(pending) = pending
    {
        pending.publish();
    }
    report_check(&sources, &warnings, json, deny_warnings)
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
