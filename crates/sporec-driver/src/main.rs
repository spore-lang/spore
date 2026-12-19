//! `sporec` — stateless Spore compiler CLI (`check` / `run`).

use bpaf::*;
use sporec_diagnostics::JsonReport;
use sporec_driver::{CheckFailure, CheckedFiles, Host};
use std::process::ExitCode;

#[derive(Debug, Clone)]
enum Cmd {
    Check {
        files: Vec<String>,
        verbose: bool,
        json: bool,
    },
    Run {
        file: String,
        allow_file_read: bool,
        json: bool,
    },
}

fn parser() -> OptionParser<Cmd> {
    let check_cmd = {
        let verbose = short('v')
            .long("verbose")
            .help("Print checked signatures")
            .switch();
        let json = long("json").help("Output JSON diagnostics").switch();
        let files = positional::<String>("FILE")
            .help("Spore source file(s) to check")
            .some("expected at least one source file");
        construct!(Cmd::Check {
            verbose,
            json,
            files,
        })
        .to_options()
        .descr("Parse and type-check Spore source file(s)")
        .command("check")
    };

    let run_cmd = {
        let allow_file_read = long("allow-file-read")
            .help("Allow read-only Unix directory access via os.FileRead")
            .switch();
        let json = long("json").help("Output JSON result").switch();
        let file = positional::<String>("FILE").help("Spore source file to execute");
        construct!(Cmd::Run {
            allow_file_read,
            json,
            file,
        })
        .to_options()
        .descr("Check and evaluate a Spore source file")
        .command("run")
    };

    construct!([check_cmd, run_cmd])
        .to_options()
        .descr("Spore compiler")
        .version(env!("CARGO_PKG_VERSION"))
}

fn fail(err: CheckFailure, json: bool) -> ExitCode {
    match err {
        CheckFailure::Diagnostics {
            sources,
            diagnostics,
        } => sporec_diagnostics::exit_with_diagnostics_error_with_sources(
            &sources,
            &diagnostics,
            json,
        ),
        CheckFailure::Message(message) => {
            sporec_diagnostics::exit_with_message_error(&message, json)
        }
    }
}

fn main() -> ExitCode {
    match parser().run() {
        Cmd::Check {
            files,
            verbose,
            json,
        } => {
            let refs: Vec<&str> = files.iter().map(String::as_str).collect();
            match CheckedFiles::check(&refs) {
                Ok(checked) => {
                    if json {
                        sporec_diagnostics::print_json(
                            &JsonReport::new()
                                .with_status(sporec_diagnostics::ReportStatus::Ok)
                                .with_errors(&[]),
                        );
                    } else {
                        sporec_diagnostics::render_diagnostics_human_with_sources(
                            &checked.sources,
                            &checked.warnings,
                        );
                        if verbose {
                            for (name, ty) in &checked.signatures {
                                println!("{name}: {ty}");
                            }
                        }
                        println!("no errors ({} files)", checked.sources.len());
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => fail(err, json),
            }
        }
        Cmd::Run {
            file,
            allow_file_read,
            json,
        } => match CheckedFiles::check(&[file.as_str()]) {
            Ok(checked) => {
                let host = if allow_file_read {
                    Host::FileRead
                } else {
                    Host::Pure
                };
                match checked.run_with(host) {
                    Ok(value) => {
                        if json {
                            println!("{}", serde_json::json!({ "status": "ok", "value": value }));
                        } else {
                            println!("{value}");
                        }
                        ExitCode::SUCCESS
                    }
                    Err(message) => sporec_diagnostics::exit_with_message_error(&message, json),
                }
            }
            Err(err) => fail(err, json),
        },
    }
}
