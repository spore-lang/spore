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
    CheckFill {
        file: String,
        hole: String,
        expr: String,
        apply: bool,
    },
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
    Tool {
        fetch: bool,
        permissions: Permissions,
        target: String,
        args: Vec<OsString>,
    },
    Fetch {
        file: String,
        locked: bool,
    },
    Update {
        file: String,
        dry_run: bool,
        json: bool,
    },
    Why {
        package: String,
        file: String,
        json: bool,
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

pub(crate) fn parse() -> Cmd {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    // bpaf normally accepts options anywhere. End option parsing at the tool
    // name so that even a permission flag in the application's argv is data.
    if args.first().is_some_and(|s| s == "x") {
        let mut i = 1;
        while let Some(arg) = args.get(i) {
            if arg == "--" {
                break;
            }
            if !arg.as_encoded_bytes().starts_with(b"-") {
                if args.get(i + 1).is_some_and(|s| s != "--") {
                    args.insert(i + 1, "--".into());
                }
                break;
            }
            i += if arg == "--allow-argv-exec" { 2 } else { 1 };
        }
    }
    build_parser()
        .run_inner(Args::from(args.as_slice()).set_name("spore"))
        .unwrap_or_else(|err| {
            err.print_message(100);
            std::process::exit(err.exit_code())
        })
}

fn build_parser() -> OptionParser<Cmd> {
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
        .short('c')
    };

    let input = || {
        positional::<String>("PATH")
            .non_strict()
            .help("Spore source file, project directory or spore.toml (default: current project)")
            .fallback(".".to_owned())
    };
    let check_fill_cmd = {
        let file = input();
        let hole = long("hole")
            .help("Hole id from check --json")
            .argument("ID");
        let expr = long("expr")
            .help("One replacement expression")
            .argument("EXPR");
        let apply = long("apply")
            .help("Authorize this exact expression once, after a fresh snapshot check")
            .switch();
        construct!(Cmd::CheckFill {
            hole,
            expr,
            file,
            apply
        })
        .to_options()
        .descr("Verify one hole replacement and print the JSON edit (read-only unless --apply)")
        .command("check-fill")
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
        let dry_run = long("dry-run")
            .help("Preview version changes without downloading sources or writing the project")
            .switch();
        let json = long("json")
            .help("Print the preview as JSON (requires --dry-run)")
            .switch();
        construct!(Cmd::Update {
            dry_run,
            json,
            file
        })
        .to_options()
        .descr("Resolve registry versions again and write spore.lock")
        .command("update")
    };
    let why_cmd = {
        let json = json_flag();
        let package = positional::<String>("NAME");
        let file = input();
        construct!(Cmd::Why {
            json,
            package,
            file
        })
        .to_options()
        .descr("Show which dependencies require a package, offline")
        .command("why")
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
            .short('t')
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
        .short('b')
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
        .short('r')
    };
    let tool_cmd = {
        let fetch = long("fetch")
            .help("Consult the registry, restore pinned sources and run the selected tool")
            .switch();
        let permissions = permissions();
        let target = positional::<String>("TARGET")
            .non_strict()
            .help("./project, file.sp, NAME, NAME@X.Y.Z or NAME@latest");
        let args = positional::<OsString>("ARG").strict().many();
        construct!(Cmd::Tool { fetch, permissions, target, args })
            .to_options()
            .descr("Run a local path or prepared registry tool (sporex, spx)")
            .usage("Usage: spore x [OPTIONS] TARGET [--] [ARG]...")
            .footer("Options go before TARGET. Later flags go to the application.\n  spx ./my-app --help\n  spx --fetch semver compare 1.0.0 2.0.0\n  spx semver validate 1.0.0")
            .fallback_to_usage()
            .version(VERSION)
            .command("x")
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

    let format_cmd = {
        let check = long("check")
            .help("Check if files are formatted without modifying them")
            .switch();
        let diff = long("diff").help("Show formatting diff").switch();
        let files = positional::<String>("PATH")
            .help("Spore .sp file(s) or directories")
            .many();
        construct!(Cmd::Format { check, diff, files })
            .to_options()
            .descr("Format Spore source files (fmt)")
            .command("format")
            .long("fmt")
    };

    let doc_cmd = doc::parser().map(Cmd::Doc);
    let cache_cmd = sporec_driver::cli::cache_command().map(Cmd::Cache);
    let projects = construct!([
        new_cmd,
        check_cmd,
        check_fill_cmd,
        test_cmd,
        run_cmd,
        build_cmd,
        format_cmd,
        watch_cmd,
        doc_cmd
    ])
    .group_help("Develop");
    let packages = construct!([fetch_cmd, add_cmd, why_cmd, update_cmd]).group_help("Dependencies");
    let tools = construct!([tool_cmd, cache_cmd]).group_help("Tools");
    construct!([projects, packages, tools])
    .to_options()
    .descr("Spore · projects, packages and native builds (spore or sp)")
    .footer("Start a Unix project:\n  sp new hello && cd hello && sp fetch --locked && sp run\n  Compiler: sporec --help (spc)    Tool runner: spore x --help (spx)")
    .fallback_to_usage()
    .version(VERSION)
}
