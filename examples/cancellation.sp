import driver;
import task;

static Reply = driver.Reply;

fn race(committed: Bool) ~> Int {
    let log = Ref.new(0);
    let cleanup = driver.sequential(log);
    # Leave acquisition pending until the immediate right branch wins.
    let host = task.Driver[Int, Reply] {
        submit: t => Ref.set(log, Ref.get(log) * 10 + t.request),
        submit_cleanup: cleanup.submit_cleanup,
        poll: cleanup.poll,
        wait_any: cleanup.wait_any,
        cancel: t => {
            Ref.set(log, Ref.get(log) * 10 + 9);
            if committed {
                task.CancelOutcome[Int, Reply, t.request].AlreadyCompleted { reply: 7 }
            } else {
                task.CancelOutcome[Int, Reply, t.request].Cancelled {}
            }
        },
    };
    let open = task.Task.with_resource[Int, Reply, Int](
        1,
        _ => driver.issue(2),
        handle => task.Cleanup.request[Int, Reply](handle),
    );
    let timeout = task.Task.done[Int, Reply, Int](0);
    task.run(host, task.Task.race[Int, Reply, Int, Int](open, timeout));
    Ref.get(log)
}

fn main() ~> (: Int, : Int) { (race(false), race(true)) }
