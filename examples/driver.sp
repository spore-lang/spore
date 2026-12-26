import task;

pub open fn Reply(code: Int) -> Type { Int }
pub fn issue(code: Int) -> task.Task[Int, Reply, Int] {
    task.Task.request[Int, Reply](code)
}

# One outstanding request at a time. Keep the ticket issued by the executor.
pub fn sequential(log: Ref[Int]) ~> task.Driver[Int, Reply] {
    let pending = Ref.new[task.Poll[Int, Reply]](task.Poll[Int, Reply].Pending {});
    let send = (t: task.Ticket[Int, Reply]) => {
        Ref.set(log, Ref.get(log) * 10 + t.request);
        Ref.set(pending, task.Poll[Int, Reply].Ready {
            completed: task.Completed[Int, Reply] { ticket: t, reply: t.request },
        })
    };
    task.Driver[Int, Reply] {
        submit: send,
        submit_cleanup: send,
        poll: () => Ref.get(pending),
        wait_any: () => Ref.get(pending),
        cancel: t => task.CancelOutcome[Int, Reply, t.request].Cancelled {},
    }
}

fn program() -> task.Task[Int, Reply, Int] {
    let action = task.Task.with_resource[Int, Reply, Int](
        1,
        _ => task { if (0 = await issue(2), 3 = await issue(3)) { 0 } else { 4 } },
        _ => task.Cleanup.request[Int, Reply](5),
    );
    task {
        let n = await action;
        n + await issue(6)
    }
}

fn main() ~> (: Int, : Int) {
    let log = Ref.new(0);
    let n = task.run(sequential(log), program());
    (Ref.get(log), n)
}
