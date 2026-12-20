//! `sporec` — Spore compiler CLI.

#[cfg(feature = "native")]
use sporec_driver::build;

use bpaf::*;
use sporec_driver::cli;
use std::process::ExitCode;

#[derive(Debug, Clone)]
enum Cmd {
    #[cfg(feature = "native")]
    Cache { remove: bool },
    #[cfg(feature = "native")]
    Build {
        file: String,
        output: std::path::PathBuf,
        object: bool,
        managed: bool,
    },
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

    let commands = construct!([check_cmd, run_cmd]);
    #[cfg(feature = "native")]
    let commands = {
        let file = positional::<String>("FILE").help("Spore entry source file");
        let output = || {
            short('o')
                .long("output")
                .argument::<std::path::PathBuf>("PATH")
                .help("Write to a new file (never overwrite)")
        };
        let object = long("object")
            .help("Emit a relocatable object instead of linking an executable")
            .switch();
        let managed = long("managed")
            .help("Use the same arbitrary-precision native backend as spore build")
            .switch();
        let build_cmd = construct!(Cmd::Build {
            output(),
            object,
            managed,
            file
        })
        .to_options()
        .descr("Compile to host machine code (default: checked signed 64-bit scalars)")
        .command("build");
        let cache_cmd = cli::cache_command().map(|remove| Cmd::Cache { remove });
        construct!([commands, build_cmd, cache_cmd])
    };
    commands
        .to_options()
        .descr("Spore compiler")
        .version(env!("CARGO_PKG_VERSION"))
}

fn main() -> ExitCode {
    match parser().run() {
        #[cfg(feature = "native")]
        Cmd::Cache { remove } => build::inspect_cache(remove),
        #[cfg(feature = "native")]
        Cmd::Build {
            file,
            output,
            object,
            managed,
        } => build::build(&file, &output, object, managed),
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
