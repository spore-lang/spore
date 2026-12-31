## Mycelium: Spore-written repository development tool.

import mycelium;
import skills;
import text;

type Command {
    cases {
        Help;
        CheckSkills { pub field opts: skills.Options; }
        BadUsage { pub field message: Str; }
    }
}

fn parse_check_skills_args(args: List[Str], metadata_only: Bool, spore_bin: Str) -> Command {
    match args {
        List.Empty {} => Command.CheckSkills {
            opts: skills.Options { metadata_only: metadata_only, spore_bin: spore_bin },
        },
        List.Item { value: let flag, rest: let rest } =>
            if flag == "--metadata-only" {
                parse_check_skills_args(rest, true, spore_bin)
            } else if flag == "--spore-bin" {
                match rest {
                    List.Item { value: let bin_path, rest: let tail } =>
                        parse_check_skills_args(tail, metadata_only, bin_path),
                    List.Empty {} => Command.BadUsage { message: "--spore-bin requires a path" },
                }
            } else if text.either(flag == "-h", flag == "--help") {
                Command.Help {}
            } else {
                match text.strip_prefix(flag, "--spore-bin=") {
                    Option.Some { value: let bin_path } =>
                        parse_check_skills_args(rest, metadata_only, bin_path),
                    Option.None {} => Command.BadUsage {
                        message: text.cat2("unknown option for check-skills: ", flag),
                    },
                }
            },
    }
}

fn parse_cli(args: List[Str]) -> Command {
    match args {
        List.Empty {} => Command.Help {},
        List.Item { value: let cmd, rest: let rest } =>
            if text.either(cmd == "-h", cmd == "--help") {
                Command.Help {}
            } else if cmd == "check-skills" {
                parse_check_skills_args(rest, false, "")
            } else {
                Command.BadUsage { message: text.cat2("unknown subcommand: ", cmd) }
            },
    }
}

fn usage_text() -> Str {
    """
    mycelium - Spore repository maintenance tool

    Usage:
      mycelium check-skills [--metadata-only] [--spore-bin PATH]
      mycelium --help
    """
}

fn main(args: List[Str]) ~> mycelium.Exit {
    match parse_cli(args) {
        Command.Help {} => {
            mycelium.println_out(usage_text());
            mycelium.Exit.Success {}
        },
        Command.CheckSkills { opts: let opts } => skills.run(opts),
        Command.BadUsage { message: let msg } => {
            mycelium.println_err(text.cat2("error: ", msg));
            mycelium.println_err(usage_text());
            mycelium.Exit.Usage {}
        },
    }
}

fn test_cli_parsing() -> Bool {
    let ok_full = match parse_cli(["check-skills"]) {
        Command.CheckSkills { opts: let opts } =>
            if text.not(opts.metadata_only), opts.spore_bin == "" { true } else { false },
        _ => false,
    };
    let ok_flags = match parse_cli(["check-skills", "--metadata-only", "--spore-bin=/tmp/spore"]) {
        Command.CheckSkills { opts: let opts } =>
            if opts.metadata_only, opts.spore_bin == "/tmp/spore" { true } else { false },
        _ => false,
    };
    let ok_bad = match parse_cli(["check-skills", "--unknown"]) {
        Command.BadUsage { ... } => true,
        _ => false,
    };
    if ok_full, ok_flags, ok_bad { true } else { false }
}
