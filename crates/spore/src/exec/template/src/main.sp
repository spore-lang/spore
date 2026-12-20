import cli;

fn greeting() -> Str { "Hello, Spore!\n" }

fn test_greeting() -> Bool { greeting() != "" }

fn main(args: List[Str]) ~> cli.Exit {
    match cli.print(greeting()) {
        cli.WriteResult.Written {} => cli.Exit.Success {},
        cli.WriteResult.Failed {} => cli.Exit.Failure {},
    }
}
