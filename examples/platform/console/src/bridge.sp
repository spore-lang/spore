import cli;
import native;

type Exports {
    pub field run: () ~> Int;
}

fn start(app: cli.App) ~> Int {
    match app(native.argv()) {
        cli.Exit.Success {} => 0,
        cli.Exit.Failure {} => 1,
        cli.Exit.Usage {} => 2,
    }
}

fn connect(app: cli.App) -> Exports {
    Exports { run: () => start(app) }
}
