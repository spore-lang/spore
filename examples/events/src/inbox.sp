import messages;

fn on_message(text: Str) ~> Unit {
    messages.send(text)
}
