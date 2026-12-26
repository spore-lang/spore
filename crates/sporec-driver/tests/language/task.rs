use super::*;

const DRIVER: &str = r#"
    import task;
    fn Reply(q: Int) -> Type { Int }
    static T = task.Ticket[Int,Reply];
    static Event = task.Poll[Int,Reply];
    fn mark(log:Ref[Int], id:Int) ~> Unit { Ref.set(log,Ref.get(log)*10+id) }
    fn answer(ready:Ref[List[Int]], issued:Ref[List[T]]) ~> Event {
        let id = match Ref.get(ready) {
            List[Int].Empty {} => 0,
            List[Int].Item {value:let n, rest:let tail} => { Ref.set(ready,tail); n },
        };
        # The script selects the newest matching submission, including for
        # negative tests that intentionally select an already consumed one.
        let ts = Ref.get(issued);
        List.induct[T](_ => Event, task.Poll[Int,Reply].Pending {},
            (t,_,other) => if t.request == id {
                task.Poll[Int,Reply].Ready { completed: task.Completed[Int,Reply] {ticket:t,reply:id} }
            } else {other}, ts)
    }
    fn driver(log:Ref[Int], ready:Ref[List[Int]]) ~> task.Driver[Int,Reply] {
        let issued = Ref.new[List[T]]([]);
        let send = (t:T) => {
            mark(log,t.request);
            Ref.set(issued,List[T].Item {value:t,rest:Ref.get(issued)})
        };
        task.Driver[Int,Reply] {
            submit: send,
            submit_cleanup: send,
            poll: () => task.Poll[Int,Reply].Pending {},
            wait_any: () => answer(ready,issued),
            cancel: t => {
                mark(log,9);
                task.CancelOutcome[Int,Reply,t.request].AlreadyCompleted {reply:t.request}
            },
        }
    }
    fn ask(n:Int) -> task.Task[Int,Reply,Int] {task.Task.request[Int,Reply](n)}
    fn release(n:Int) -> task.Cleanup[Int,Reply] {task.Cleanup.request[Int,Reply](n)}
    fn scoped(a:Int,t:task.Task[Int,Reply,Int],z:Int) -> task.Task[Int,Reply,Int] {
        task.Task.with_resource[Int,Reply,Int](a,_ => t,_ => release(z))
    }
"#;

fn scenario(source: &str, body: &str, replies: &str) -> String {
    check(&program(source, body, replies)).run().unwrap()
}

fn program(source: &str, body: &str, replies: &str) -> String {
    format!(
        r#"
        {source}
        fn job() -> task.Task[Int,Reply,Int] {{ {body} }}
        fn main() ~> (:Int,:Int) {{
            let log = Ref.new(0);
            let ready = Ref.new[List[Int]]({replies});
            let result = task.run(driver(log,ready),job());
            (Ref.get(log),result)
        }}
    "#
    )
}

#[test]
fn machine_simulation_threads_events_left_to_right() {
    assert_eq!(
        run(r#"
            import task;
            static machine = task.Machine[Int, Int, Unit] {
                initial: 4, update: (s, x) => (10 * s + x, []),
            };
            static main = task.Machine.simulate[Int, Int, Unit](machine, [1, 2, 3]);
        "#),
        "4123"
    );
}

#[test]
fn sequence_submits_and_collects_tasks_in_input_order() {
    let body = r#"task {
        let xs = await task.Task.sequence[Int, Reply, Int]([ask(1), ask(2), ask(3)]);
        List.fold_left[Int, Int]((n, x) => 10 * n + x, 0, xs)
    }"#;
    assert_eq!(scenario(DRIVER, body, "[1,2,3]"), "(123, 123)");
}

#[test]
fn sequential_and_conditional_awaits_respect_the_selected_path() {
    for (body, replies, expected) in [
        (
            "task { match (await ask(1), await ask(2)) { (1,let n) when n > 2 => await ask(4), _ => await ask(3) } }",
            "[1,2,3]",
            "(123, 3)",
        ),
        (
            "task { match (await ask(1),await ask(2)) { (2,_) => 0, _ when true => await ask(3), _ => 4 } }",
            "[1,2,3]",
            "(123, 3)",
        ),
        (
            "task { match (await ask(1),await ask(2)) { _ when false => 0, (let a, let b) => a+b } }",
            "[1,2]",
            "(12, 3)",
        ),
        (
            "task { match (await ask(1),await ask(2)) { _ when true => await ask(3), _ => 4 } }",
            "[1,2,3]",
            "(123, 3)",
        ),
        (
            "task { await ask(1) * 10 + await ask(2) }",
            "[1,2]",
            "(12, 12)",
        ),
        (
            "task { if (0 = await ask(1), 2 = await ask(2)) {5} else {await ask(3)} }",
            "[1,2,3]",
            "(123, 3)",
        ),
        (
            "task { if h: 1 = await ask(1) { let proof = h; await ask(2) } else { await ask(3) } }",
            "[1,2]",
            "(12, 2)",
        ),
        (
            "task { match (await ask(1),await ask(2)) { (2,_) => 4, _ => await ask(3) } }",
            "[1,2,3]",
            "(123, 3)",
        ),
        (
            "task { match (await ask(1),await ask(2)) { (2,_) => 4, (1,let n) => n, _ => await ask(3) } }",
            "[1,2]",
            "(12, 2)",
        ),
        (
            "task { match ((await ask(1),await ask(2)),await ask(3)) { ((1,3),_) => 5, _ => 4 } }",
            "[1,2,3]",
            "(123, 4)",
        ),
        (
            "task { let x=8; if (let x = await ask(1),0 = await ask(2)) {x} else {x} }",
            "[1,2]",
            "(12, 8)",
        ),
        (
            "task { match await ask(1) { 1 => await ask(2), _ => await ask(3) } }",
            "[1,2]",
            "(12, 2)",
        ),
        (
            "task { let t = task { let x=await ask(1); x+2 }; await t + await ask(4) }",
            "[1,4]",
            "(14, 7)",
        ),
    ] {
        assert_eq!(scenario(DRIVER, body, replies), expected, "{body}");
    }
}

#[test]
fn runtime_brackets_clean_up_before_the_outer_continuation() {
    let body = "task { let x=await scoped(1,scoped(2,ask(3),7),8); x + await ask(4) }";
    assert_eq!(scenario(DRIVER, body, "[1,2,3,7,8,4]"), "(123784, 7)");
}

#[test]
fn all_overlaps_submissions_and_collects_values_in_input_order() {
    let body = r#"task {
        let results=await task.Task.all[Int,Reply,Int]([ask(1),ask(2)]);
        List.induct[Int](_ => Int, 0, (n,_,k) => n + 10*k, results)
    }"#;
    assert_eq!(scenario(DRIVER, body, "[2,1]"), "(12, 21)");
    let poll = DRIVER
        .replace(
            "() => task.Poll[Int,Reply].Pending {}",
            "() => answer(ready,issued)",
        )
        .replace(
            "wait_any: () => answer(ready,issued)",
            "wait_any: () => {mark(log,8); answer(ready,issued)}",
        );
    assert_eq!(scenario(&poll, body, "[2,1]"), "(12, 21)");
}

#[test]
fn a_cancelled_acquisition_releases_only_if_it_committed() {
    let race = r#"task {
        let winner=await task.Task.race[Int,Reply,Int,Int](ask(1),scoped(2,ask(3),7));
        await ask(4)
    }"#;
    assert_eq!(scenario(DRIVER, race, "[1,7,4]"), "(12974, 4)");
    let cancelled = DRIVER.replace("AlreadyCompleted {reply:t.request}", "Cancelled {}");
    assert_eq!(scenario(&cancelled, race, "[1,4]"), "(1294, 4)");
    // A loser that already acquired must also release on cancellation of use.
    assert_eq!(scenario(&cancelled, race, "[2,1,7,4]"), "(123974, 4)");
}

#[test]
fn cleanup_queues_other_completions_and_consumes_committed_acquisitions_once() {
    let all = r#"task {
        let xs=await task.Task.all[Int,Reply,Int]([scoped(1,ask(3),7),ask(2)]);
        List.induct[Int](_ => Int, 0, (n,_,k) => n + 10*k, xs)
    }"#;
    assert_eq!(scenario(DRIVER, all, "[1,3,2,7]"), "(1237, 23)");
    let race = r#"task {
        match await task.Task.race[Int,Reply,Int,Int](scoped(1,ask(3),7), scoped(2,ask(5),8)) {
            Either[Int,Int].Left {value:let x} => x, _ => 0
        }
    }"#;
    // While waiting for 7, acquisition 2 completed. Do not cancel 2
    // again or enter its use. Its release 8 must finish before returning.
    assert_eq!(scenario(DRIVER, race, "[1,3,2,7,8]"), "(12378, 3)");
}

#[test]
fn the_empty_group_finishes_without_waiting_and_equal_requests_can_overlap() {
    let empty = "task { let xs=await task.Task.all[Int,Reply,Int]([]); 4 }";
    assert_eq!(scenario(DRIVER, empty, "[]"), "(0, 4)");
    let race = "task { let x=await task.Task.race[Int,Reply,Int,Int](ask(1),ask(1)); 0 }";
    assert_eq!(scenario(DRIVER, race, "[1]"), "(119, 0)");
}

#[test]
fn identical_requests_can_complete_in_reverse_without_swapping_results() {
    let source = r#"
import task;
fn Reply(q: Int) -> Type { Int }
static T = task.Ticket[Int, Reply];
fn main() ~> Int {
    let stack = Ref.new[List[T]]([]);
    let send = (t:T) => Ref.set(stack,List[T].Item {value:t,rest:Ref.get(stack)});
    let driver = task.Driver[Int, Reply] {
        submit: send, submit_cleanup: send,
        poll: () => task.Poll[Int,Reply].Pending {},
        wait_any: () => match Ref.get(stack) {
            List[T].Empty {} => task.Poll[Int,Reply].Pending {},
            List[T].Item { value: let t, rest: let rest } => {
                Ref.set(stack,rest);
                let n = match rest {
                    List[T].Empty {} => 10,
                    List[T].Item { value: let earlier, ... } => if t.same(earlier) { 0 } else { 20 },
                };
                task.Poll[Int,Reply].Ready {
                    completed: task.Completed[Int,Reply] { ticket:t, reply:n },
                }
            },
        },
        cancel: t => task.CancelOutcome[Int,Reply,t.request].Cancelled {},
    };
    let read = task.Task.request[Int,Reply](1);
    let values = task.run(driver, task.Task.all[Int,Reply,Int]([read, read]));
    List.induct[Int](_ => Int, 0, (x,_,rest) => x + 100*rest, values)
}"#;
    assert_eq!(run(source), "2010");
}

#[test]
fn consumed_ordinary_cleanup_buffered_and_cancelled_tickets_are_dead() {
    let all = "task { let xs=await task.Task.all[Int,Reply,Int]([scoped(1,ask(3),7),ask(2)]); 0 }";
    let race =
        "task { let x=await task.Task.race[Int,Reply,Int,Int](ask(1),ask(2)); await ask(4) }";
    for (body, replies) in [
        ("task { let a = await ask(1); await ask(2) }", "[1,1]"),
        ("scoped(1,ask(2),3)", "[1,2,2]"),
        (
            "task { let a=await scoped(1,ask(2),3); await ask(4) }",
            "[1,2,3,3]",
        ),
        (all, "[1,3,2,2,7]"),
        (race, "[1,2]"),
    ] {
        let problem = check(&program(DRIVER, body, replies)).run().unwrap_err();
        assert!(
            problem.contains("stale, foreign or repeated ticket"),
            "{problem}"
        );
    }
    // Cancelled and AlreadyCompleted both consume the cancelled ticket.
    let stopped = DRIVER.replace("AlreadyCompleted {reply:t.request}", "Cancelled {}");
    let late = check(&program(&stopped, race, "[1,2]")).run().unwrap_err();
    assert!(late.contains("stale, foreign or repeated ticket"), "{late}");
    for (body, replies) in [("ask(1)", "[]"), ("scoped(1,ask(2),3)", "[1,2]")] {
        let problem = check(&program(DRIVER, body, replies)).run().unwrap_err();
        assert!(
            problem.contains("wait_any returned without a completion"),
            "{problem}"
        );
    }
}

#[test]
fn repeated_submission_and_fresh_runs_do_not_revive_an_old_ticket() {
    let twice = r#"import task;
fn Reply(q: Int) -> Type { Int }
fn read() -> task.Task[Int, Reply, Int] { task.Task.request[Int, Reply](1) }

fn main() ~> (: Int, : Int) {
    let pending = Ref.new[task.Poll[Int, Reply]](task.Poll[Int, Reply].Pending {});
    let send = (t: task.Ticket[Int, Reply]) => {
        let previous = Ref.get(pending);
        let next = match previous {
            task.Poll[Int, Reply].Pending {} => task.Poll[Int, Reply].Ready {
                completed: task.Completed[Int, Reply] { ticket: t, reply: 10 },
            },
            task.Poll[Int, Reply].Ready { completed: let old } => task.Poll[Int, Reply].Ready {
                completed: task.Completed[Int, Reply] {
                    ticket: t, reply: if old.ticket.same(t) { 0 } else { 20 },
                },
            },
        };
        Ref.set(pending, next)
    };
    let d = task.Driver[Int, Reply] {
        submit: send, submit_cleanup: send,
        poll: () => task.Poll[Int, Reply].Pending {},
        wait_any: () => Ref.get(pending),
        cancel: t => task.CancelOutcome[Int, Reply, t.request].Cancelled {},
    };
    task.run(d, task { let a = await read(); (a, await read()) })
}"#;
    let separate = twice.replace(
        "task.run(d, task { let a = await read(); (a, await read()) })",
        "(task.run(d, read()), task.run(d, read()))",
    );
    for source in [twice, &separate] {
        assert_eq!(run(source), "(10, 20)");
        let replay = source.replace("ticket: t, reply: if", "ticket: old.ticket, reply: if");
        assert!(
            check(&replay)
                .run()
                .unwrap_err()
                .contains("stale, foreign or repeated ticket")
        );
        // A dishonest driver can still attach bad contents to a valid ticket.
        assert_eq!(
            run(&source.replace("else { 20 }", "else { 10 }")),
            "(10, 10)"
        );
    }
}

#[test]
fn ticket_identity_is_private_and_the_request_indexes_the_reply() {
    let prefix = "import task; fn Reply(q: Int) -> Type { Int }";
    for body in [
        "fn forge() -> task.Ticket[Int, Reply] { task.Ticket[Int, Reply] {request:1, id:7} }",
        "fn peek(t:task.Ticket[Int, Reply]) -> Int { t.id }",
        "fn peek(t:task.Ticket[Int, Reply]) -> Int { match t { task.Ticket[Int, Reply] {id: let i, ...} => i } }",
        "fn peek(t:task.Ticket[Int, Reply]) -> Int { let task.Ticket[Int, Reply] {id: let i, ...} = t; i }",
    ] {
        reject(&format!("{prefix} {body}"), "private_member");
    }
    reject(
        &format!(
            "{prefix} fn forge() -> task.Ticket[Int, Reply] {{ task.Ticket[Int, Reply] {{request:1}} }}"
        ),
        "missing_field",
    );
    reject(
        r#"import task;
fn Reply(q: Bool) -> Type {
    match q { Bool.True {} => Int, Bool.False {} => Bool }
}
fn bad(t: task.Ticket[Bool, Reply]) -> task.Completed[Bool, Reply] {
    task.Completed[Bool, Reply] { ticket: t, reply: false }
}"#,
        "type_mismatch",
    );
}

#[test]
fn bind_stays_at_one_result_level() {
    reject(
        r#"import task;
fn Reply(q: Int) -> Type { Int }
static Job = task.Task[Int, Reply, Int];
fn issue(n: Int) -> Job { task.Task.request[Int, Reply](n) }
fn planned() -> task.Task[Int, Reply, Job] { task { let n = await issue(1); issue(n + 1) } }"#,
        "universe_mismatch",
    );
}

#[test]
fn strict_condition_warning_points_to_the_original_suspension() {
    let source = program(
        DRIVER,
        "task { if h: (false, 2 = await ask(2)) {1} else {0} }",
        "[2]",
    );
    let warnings = check(&source).warnings;
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "W_STRICT_CONDITION");
    let span = warnings[0].primary_span.as_ref().unwrap();
    assert_eq!(&source[span.byte_range().unwrap()], "await ask(2)");
    let no_skip = program(
        DRIVER,
        "task { let u = (); if (u, 2 = await ask(2)) {1} else {0} }",
        "[2]",
    );
    assert!(check(&no_skip).warnings.is_empty());
}

#[test]
fn await_does_not_cross_a_new_binding_or_type_scope() {
    for body in [
        "await ask(1)",
        "task { let f=() => await ask(1); 0 }",
        "task { fn f() -> Int { await ask(1) } 0 }",
        "task { match 1 { _ when (1 = await ask(1)) => 1, _ => 2 } }",
        "task { let n: await ask(1) = 0; n }",
    ] {
        reject(
            &format!("{DRIVER} fn bad() -> task.Task[Int,Reply,Int] {{ {body} }}"),
            "await_outside_task",
        );
    }
    reject(
        &format!(
            "{DRIVER} fn bad() -> task.Task[Int,Reply,Int] {{task {{await ask(1); await bad()}}}}"
        ),
        "type_mismatch",
    );
}
