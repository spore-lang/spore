import task;

fn Reply(code: Int) -> Type { Int }
fn issue(code: Int) -> task.Task[Int, Reply, Int] {
    task.Task.request[Int, Reply](code)
}

# This example runs one bracket at a time. The driver keeps a single
# outstanding ticket. A concurrent driver would need a collection.
fn sequential(log: Ref[Int]) ~> task.Driver[Int, Reply] {
    let pending = Ref.new(0);
    let send = (code: Int) => {
        Ref.set(pending, code);
        Ref.set(log, Ref.get(log) * 10 + code);
        task.Ticket[Int, Reply] { request: code, id: code }
    };
    task.Driver[Int, Reply] {
        submit: send,
        submit_cleanup: send,
        poll: () => task.Poll[Int, Reply].Pending {},
        wait_any: () => {
            let n = Ref.get(pending);
            task.Completed[Int, Reply] {
                ticket: task.Ticket[Int, Reply] { request: n, id: n },
                reply: n,
            }
        },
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
