//! `sporec` — Spore compiler CLI.

#[cfg(feature = "native")]
mod build;

use bpaf::*;
use sporec_driver::cli;
use std::process::ExitCode;

#[derive(Debug, Clone)]
enum Cmd {
    #[cfg(feature = "native")]
    Cache { remove: bool },
    #[cfg(feature = "native")]
    Link {
        host: std::path::PathBuf,
        policy: Option<String>,
        output: std::path::PathBuf,
    },
    #[cfg(feature = "native")]
    Build {
        file: String,
        output: std::path::PathBuf,
        object: bool,
        managed: bool,
        runtime: Option<std::path::PathBuf>,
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
            .help("Compile managed values and closures with rustc")
            .switch();
        let runtime = long("runtime")
            .argument::<std::path::PathBuf>("DIR")
            .help("Trusted directory containing libspore_rt.rlib and deps/")
            .optional();
        let host = long("host")
            .argument::<std::path::PathBuf>("RLIB")
            .help("Trusted basic-cli provider library");
        let policy = long("policy")
            .argument::<String>("JSON")
            .help("Invocation grants supplied by the builder, not the source graph")
            .optional();
        let link_cmd = construct!(Cmd::Link {
            host,
            policy,
            output()
        })
        .to_options()
        .descr("Compile the resolved basic-cli project supplied by spore on stdin")
        .command("link");
        let build_cmd = construct!(Cmd::Build {
            output(),
            object,
            managed,
            runtime,
            file
        })
        .to_options()
        .descr("Compile to host machine code (default: checked signed 64-bit scalars)")
        .command("build");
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
        let remove = construct!([stats, gc]);
        let cache_cmd = construct!(Cmd::Cache { remove })
            .to_options()
            .descr("Inspect the builder's SPORE_NATIVE_CACHE")
            .command("cache");
        construct!([commands, build_cmd, link_cmd, cache_cmd])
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
        Cmd::Link {
            host,
            policy,
            output,
        } => build::link(&host, policy.as_deref(), &output),
        #[cfg(feature = "native")]
        Cmd::Build {
            file,
            output,
            object,
            managed,
            runtime,
        } => build::build(&file, &output, object, managed, runtime.as_deref()),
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
