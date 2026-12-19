//! `sporec` — stateless Spore compiler CLI (`check` / `run`).

use bpaf::*;
use sporec_driver::cli;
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

fn main() -> ExitCode {
    match parser().run() {
        Cmd::Check {
            files,
            verbose,
            json,
        } => {
            let refs: Vec<&str> = files.iter().map(String::as_str).collect();
            cli::check(&refs, verbose, json, false)
        }
        Cmd::Run {
            file,
            allow_file_read,
            json,
        } => cli::run(&file, allow_file_read, json),
    }
}
