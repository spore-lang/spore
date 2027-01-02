## Mycelium: Spore-written repository development tool.

import cli;
import mycelium;
import release;
import result;
import skills;
import text;

type Command {
    cases {
        Help;
        CheckSkills { pub field opts: skills.Options; }
        CheckRelease { pub field opts: release.Options; }
        BadUsage { pub field message: Str; }
    }
}

fn finish_flags[A: Type](outcome: cli.ParseOutcome[A], on_ok: A -> Command) -> Command {
    match outcome {
        cli.ParseOutcome.Help {} => Command.Help {},
        cli.ParseOutcome.Err { message: let msg } => Command.BadUsage { message: msg },
        cli.ParseOutcome.Ok { value: let opts } => on_ok(opts),
    }
}

fn parse_cli(args: List[Str]) -> Command {
    match args {
        List.Empty {} => Command.Help {},
        List.Item { value: let cmd, rest: let rest } =>
            if text.either(cmd == "-h", cmd == "--help") {
                Command.Help {}
            } else if cmd == "check-skills" {
                finish_flags[skills.Options](
                    cli.parse_flags[skills.Options](
                        rest,
                        skills.Options { metadata_only: false, spore_bin: "" },
                        ["--spore-bin"],
                        (o, f) => if f == "--metadata-only" {
                            result.ok[skills.Options, Str](
                                skills.Options { metadata_only: true, spore_bin: o.spore_bin }
                            )
                        } else {
                            result.err[skills.Options, Str](
                                text.cat2("unknown option for check-skills: ", f)
                            )
                        },
                        (o, _, v) => result.ok[skills.Options, Str](
                            skills.Options { metadata_only: o.metadata_only, spore_bin: v }
                        )
                    ),
                    o => Command.CheckSkills { opts: o }
                )
            } else if cmd == "check-release" {
                finish_flags[release.Options](
                    cli.parse_flags[release.Options](
                        rest,
                        release.Options { dist_dir: "", expected_tag: "", expected_commit: "", expected_repo: "" },
                        ["--dist", "--tag", "--commit", "--repo"],
                        (_, f) => result.err[release.Options, Str](
                            text.cat2("unknown option for check-release: ", f)
                        ),
                        (o, k, v) => result.ok[release.Options, Str](
                            if k == "--dist" { release.Options { dist_dir: v, expected_tag: o.expected_tag, expected_commit: o.expected_commit, expected_repo: o.expected_repo } }
                            else if k == "--tag" { release.Options { dist_dir: o.dist_dir, expected_tag: v, expected_commit: o.expected_commit, expected_repo: o.expected_repo } }
                            else if k == "--commit" { release.Options { dist_dir: o.dist_dir, expected_tag: o.expected_tag, expected_commit: v, expected_repo: o.expected_repo } }
                            else { release.Options { dist_dir: o.dist_dir, expected_tag: o.expected_tag, expected_commit: o.expected_commit, expected_repo: v } }
                        )
                    ),
                    o =>
                        if o.dist_dir == "" { Command.BadUsage { message: "check-release requires --dist DIR" } }
                    else if o.expected_tag == "" { Command.BadUsage { message: "check-release requires --tag TAG" } }
                    else { Command.CheckRelease { opts: o } }
                )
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
      mycelium check-release --dist DIR --tag TAG [--commit SHA] [--repo OWNER/REPO]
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
        Command.CheckRelease { opts: let opts } => release.run(opts),
        Command.BadUsage { message: let msg } => {
            mycelium.println_err(text.cat2("error: ", msg));
            mycelium.println_err(usage_text());
            mycelium.Exit.Usage {}
        },
    }
}

fn test_cli_parsing() -> Bool {
    let ok_full = match parse_cli(["check-skills"]) {
        Command.CheckSkills { opts: let o } => text.both(text.not(o.metadata_only), o.spore_bin == ""),
        _ => false,
    };
    let ok_flags = match parse_cli(["check-skills", "--metadata-only", "--spore-bin=/tmp/spore"]) {
        Command.CheckSkills { opts: let o } => text.both(o.metadata_only, o.spore_bin == "/tmp/spore"),
        _ => false,
    };
    let ok_release = match parse_cli([
        "check-release",
        "--dist",
        "dist/release",
        "--tag=v1.2.3",
        "--commit",
        "abc",
        "--repo=spore-lang/spore",
    ]) {
        Command.CheckRelease { opts: let o } =>
            if o.dist_dir == "dist/release",
        o.expected_tag == "v1.2.3",
        o.expected_commit == "abc",
        o.expected_repo == "spore-lang/spore" {
            true
        } else {
            false
        },
        _ => false,
    };
    let is_bad = (xs: List[Str]) => match parse_cli(xs) {
        Command.BadUsage { ... } => true,
        _ => false,
    };
    if ok_full, ok_flags, ok_release, is_bad(["check-release", "--dist", "dist/release"]), is_bad(["check-skills", "--unknown"]) {
        true
    } else {
        false
    }
}
