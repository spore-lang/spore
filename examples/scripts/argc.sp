#!/usr/bin/env -S spore run --script
# /// script
# requires-spore = ">=0.0.1-alpha.1"
# platform = "basic-cli"
#
# [dependencies]
# basic-cli = "=0.0.1-alpha.2"
# ///

import cli;

fn count(argv: List[Str]) -> Int {
    match argv {
        List[Str].Empty {} => 0,
        List[Str].Item { rest: let args, ... } => List.length[Str](args),
    }
}

fn test_arguments() -> Bool { count(["argc.sp", "--help", "", "--"]) == 3 }

fn main(argv: List[Str]) ~> cli.Exit {
    match cli.number(false, count(argv)) {
        Bool.True {} when (cli.WriteResult.Written {} = cli.print("\n")) => cli.Exit.Success {},
        _ => cli.Exit.Failure {},
    }
}
