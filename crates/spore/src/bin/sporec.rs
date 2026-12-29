//! `sporec` — Spore compiler CLI.

use bpaf::*;
use sporec_driver::{build, cli};
use std::process::ExitCode;

#[derive(Debug, Clone)]
enum Cmd {
    Cache {
        remove: bool,
    },
    Build {
        file: String,
        output: std::path::PathBuf,
        target: build::Target,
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

    let build_cmd = {
        let file = positional::<String>("FILE").help("Spore entry source file");
        let output = || {
            short('o')
                .long("output")
                .argument::<std::path::PathBuf>("PATH")
                .help("Write to a new file (never overwrite)")
        };
        let object = long("object")
            .help("Emit a relocatable object instead of linking an executable")
            .req_flag(build::Target::Object);
        let managed = long("managed")
            .help("Use the same arbitrary-precision native backend as spore build")
            .req_flag(build::Target::Managed);
        let wasm = long("wasm")
            .help("Emit a standalone WebAssembly module for checked signed 64-bit scalars")
            .req_flag(build::Target::Wasm(build::Wasm::Scalar));
        let batch = long("wasm-batch")
            .help("Also export linear memory and a checked batch entry with SIMD where supported")
            .req_flag(build::Target::Wasm(build::Wasm::Batch));
        let target = construct!([object, managed, wasm, batch]).fallback(build::Target::Executable);
        construct!(Cmd::Build {
            output(),
            target,
            file
        })
        .to_options()
        .descr("Compile a scalar or managed program (default: checked signed 64-bit executable)")
        .command("build")
    };
    let cache_cmd = cli::cache_command().map(|remove| Cmd::Cache { remove });
    construct!([check_cmd, run_cmd, build_cmd, cache_cmd])
        .to_options()
        .descr("Spore compiler (sporec or spc) · use spore for projects and tools")
        .fallback_to_usage()
        .version(env!("CARGO_PKG_VERSION"))
}

fn main() -> ExitCode {
    match parser().run() {
        Cmd::Cache { remove } => build::inspect_cache(remove),
        Cmd::Build {
            file,
            output,
            target,
        } => build::build(&file, &output, target),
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
