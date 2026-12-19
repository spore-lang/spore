use crate::util::{EMPTY_DIAGNOSTICS, fail_deny_warnings, fail_message};
use sporec_diagnostics::{Diagnostic, SourceFile};
use std::process::ExitCode;

pub(crate) fn report_warnings(
    sources: &[SourceFile],
    warnings: &[Diagnostic],
    json_output: bool,
    deny_warnings: bool,
) -> Option<ExitCode> {
    if warnings.is_empty() {
        return None;
    }
    let warning_messages = sporec_diagnostics::diagnostic_message_lines(warnings);
    if json_output {
        for (warning, message) in warnings.iter().zip(warning_messages.iter()) {
            sporec_diagnostics::print_json(
                &sporec_diagnostics::JsonReport::new()
                    .with_severity(sporec_diagnostics::Severity::Warning)
                    .with_message(message.as_str())
                    .with_diagnostic(warning),
            );
        }
    } else {
        sporec_diagnostics::render_diagnostics_human_with_sources(sources, warnings);
    }
    if deny_warnings {
        Some(fail_deny_warnings(
            &warning_messages,
            Some(warnings),
            json_output,
        ))
    } else {
        None
    }
}

pub(crate) fn report_batch_check(
    report: sporec_driver::CheckReport,
    json_output: bool,
    deny_warnings: bool,
    human_success_message: &str,
) -> ExitCode {
    match report {
        sporec_driver::CheckReport::Success { sources, warnings } => {
            if let Some(exit) = report_warnings(&sources, &warnings, json_output, deny_warnings) {
                return exit;
            }
            if json_output {
                sporec_diagnostics::print_json(
                    &sporec_diagnostics::JsonReport::new()
                        .with_status(sporec_diagnostics::ReportStatus::Ok)
                        .with_errors(EMPTY_DIAGNOSTICS),
                );
            } else {
                println!("{human_success_message}");
            }
            ExitCode::SUCCESS
        }
        sporec_driver::CheckReport::Failure(failure) => report_batch_failure(failure, json_output),
    }
}

pub(crate) fn report_batch_failure(
    failure: sporec_driver::CheckFailure,
    json_output: bool,
) -> ExitCode {
    match failure {
        sporec_driver::CheckFailure::Diagnostics {
            sources,
            diagnostics,
        } => sporec_diagnostics::exit_with_diagnostics_error_with_sources(
            &sources,
            &diagnostics,
            json_output,
        ),
        sporec_driver::CheckFailure::Message(message) => fail_message(&message, json_output),
    }
}
