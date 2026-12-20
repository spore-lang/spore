use bpaf::*;
use std::ffi::OsString;

use crate::exec::doc;
use crate::util::VERSION;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Permissions {
    pub read_argv: bool,
    pub terminal: bool,
    pub exec_argv: Option<(usize, String)>,
}

fn permissions() -> impl Parser<Permissions> {
    let read_argv = long("allow-argv-read")
        .help("Allow reading stdin and paths supplied as arguments")
        .switch();
    let terminal = long("allow-terminal")
        .help("Allow prompts on the controlling terminal")
        .switch();
    let exec_argv = long("allow-argv-exec").help("Allow each absolute command in argv once, after skipping N arguments and splitting on SEP")
        .argument::<String>("N,SEP").parse(|value| {
            let (n, sep) = value.split_once(',').filter(|(_, sep)| !sep.is_empty()).ok_or("expected N,SEP")?;
            Ok::<_, &str>((n.parse::<usize>().map_err(|_| "invalid skip count")?, sep.to_owned()))
        }).optional();
    construct!(Permissions {
        read_argv,
        terminal,
        exec_argv
    })
}

#[derive(Debug, Clone)]
pub(crate) enum Cmd {
    Doc(doc::Options),
    Cache(bool),
    Check {
        files: Vec<String>,
        verbose: bool,
        json: bool,
        deny_warnings: bool,
    },
    Run {
        file: String,
        json: bool,
        allow_file_read: bool,
        interpret: bool,
        permissions: Permissions,
        args: Vec<OsString>,
    },
    Fetch {
        file: String,
        locked: bool,
    },
    Update {
        file: String,
    },
    Add {
        package: String,
        file: String,
    },
    Test {
        file: String,
    },
    Build {
        file: String,
        output: Option<std::path::PathBuf>,
        permissions: Permissions,
    },
    New {
        name: String,
    },
    Watch {
        files: Vec<String>,
        json: bool,
        deny_warnings: bool,
    },
    Format {
        check: bool,
        diff: bool,
        files: Vec<String>,
    },
}

fn json_flag() -> impl Parser<bool> {
    long("json")
        .help("Emit machine-readable JSON output")
        .switch()
}

fn deny_warnings_flag() -> impl Parser<bool> {
    long("deny-warnings")
        .help("Treat compiler warnings as errors")
        .switch()
}

pub(crate) fn build_parser() -> OptionParser<Cmd> {
    let check_cmd = {
        let verbose = short('v')
            .long("verbose")
            .help("Print checked signatures")
            .switch();
        let json = json_flag();
        let deny_warnings = deny_warnings_flag();
        let files = positional::<String>("PATH")
            .help("Spore .sp file(s), directories, or spore.toml (defaults to current directory)")
            .many();
        construct!(Cmd::Check {
            verbose,
            json,
            deny_warnings,
            files,
        })
        .to_options()
        .descr("Parse and type-check Spore source files or a platform project")
        .command("check")
    };

    let input = || {
        positional::<String>("PATH")
            .non_strict()
            .help("Spore source file, project directory or spore.toml (default: current project)")
            .fallback(".".to_owned())
    };
    let fetch_cmd = {
        let file = input();
        let locked = long("locked")
            .help("Require an existing registry lock")
            .switch();
        construct!(Cmd::Fetch { locked, file })
            .to_options()
            .descr("Fetch pinned sources, resolving registry dependencies on first use")
            .command("fetch")
    };
    let update_cmd = {
        let file = input();
        construct!(Cmd::Update { file })
            .to_options()
            .descr("Resolve registry versions again and write spore.lock")
            .command("update")
    };
    let add_cmd = {
        let package = positional::<String>("NAME[@REQUIREMENT]");
        let file = input();
        construct!(Cmd::Add { package, file })
            .to_options()
            .descr("Add a registry dependency to spore.toml and lock its sources")
            .command("add")
    };
    let test_cmd = {
        let file = input();
        construct!(Cmd::Test { file })
            .to_options()
            .descr("Run pure test_ functions in a project or file")
            .command("test")
    };
    let build_cmd = {
        let file = input();
        let output = short('o')
            .long("output")
            .help("Executable path (default: target/<name>)")
            .argument("FILE")
            .optional();
        let permissions = permissions();
        construct!(Cmd::Build {
            permissions,
            output,
            file
        })
        .to_options()
        .descr("Compile a script or project to a standalone native executable")
        .command("build")
    };
    let run_cmd = {
        let json = json_flag();
        let interpret = long("interpret")
            .help("Use the reference interpreter instead of native compilation")
            .switch();
        let allow_file_read = long("allow-file-read")
            .help("Allow read-only Unix directory access via os.FileRead")
            .switch();
        let file = input();
        let permissions = permissions();
        let args = positional::<OsString>("ARG")
            .help("Arguments forwarded to a platform project after `--`")
            .strict()
            .many();
        construct!(Cmd::Run {
            json,
            allow_file_read,
            interpret,
            permissions,
            file,
            args,
        })
        .to_options()
        .descr("Compile and run a Spore source file or platform project")
        .command("run")
    };

    let new_cmd = {
        let name = positional::<String>("NAME").help("Project directory name");
        construct!(Cmd::New { name })
            .to_options()
            .descr("Create a new Spore project scaffold")
            .command("new")
    };

    let watch_cmd = {
        let json = json_flag();
        let deny_warnings = deny_warnings_flag();
        let files = positional::<String>("PATH")
            .help("Spore .sp file(s) or directories to watch (defaults to current directory)")
            .many();
        construct!(Cmd::Watch {
            json,
            deny_warnings,
            files,
        })
        .to_options()
        .descr("Watch Spore files and re-check on changes")
        .command("watch")
    };

    let format_inner = || {
        let check = long("check")
            .help("Check if files are formatted without modifying them")
            .switch();
        let diff = long("diff").help("Show formatting diff").switch();
        let files = positional::<String>("PATH")
            .help("Spore .sp file(s) or directories")
            .many();
        construct!(Cmd::Format { check, diff, files }).to_options()
    };
    let format_cmd = format_inner()
        .descr("Format Spore source files")
        .command("format");
    let fmt_cmd = format_inner()
        .descr("Format Spore source files (alias for format)")
        .command("fmt");

    let doc_cmd = doc::parser().map(Cmd::Doc);
    let cache_cmd = sporec_driver::cli::cache_command().map(Cmd::Cache);
    construct!([
        check_cmd, run_cmd, test_cmd, build_cmd, cache_cmd, fetch_cmd, add_cmd, update_cmd,
        doc_cmd, new_cmd, watch_cmd, format_cmd, fmt_cmd
    ])
    .to_options()
    .descr("Spore language CLI")
    .version(VERSION)
}
