import task;

fn reply(q: Int) -> Type { Int }
fn ask(n: Int) -> task.Task[Int, reply, Int] {
    task.Task.request[Int, reply](n)
}
fn scoped(n: Int, use: task.Task[Int, reply, Int]) -> task.Task[Int, reply, Int] {
    task.Task.with_resource[Int, reply, Int](
        n, _ => use, resource => task.Cleanup.request[Int, reply](resource + 10)
    )
}
fn append(log: Ref[List[Int]], event: Int) ~> Unit {
    let previous = Ref.get(log);
    let more = List.inductor[Int](
        _ => List[Int], [event],
        (n, _, tail) => List[Int].Item { value: n, rest: tail },
        previous
    );
    Ref.set(log, more)
}
static Ticket = task.Ticket[Int, reply];
# The script assigns distinct numbers to operations. Only the original
# tickets can be returned, even if the same request is issued again.
fn find(ts: List[Ticket], n: Int) -> task.Poll[Int, reply] {
    List.inductor[Ticket](_ => task.Poll[Int, reply], task.Poll[Int, reply].Pending {},
        (t, _, rest) => if t.request == n {
            task.Poll[Int, reply].Ready {
                completed: task.Completed[Int, reply] { ticket: t, reply: n },
            }
        } else { rest }, ts)
}
fn take(queue: Ref[List[Int]]) ~> Int {
    match Ref.get(queue) {
        List[Int].Empty {} => -1,
        List[Int].Item { value: let n, rest: let xs } => { Ref.set(queue, xs); n },
    }
}

# The queue controls which operation completes next. The journal observes
# actual submissions and answers, independently of the chosen schedule.
fn execute(job: task.Task[Int, reply, Int], order: List[Int],
           tuples: Bool, committed: Bool) ~> List[Int] {
    let log = Ref.new[List[Int]]([]);
    let queue = Ref.new(order);
    let issued = Ref.new[List[Ticket]]([]);
    let save = (t: Ticket) => Ref.set(issued, List[Ticket].Item { value: t, rest: Ref.get(issued) });
    let d = task.Driver[Int, reply] {
        submit: t => {
            let n = t.request;
            if tuples { append(log, n) } else {
                if 20 = n { append(log, 0) } else { () }
            };
            save(t)
        },
        submit_cleanup: t => {
            let n = t.request;
            append(log, 2 * (n - 10) + 2);
            save(t)
        },
        poll: () => task.Poll[Int, reply].Pending {},
        wait_any: () => {
            let n = take(queue);
            if (Bool.False {} = tuples, n > 0, n < 3) { append(log, 2 * n + 1) } else { () };
            find(Ref.get(issued), n)
        },
        cancel: t => if committed {
            append(log, 2 * t.request + 1);
            task.CancelOutcome[Int, reply, t.request].AlreadyCompleted { reply: t.request }
        } else {
            task.CancelOutcome[Int, reply, t.request].Cancelled {}
        },
    };
    let answer = task.run(d, job);
    if tuples { append(log, answer) } else { () };
    Ref.get(log)
}

fn short() ~> List[Int] {
    execute(task {
        match (await ask(1), await ask(2)) { (0, _) => 7, _ => 8 }
    }, [1, 2], true, false)
}
fn retry() ~> List[Int] {
    execute(task {
        match (await ask(1), await ask(2)) { (0, _) => 7, (1, let n) => n, _ => 8 }
    }, [1, 2], true, false)
}
fn strict() ~> List[Int] {
    execute(task {
        let pair = (await ask(1), await ask(2));
        match pair { (0, _) => 7, _ => 8 }
    }, [1, 2], true, false)
}
fn guard() ~> List[Int] {
    execute(task {
        if (0 = await ask(1), 2 = await ask(2)) { 7 } else { 8 }
    }, [1, 2], true, false)
}
fn normal() ~> List[Int] {
    execute(task {
        let n = await scoped(1, scoped(2, ask(3)));
        await ask(20)
    }, [1, 2, 3, 12, 11, 20], false, false)
}
fn cancelled() ~> List[Int] {
    execute(task {
        let winner = await task.Task.race[Int, reply, Int, Int](ask(9), scoped(1, scoped(2, ask(3))));
        0
    }, [1, 2, 9, 12, 11], false, false)
}
fn race(committed: Bool, order: List[Int]) ~> List[Int] {
    execute(task {
        let winner = await task.Task.race[Int, reply, Int, Int](ask(9), scoped(1, ask(3)));
        await ask(20)
    }, order, false, committed)
}
fn acquired() ~> List[Int] { race(true, [9, 11, 20]) }
fn uncommitted() ~> List[Int] { race(false, [9, 20]) }
