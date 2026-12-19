import messages;

type Exports {
    pub field send: Str ~> Unit;
}

fn connect(app: messages.App) -> Exports {
    Exports { send: app }
}
