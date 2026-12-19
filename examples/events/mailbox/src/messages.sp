import queue;
import task;

pub static App = Str ~> Unit;

fn Reply(text: Str) -> Type { Unit }

fn ticket(text: Str) -> task.Ticket[Str, Reply] {
    task.Ticket[Str, Reply] { id: 0, request: text }
}

# A single posted message per invocation. Posting commits the message.
# The event loop later acknowledges it by resuming queue.receive().
fn submit(text: Str) ~> task.Ticket[Str, Reply] {
    queue.post(text);
    ticket(text)
}

pub fn send(text: Str) ~> Unit {
    let driver = task.Driver[Str, Reply] {
        submit: submit,
        submit_cleanup: submit,
        poll: () => task.Poll[Str, Reply].Pending {},
        wait_any: () => {
            let event = queue.receive();
            task.Completed[Str, Reply] { ticket: ticket(event), reply: () }
        },
        cancel: t => task.CancelOutcome[Str, Reply, t.request].AlreadyCompleted { reply: () },
    };
    task.run(driver, task.Task.request[Str, Reply](text))
}
