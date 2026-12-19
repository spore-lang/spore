import cli;

fn echo(text: Str) ~> cli.Exit {
    match cli.print(text) {
        cli.WriteResult.Written {} => cli.Exit.Success {},
        cli.WriteResult.Failed { ... } => cli.Exit.Failure {},
    }
}

# argv includes the program name. Print exactly one user argument.
fn main(args: List[Str]) ~> cli.Exit {
    match args {
        List.Item { rest: List.Item { value: let text, rest: List.Empty {} }, ... } => echo(text),
        _ => cli.Exit.Usage {},
    }
}
