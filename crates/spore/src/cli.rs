use bpaf::*;
use sporec_driver::platform::Resolution;
use std::ffi::OsString;

use crate::exec::doc;
use crate::util::VERSION;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Permissions {
    pub read_argv: bool,
    pub output_file: bool,
    pub terminal: bool,
    pub exec_argv: Option<(usize, String)>,
}

fn permissions() -> impl Parser<Permissions> {
    let read_argv = long("allow-argv-read")
        .help("Allow reading stdin and paths supplied as arguments")
        .switch();
    let output_file = long("allow-output-file")
        .help("Let a basic-cli caller prefix arguments with --output-file PATH -- to save stdout to a new file on success")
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
        output_file,
        terminal,
        exec_argv
    })
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RunOptions {
    pub script: bool,
    pub json: bool,
    pub allow_file_read: bool,
    pub interpret: bool,
    pub host: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone)]
pub(crate) enum Cmd {
    Doc(doc::Options),
    Cache(bool),
    Audit {
        file: String,
        host: Option<std::path::PathBuf>,
        json: bool,
    },
    CheckFill {
        script: bool,
        file: String,
        hole: String,
        expr: String,
        apply: bool,
    },
    Check {
        host: Option<std::path::PathBuf>,
        script: bool,
        files: Vec<String>,
        verbose: bool,
        json: bool,
        deny_warnings: bool,
    },
    Run {
        options: RunOptions,
        file: String,
        permissions: Permissions,
        args: Vec<OsString>,
    },
    Search {
        query: String,
        json: bool,
    },
    PackHost {
        dir: std::path::PathBuf,
        output: std::path::PathBuf,
    },
    InstallHost {
        source: String,
        sha256: String,
    },
    Install {
        host: Option<std::path::PathBuf>,
        target: String,
    },
    Uninstall {
        target: String,
    },
    Tool {
        host: Option<std::path::PathBuf>,
        fetch: bool,
        permissions: Permissions,
        target: String,
        args: Vec<OsString>,
    },
    Fetch {
        script: bool,
        file: String,
        locked: bool,
    },
    Resolve {
        script: bool,
        file: String,
        mode: Resolution,
        dry_run: bool,
        json: bool,
    },
    Why {
        script: bool,
        package: String,
        file: String,
        json: bool,
    },
    Add {
        package: String,
        file: String,
    },
    Remove {
        package: String,
        file: String,
    },
    Publish {
        mode: sporec_driver::platform::Publish,
        file: String,
        json: bool,
    },
    Test {
        script: bool,
        native: bool,
        file: String,
    },
    Build {
        host: Option<std::path::PathBuf>,
        script: bool,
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
    SelfCmd(SelfCmd),
}

#[derive(Debug, Clone)]
pub(crate) enum SelfCmd {
    Info {
        json: bool,
    },
    Update {
        version: Option<String>,
        check: bool,
        json: bool,
    },
    Uninstall {
        purge_cache: bool,
        json: bool,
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
    // End option parsing at the tool or script so its argv cannot grant permissions.
    let mut script = false;
    if let Some(command @ ("x" | "run" | "r")) = args.first().and_then(|s| s.to_str()) {
        let tool = command == "x";
        let mut i = 1;
        while let Some(arg) = args.get(i) {
            if arg == "--" {
                break;
            }
            if !arg.as_encoded_bytes().starts_with(b"-") {
                if args
                    .get(i + 1)
                    .is_some_and(|s| script || (tool && s != "--"))
                {
                    args.insert(i + 1, "--".into());
                }
                break;
            }
            script |= !tool && arg == "--script";
            i += if arg == "--allow-argv-exec" || arg == "--host" {
                2
            } else {
                1
            };
        }
    }
    let command = build_parser()
        .run_inner(Args::from(args.as_slice()).set_name("spore"))
        .unwrap_or_else(|err| {
            err.print_message(100);
            std::process::exit(err.exit_code())
        });
    if let Cmd::Run { options, .. } = &command
        && options.script
        && !script
    {
        eprintln!("error: --script must precede the script path");
        std::process::exit(1);
    }
    command
}

fn build_parser() -> OptionParser<Cmd> {
    let script = || {
        long("script")
            .help("Use a .sp file with optional inline script metadata")
            .switch()
    };
    let host = || {
        long("host")
            .help("Use a trusted Spore profile or installed sha256:DIGEST worker")
            .argument::<std::path::PathBuf>("PROFILE")
            .optional()
    };
    let check_cmd = {
        let script = script();
        let verbose = short('v')
            .long("verbose")
            .help("Print checked signatures")
            .switch();
        let json = json_flag();
        let deny_warnings = deny_warnings_flag();
        let files = positional::<String>("PATH")
            .help("Spore .sp file(s), directories, or spore.toml (defaults to current directory)")
            .many();
        let host = host();
        construct!(Cmd::Check {
            host,
            script,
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
    let audit_cmd = {
        let file = input();
        let host = host();
        let json = json_flag();
        construct!(Cmd::Audit { host, json, file })
            .to_options()
            .descr("List assumptions, external operations and their checked dependencies")
            .command("audit")
    };
    let check_fill_cmd = {
        let script = script();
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
            script,
            hole,
            expr,
            apply,
            file
        })
        .to_options()
        .descr("Verify one hole replacement and print the JSON edit (read-only unless --apply)")
        .command("check-fill")
    };
    let locked = || {
        long("locked").help("Require a matching lock for registry dependencies; never change it")
    };
    let fetch_cmd = {
        let script = script();
        let file = input();
        let locked = locked().switch();
        construct!(Cmd::Fetch {
            script,
            locked,
            file
        })
        .to_options()
        .descr("Fetch pinned sources, resolving registry dependencies on first use")
        .command("fetch")
    };
    let resolve = |mode: Box<dyn Parser<Resolution>>| {
        let script = script();
        let file = input();
        let dry_run = long("dry-run")
            .help("Preview lock changes without downloading sources or writing the project")
            .switch();
        let json = long("json")
            .help("Print the preview as JSON (requires --dry-run)")
            .switch();
        construct!(Cmd::Resolve {
            script,
            mode,
            dry_run,
            json,
            file
        })
        .to_options()
    };
    let sync_mode = locked().switch().map(|locked| Resolution::Sync { locked });
    let sync_cmd = resolve(sync_mode.boxed())
        .descr("Sync sources with the manifest, preferring locked versions")
        .command("sync");
    let update_cmd = resolve(pure(Resolution::Update).boxed())
        .descr("Resolve registry versions again and write the lock file")
        .command("update");
    let why_cmd = {
        let script = script();
        let json = json_flag();
        let package = positional::<String>("NAME");
        let file = input();
        construct!(Cmd::Why {
            script,
            json,
            package,
            file
        })
        .to_options()
        .descr("Show which dependencies require a package, offline")
        .command("why")
    };
    let project = || {
        positional::<String>("PATH")
            .help("Project directory or spore.toml (default: current directory)")
    };
    let add_cmd = {
        let package = positional::<String>("NAME[@REQUIREMENT]");
        let file = project().non_strict().fallback(".".to_owned());
        construct!(Cmd::Add { package, file })
            .to_options()
            .descr("Add a registry dependency to spore.toml and lock its sources")
            .command("add")
    };
    let remove_cmd = {
        let package = positional::<String>("NAME");
        let file = project().non_strict().fallback(".".to_owned());
        construct!(Cmd::Remove { package, file })
            .to_options()
            .descr("Remove a direct dependency from spore.toml and sync the lock file")
            .command("remove")
    };
    let publish_cmd = {
        use sporec_driver::platform::Publish;
        let preview = long("dry-run")
            .help("Inspect committed inputs without creating a tag or submitting")
            .req_flag(Publish::Preview);
        let status = long("status")
            .help("Check the index and submission status without submitting")
            .req_flag(Publish::Status);
        let mode = construct!([preview, status]).fallback(Publish::Submit);
        let json = json_flag();
        let file = project().fallback(".".to_owned());
        construct!(Cmd::Publish { mode, json, file })
            .to_options()
            .descr("Prepare or submit an OIDC trusted-publishing release at HEAD")
            .footer("Register the source repository and GitHub Actions workflow by registry PR first.\n  Exit 0: published or preview. Exit 3: not yet indexed. Exit 1: error or uncertain result.\n  After an interruption, run spore publish --status at the same commit before retrying.")
            .command("publish")
    };
    let test_cmd = {
        let script = script();
        let file = input();
        let native = long("native")
            .help("Compile the test functions into one host-native executable")
            .switch();
        construct!(Cmd::Test {
            script,
            native,
            file
        })
        .to_options()
        .descr("Run pure test_ functions in a project or file")
        .command("test")
        .short('t')
    };
    let build_cmd = {
        let script = script();
        let file = input();
        let output = short('o')
            .long("output")
            .help("Executable path (default: target/<name>)")
            .argument("FILE")
            .optional();
        let permissions = permissions();
        let host = host();
        construct!(Cmd::Build {
            host,
            script,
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
        let script = long("script")
            .help("Run a .sp script; all options after its path are script arguments")
            .switch();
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
            .help("Application arguments (after `--` for projects, after FILE for scripts)")
            .strict()
            .many();
        let host = host();
        let options = construct!(RunOptions {
            host,
            script,
            json,
            allow_file_read,
            interpret
        });
        construct!(Cmd::Run {
            options,
            permissions,
            file,
            args,
        })
        .to_options()
        .descr("Run a Spore source file or platform project")
        .usage("Usage: spore run [OPTIONS] [PATH] [-- ARG...]")
        .footer("Script: spore run [OPTIONS] --script FILE.sp [ARG]...")
        .command("run")
        .short('r')
    };
    let search_cmd = {
        let query = positional::<String>("QUERY")
            .help("Name substring (default: list all)")
            .fallback(String::new());
        let json = json_flag();
        construct!(Cmd::Search { json, query })
            .to_options()
            .descr("Find registry packages and tools without downloading their sources")
            .footer("Shows one active release per name and kind, preferring stable versions. Use --json for source pins and dependencies.")
            .command("search")
    };
    let tool_name = || positional::<String>("NAME[@VERSION]").help("Tool name or exact version");
    let host_cmd = {
        let dir = positional::<std::path::PathBuf>("DIR");
        let output = long("output")
            .short('o')
            .argument::<std::path::PathBuf>("FILE");
        let pack = construct!(Cmd::PackHost { output, dir })
            .to_options()
            .descr("Pack a dedicated text worker directory for this host")
            .command("pack");
        let source = positional::<String>("FILE_OR_HTTPS_URL");
        let sha256 = long("sha256").argument::<String>("DIGEST");
        let install = construct!(Cmd::InstallHost { sha256, source })
            .to_options()
            .descr("Verify and cache an explicitly trusted worker without executing it")
            .command("install");
        construct!([pack, install])
            .to_options()
            .descr("Package and verify text worker providers (Unix)")
            .command("host")
    };
    let install_cmd = {
        let host = host();
        let target = tool_name();
        construct!(Cmd::Install { host, target })
            .to_options()
            .descr("Prepare a registry tool for offline use with spx, without running it")
            .footer("Use spx NAME after installation. An exact version installs alongside the default; run it with spx NAME@VERSION.")
            .command("install")
    };
    let uninstall_cmd = {
        let target = tool_name();
        construct!(Cmd::Uninstall { target })
            .to_options()
            .descr("Remove all prepared versions of a tool or one exact version, offline")
            .footer(
                "Removing the default leaves no default. Shared source and build caches are kept.",
            )
            .command("uninstall")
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
        let host = host();
        construct!(Cmd::Tool { host, fetch, permissions, target, args })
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

    let self_cmd = {
        let info = {
            let json = json_flag();
            construct!(SelfCmd::Info { json })
                .to_options()
                .descr("Show installation source, paths and version details")
                .command("info")
        };
        let update = {
            let check = long("check")
                .help("Check for an update without modifying installed binaries")
                .switch();
            let json = json_flag();
            let version = positional::<String>("VERSION")
                .help("Target Spore release version (default: latest published)")
                .optional();
            construct!(SelfCmd::Update {
                check,
                json,
                version,
            })
            .to_options()
            .descr("Update a standalone Spore installation and verify its SHA-256")
            .footer(
                "Only standalone installations created by install.sh are replaced in place.\n  \
                 Package-manager installations (uv, pip, Homebrew, mise) report their own upgrade command.",
            )
            .command("update")
        };
        let uninstall = {
            let purge_cache = long("purge-cache")
                .help("Also remove local Spore check and native cache directories")
                .switch();
            let json = json_flag();
            construct!(SelfCmd::Uninstall { purge_cache, json })
                .to_options()
                .descr("Remove the binaries managed by a standalone Spore installation")
                .command("uninstall")
        };
        construct!([info, update, uninstall])
            .map(Cmd::SelfCmd)
            .to_options()
            .descr("Inspect, update or remove this Spore installation")
            .command("self")
    };

    let doc_cmd = doc::parser().map(Cmd::Doc);
    let cache_cmd = sporec_driver::cli::cache_command().map(Cmd::Cache);
    let projects = construct!([
        new_cmd,
        check_cmd,
        audit_cmd,
        check_fill_cmd,
        test_cmd,
        run_cmd,
        build_cmd,
        format_cmd,
        watch_cmd,
        doc_cmd
    ])
    .group_help("Develop");
    let packages = construct!([
        search_cmd,
        fetch_cmd,
        sync_cmd,
        add_cmd,
        remove_cmd,
        why_cmd,
        update_cmd,
        publish_cmd
    ])
    .group_help("Packages");
    let tools = construct!([
        install_cmd,
        uninstall_cmd,
        tool_cmd,
        host_cmd,
        cache_cmd,
        self_cmd
    ])
    .group_help("Tools");
    construct!([projects, packages, tools])
    .to_options()
    .descr("Spore · projects, packages and native builds (spore or sp)")
    .footer("Start a Unix project:\n  sp new hello && cd hello && sp fetch --locked && sp run\n  Compiler: sporec --help (spc)    Tool runner: spore x --help (spx)")
    .fallback_to_usage()
    .version(VERSION)
}
