import cli;
import precedence;

fn report(text: Str, status: cli.Exit) ~> cli.Exit {
    match cli.print(text) {
        cli.WriteResult.Written {} => status,
        cli.WriteResult.Failed { ... } => cli.Exit.Failure {},
    }
}

fn test_metadata_does_not_change_precedence() -> Bool {
    match (precedence.parse("1.0.0-rc.1+001"), precedence.parse("1.0.0-rc.1+other")) {
        (precedence.Parsed.Valid { version: let x }, precedence.Parsed.Valid { version: let y }) => precedence.compare(x, y) == 0,
        _ => false,
    }
}

fn usage() ~> cli.Exit {
    report("usage: semver validate VERSION | compare LEFT RIGHT\n", cli.Exit.Usage {})
}

fn main(args: List[Str]) ~> cli.Exit {
    match args {
        List[Str].Item { rest: List[Str].Item { value: let op, rest: List[Str].Item { value: let a, rest: let tail } }, ... } => {
            match tail {
                List[Str].Empty {} => if op == "validate" {
                    match precedence.parse(a) {
                        precedence.Parsed.Valid { ... } => report("valid\n", cli.Exit.Success {}),
                        _ => report("invalid\n", cli.Exit.Failure {}),
                    }
                } else { usage() },
                List[Str].Item { value: let b, rest: List[Str].Empty {} } => if op == "compare" {
                    match (precedence.parse(a), precedence.parse(b)) {
                        (precedence.Parsed.Valid { version: let x }, precedence.Parsed.Valid { version: let y }) => {
                            let order = precedence.compare(x, y);
                            report(if order < 0 { "less\n" } else if order > 0 { "greater\n" } else { "equal\n" }, cli.Exit.Success {})
                        },
                        _ => report("invalid\n", cli.Exit.Failure {}),
                    }
                } else { usage() },
                _ => usage(),
            }
        },
        _ => usage(),
    }
}
