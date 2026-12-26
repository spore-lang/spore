import queue;
import task;

pub open static App = Str ~> Unit;

fn Reply(text: Str) -> Type { Unit }

# One post per invocation. The host's receive event acknowledges that post.
# Keep the executor's ticket locally even when the message text repeats.
pub fn send(text: Str) ~> Unit {
    let pending = Ref.new[task.Poll[Str, Reply]](task.Poll[Str, Reply].Pending {});
    let submit = (t: task.Ticket[Str, Reply]) => {
        Ref.set(pending, task.Poll[Str, Reply].Ready {
            completed: task.Completed[Str, Reply] { ticket: t, reply: () },
        });
        queue.post(t.request)
    };
    let driver = task.Driver[Str, Reply] {
        submit: submit,
        submit_cleanup: submit,
        poll: () => task.Poll[Str, Reply].Pending {},
        wait_any: () => { queue.receive(); Ref.get(pending) },
        cancel: t => task.CancelOutcome[Str, Reply, t.request].AlreadyCompleted { reply: () },
    };
    task.run(driver, task.Task.request[Str, Reply](text))
}
