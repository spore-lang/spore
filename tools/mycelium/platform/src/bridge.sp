import mycelium;
import native;

type Exports {
    pub field run: () ~> Int;
}

fn start(app: mycelium.App) ~> Int {
    match app(native.argv()) {
        mycelium.Exit.Success {} => 0,
        mycelium.Exit.Failure {} => 1,
        mycelium.Exit.Usage {} => 2,
    }
}

fn connect(app: mycelium.App) -> Exports {
    Exports { run: () => start(app) }
}
