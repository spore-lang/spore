import task;

# Sequential demonstration only. Requests and replies are numbers so we can
# see which values survive cleanup, without performing any file operations.
fn Reply(q: Int) -> Type { Int }
fn issue(n: Int) -> task.Task[Int, Reply, Int] {
    task.Task.request[Int, Reply](n)
}
static Ticket = task.Ticket[Int, Reply];
static Event = task.Poll[Int, Reply];
fn completed(t: Ticket, answer: Int) -> Event {
    task.Poll[Int, Reply].Ready {
        completed: task.Completed[Int, Reply] { ticket: t, reply: answer },
    }
}
fn serial(answer: (Ticket, Event) ~> Event) ~> task.Driver[Int, Reply] {
    let pending = Ref.new[Event](task.Poll[Int, Reply].Pending {});
    let send = (t: Ticket) => Ref.set(pending, answer(t, Ref.get(pending)));
    task.Driver[Int, Reply] {
        submit: send,
        submit_cleanup: send,
        poll: () => task.Poll[Int, Reply].Pending {},
        wait_any: () => Ref.get(pending),
        cancel: t => task.CancelOutcome[Int, Reply, t.request].Cancelled {},
    }
}

# D1. Replaying a consumed ticket is a driver fault. Attaching bad data
# to the current ticket remains a breach of the host's content contract.
fn two_reads(replay: Bool, second: Int) ~> (: Int, : Int) {
    let driver = serial((t, previous) => match previous {
        task.Poll[Int, Reply].Pending {} => completed(t, 10),
        task.Poll[Int, Reply].Ready { ... } => if replay { previous } else { completed(t, second) },
    });
    task.run(driver, task {
        let a = await issue(1);
        let b = await issue(1);
        (a, b)
    })
}
fn fresh() ~> (: Int, : Int) { two_reads(false, 20) }
fn replayed() ~> (: Int, : Int) { two_reads(true, 20) }
fn bad_data() ~> (: Int, : Int) { two_reads(false, 10) }

# D3. Each digit is a completed operation. 1 opens, 2 reads and 5 closes.
# Observe the result only after task.run has returned to the caller.
fn recording(log: Ref[Int]) ~> task.Driver[Int, Reply] {
    serial((t, _) => {
        let n = t.request;
        Ref.set(log, Ref.get(log) * 10 + n);
        completed(t, n)
    })
}
fn observe[A: Type](work: task.Task[Int, Reply, A], expose: A -> Int) ~> (: Int, : Int) {
    let log = Ref.new(0);
    let result = task.run(recording(log), work);
    (Ref.get(log), expose(result))
}
fn scoped[A: Type](use: Int -> task.Task[Int, Reply, A]) -> task.Task[Int, Reply, A] {
    task.Task.with_resource[Int, Reply, A](
        1, use, h => task.Cleanup.request[Int, Reply](h + 4)
    )
}
fn content() ~> (: Int, : Int) {
    observe[Int](scoped[Int](h => issue(h + 1)), n => n)
}
fn handle() ~> (: Int, : Int) {
    observe[Int](scoped[Int](h => task.Task.done[Int, Reply, Int](h)), n => n)
}
fn captured() ~> (: Int, : Int) {
    let work = scoped[() -> Int](h => task.Task.done[Int, Reply, () -> Int](() => h));
    observe[() -> Int](work, f => f())
}

# D4. Execute both requests, or store an unexecuted task as data.
fn now() ~> (: Int, : Int) {
    observe[Int](task { let n = await issue(1); await issue(n + 1) }, n => n)
}
fn later() -> task.Task[Int, Reply, task.Task[Int, Reply, Int]] {
    task { issue(2) }
}
fn deferred() ~> (: Int, : Int) {
    let log = Ref.new(0);
    let driver = recording(log);
    let work = task.run(driver, later());
    let before = Ref.get(log);
    let result = task.run(driver, work);
    (before, result)
}

fn main() ~> (: (: Int, : Int), : (: Int, : Int), : (: Int, : Int),
               : (: Int, : Int), : (: Int, : Int), : (: Int, : Int), : (: Int, : Int)) {
    (fresh(), bad_data(), content(), handle(), captured(), now(), deferred())
}
