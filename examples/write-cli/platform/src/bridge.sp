type Exports {
    pub field run: () ~> Int;
}

fn connect(app: () ~> Int) -> Exports {
    Exports { run: app }
}
