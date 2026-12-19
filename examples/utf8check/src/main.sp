import cli;
import decoder;
import file;

fn visit(path: Str) ~> cli.Exit {
    let input = file.open(path);
    let result = decoder.inspect(() => file.read(input));
    match file.close(input) {
        HandleResult.StaleHandle {} => cli.Exit.Usage {},
        HandleResult.Ok { ... } => match result {
            decoder.Result.Valid {} => cli.Exit.Success {},
            decoder.Result.ReadError {} => cli.Exit.Usage {},
            decoder.Result.Invalid { at: let at } => {
                if cli.error(path), cli.error(": invalid UTF-8 at byte "), cli.number(true, at), cli.error("\n") {
                    cli.Exit.Failure {}
                } else { cli.Exit.Usage {} }
            },
        },
    }
}

fn files(paths: List[Str], status: cli.Exit) ~> cli.Exit {
    match paths {
        List[Str].Empty {} => status,
        List[Str].Item { value: let path, rest: let tail } => match visit(path) {
            cli.Exit.Success {} => files(tail, status),
            cli.Exit.Failure {} => files(tail, cli.Exit.Failure {}),
            _ => cli.Exit.Usage {},
        },
    }
}

fn main(args: List[Str]) ~> cli.Exit {
    match args {
        List[Str].Empty {} => cli.Exit.Usage {},
        List[Str].Item { rest: let rest, ... } => {
            let paths = if List[Str].Item { value: let flag, rest: let tail } = rest, flag == "--" { tail } else { rest };
            match paths { List[Str].Empty {} => visit("-"), _ => files(paths, cli.Exit.Success {}) }
        },
    }
}
