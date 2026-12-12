use std::collections::BTreeMap;
use std::process::ExitCode;

use owo_colors::OwoColorize;
use serde_json::json;

use crate::report::{report_batch_check, report_batch_failure, report_single_file_check};
use crate::target::{SpTargetGroup, resolve_project_aware_sp_targets};
use crate::util::{fail_deny_warnings, fail_human, fail_message, read_source, read_source_message};

pub(super) fn report_warnings(
    sources: &[sporec_diagnostics::SourceFile],
    warnings: &[sporec_diagnostics::Diagnostic],
    json_output: bool,
    deny_warnings: bool,
) -> Option<ExitCode> {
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

    if !warnings.is_empty() && deny_warnings {
        Some(fail_deny_warnings(
            &warning_messages,
            Some(warnings),
            json_output,
        ))
    } else {
        None
    }
}

#[derive(Default)]
struct PropertySummary {
    passed: usize,
    failed: usize,
    skipped: usize,
}

impl PropertySummary {
    fn record(&mut self, results: &[sporec_driver::PropertyResult], verbose: bool, json: bool) {
        for result in results {
            if result.passed {
                self.passed += 1;
                if verbose && !json {
                    eprintln!(
                        "  {} {} :: property \"{}\"",
                        "✓".green(),
                        result.fn_name,
                        result.label
                    );
                }
            } else if result.skipped() {
                self.skipped += 1;
                if verbose && !json {
                    eprintln!(
                        "  - {} :: property \"{}\" skipped (no test inputs)",
                        result.fn_name, result.label
                    );
                }
            } else {
                self.failed += 1;
                if !json {
                    eprintln!(
                        "  {} {} :: property \"{}\" — {}",
                        "✗".red(),
                        result.fn_name,
                        result.label,
                        result.error.as_deref().unwrap_or("assertion failed")
                    );
                }
            }
        }
    }

    fn finish(self, json_output: bool) -> ExitCode {
        let Self {
            passed,
            failed,
            skipped,
        } = self;
        let evaluated = passed + failed;
        if json_output {
            use sporec_diagnostics::ReportStatus;
            let status = if failed > 0 {
                ReportStatus::Fail
            } else if evaluated == 0 && skipped > 0 {
                ReportStatus::Skipped
            } else {
                ReportStatus::Ok
            };
            sporec_diagnostics::print_json(&json!({
                "status": status, "passed": passed, "failed": failed, "skipped": skipped,
            }));
        } else {
            if failed > 0 {
                eprintln!(
                    "\n{}: {failed} of {evaluated} properties failed",
                    "FAIL".red().bold()
                );
            } else if passed > 0 {
                eprintln!("\n{} {passed} properties passed", "✓".green());
            } else if skipped == 0 {
                eprintln!("note: no properties found");
            }
            if skipped > 0 {
                eprintln!("{skipped} properties skipped (no test inputs)");
            }
        }
        if failed > 0 {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}

pub(crate) fn exec_check(
    files: &[String],
    verbose: bool,
    json_output: bool,
    deny_warnings: bool,
) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let targets = match resolve_project_aware_sp_targets(files, &cwd) {
        Ok(targets) => targets,
        Err(e) => return fail_human(&e),
    };
    if targets.groups.is_empty() {
        if !json_output {
            eprintln!("note: no .sp files found");
        }
        return ExitCode::SUCCESS;
    }

    if targets.file_count > 1 {
        let mut merged_sources = Vec::new();
        let mut merged_warnings = Vec::new();
        for group in &targets.groups {
            let report = match group {
                SpTargetGroup::Project { root, entry } => sporec_driver::check_project(root, entry),
                SpTargetGroup::Standalone(paths) => {
                    let paths: Vec<_> = paths.iter().map(String::as_str).collect();
                    sporec_driver::check_files(&paths)
                }
            };
            match report {
                sporec_driver::CheckReport::Success { sources, warnings } => {
                    merged_sources.extend(sources);
                    merged_warnings.extend(warnings);
                }
                sporec_driver::CheckReport::Failure(failure) => {
                    return report_batch_failure(failure, json_output);
                }
            }
        }
        let success_message = format!("{} no errors ({} files)", "✓".green(), targets.file_count);
        report_batch_check(
            sporec_driver::CheckReport::Success {
                sources: merged_sources,
                warnings: merged_warnings,
            },
            json_output,
            deny_warnings,
            &success_message,
        )
    } else {
        let target = &targets.groups[0];
        if verbose {
            let result = match target {
                SpTargetGroup::Project { root, entry } => {
                    if deny_warnings {
                        match sporec_driver::check_project(root, entry) {
                            sporec_driver::CheckReport::Success { sources, warnings } => {
                                if let Some(exit_code) =
                                    report_warnings(&sources, &warnings, false, true)
                                {
                                    return exit_code;
                                }
                            }
                            sporec_driver::CheckReport::Failure(
                                sporec_driver::CheckFailure::Diagnostics {
                                    sources,
                                    diagnostics,
                                },
                            ) => {
                                return sporec_diagnostics::exit_with_diagnostics_error_with_sources(
                                    &sources,
                                    &diagnostics,
                                    false,
                                );
                            }
                            sporec_driver::CheckReport::Failure(
                                sporec_driver::CheckFailure::Message(message),
                            ) => {
                                return fail_human(&message);
                            }
                        }
                    }
                    sporec_driver::check_project_verbose(root, entry)
                }
                SpTargetGroup::Standalone(paths) => {
                    let path = &paths[0];
                    let source = match read_source(path) {
                        Ok(s) => s,
                        Err(c) => return c,
                    };
                    if deny_warnings {
                        match sporec_driver::check_source_file(path, &source) {
                            sporec_driver::SourceCheckReport::Success {
                                source: canonical_source,
                                warnings,
                            } => {
                                if let Some(exit_code) = report_warnings(
                                    std::slice::from_ref(&canonical_source),
                                    &warnings,
                                    false,
                                    true,
                                ) {
                                    return exit_code;
                                }
                            }
                            sporec_driver::SourceCheckReport::Failure(
                                sporec_driver::SourceCheckFailure::Diagnostics {
                                    source,
                                    diagnostics,
                                },
                            ) => {
                                return sporec_diagnostics::exit_with_diagnostics_error(
                                    &source,
                                    &diagnostics,
                                    false,
                                );
                            }
                            sporec_driver::SourceCheckReport::Failure(
                                sporec_driver::SourceCheckFailure::Message(message),
                            ) => return fail_human(&message),
                        }
                    }
                    sporec_driver::check_verbose(&source)
                }
            };

            match result {
                Ok(detail) => {
                    print!("{detail}");
                    ExitCode::SUCCESS
                }
                Err(msg) => {
                    if let SpTargetGroup::Project { root, entry } = target {
                        match sporec_driver::check_project(root, entry) {
                            sporec_driver::CheckReport::Failure(
                                sporec_driver::CheckFailure::Diagnostics {
                                    sources,
                                    diagnostics,
                                },
                            ) => {
                                return sporec_diagnostics::exit_with_diagnostics_error_with_sources(
                                    &sources,
                                    &diagnostics,
                                    false,
                                );
                            }
                            sporec_driver::CheckReport::Failure(
                                sporec_driver::CheckFailure::Message(message),
                            ) => {
                                return fail_human(&message);
                            }
                            sporec_driver::CheckReport::Success { .. } => {}
                        }
                    }
                    fail_human(&msg)
                }
            }
        } else {
            match target {
                SpTargetGroup::Project { root, entry } => report_batch_check(
                    sporec_driver::check_project(root, entry),
                    json_output,
                    deny_warnings,
                    "✓ no errors",
                ),
                SpTargetGroup::Standalone(paths) => {
                    let path = &paths[0];
                    let source = match read_source_message(path) {
                        Ok(s) => s,
                        Err(message) => return fail_message(&message, json_output),
                    };
                    report_single_file_check(
                        path,
                        &source,
                        json_output,
                        deny_warnings,
                        "✓ no errors",
                    )
                }
            }
        }
    }
}

pub(crate) fn exec_test(
    files: &[String],
    verbose: bool,
    json_output: bool,
    deny_warnings: bool,
) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let targets = match resolve_project_aware_sp_targets(files, &cwd) {
        Ok(targets) => targets,
        Err(e) => return fail_message(&e, json_output),
    };
    if targets.groups.is_empty() {
        if !json_output {
            eprintln!("note: no .sp files found");
        }
        return ExitCode::SUCCESS;
    }

    let mut summary = PropertySummary::default();
    let mut tested_by_project = BTreeMap::new();

    for group in &targets.groups {
        let property_results = match group {
            SpTargetGroup::Project { root, entry } => {
                let project = match sporec_driver::CheckedProject::check(root, entry) {
                    Ok(project) => project,
                    Err(failure) => return report_batch_failure(failure, json_output),
                };
                if let Some(exit_code) = report_warnings(
                    &project.sources,
                    &project.warnings,
                    json_output,
                    deny_warnings,
                ) {
                    return exit_code;
                }
                project.test_properties_once(tested_by_project.entry(root).or_default())
            }
            SpTargetGroup::Standalone(paths) if targets.file_count > 1 => {
                let paths: Vec<_> = paths.iter().map(String::as_str).collect();
                let batch = match sporec_driver::CheckedFiles::check(&paths) {
                    Ok(batch) => batch,
                    Err(failure) => return report_batch_failure(failure, json_output),
                };
                if let Some(exit_code) = report_warnings(
                    batch.sources(),
                    batch.warnings(),
                    json_output,
                    deny_warnings,
                ) {
                    return exit_code;
                }
                batch.test_properties()
            }
            SpTargetGroup::Standalone(paths) => {
                let path = &paths[0];
                let source = match read_source_message(path) {
                    Ok(s) => s,
                    Err(message) => return fail_message(&message, json_output),
                };

                let checked = match sporec_driver::CheckedSource::check(path, &source) {
                    Ok(checked) => checked,
                    Err(sporec_driver::SourceCheckFailure::Diagnostics {
                        source,
                        diagnostics,
                    }) => {
                        return sporec_diagnostics::exit_with_diagnostics_error(
                            &source,
                            &diagnostics,
                            json_output,
                        );
                    }
                    Err(sporec_driver::SourceCheckFailure::Message(message)) => {
                        return fail_message(&message, json_output);
                    }
                };
                if let Some(exit_code) = report_warnings(
                    std::slice::from_ref(&checked.source),
                    &checked.warnings,
                    json_output,
                    deny_warnings,
                ) {
                    return exit_code;
                }
                checked.test_properties()
            }
        };

        match property_results {
            Ok(results) => summary.record(&results, verbose, json_output),
            Err(message) => return fail_message(&message, json_output),
        }
    }

    summary.finish(json_output)
}
