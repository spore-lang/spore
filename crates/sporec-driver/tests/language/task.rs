use super::*;

const DRIVER: &str = r#"
    import task;
    fn Reply(q: Int) -> Type { Int }
    fn ticket(id:Int) -> task.Ticket[Int,Reply] {
        task.Ticket[Int,Reply] { request:id, id:id }
    }
    fn mark(log:Ref[Int], id:Int) ~> task.Ticket[Int,Reply] {
        Ref.set(log,Ref.get(log)*10+id); ticket(id)
    }
    fn answer(ready:Ref[List[Int]]) ~> task.Completed[Int,Reply] {
        let id = match Ref.get(ready) {
            List[Int].Empty {} => 0,
            List[Int].Item {value:let n, rest:let tail} => { Ref.set(ready,tail); n },
        };
        task.Completed[Int,Reply] { ticket: ticket(id), reply: id }
    }
    fn driver(log:Ref[Int], ready:Ref[List[Int]]) -> task.Driver[Int,Reply] {
        task.Driver[Int,Reply] {
            submit: n => mark(log,n),
            submit_cleanup: n => mark(log,n),
            poll: () => task.Poll[Int,Reply].Pending {},
            wait_any: () => answer(ready),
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
fn sequential_and_conditional_awaits_respect_the_selected_path() {
    for (body, replies, expected) in [
        (
            "task { await ask(1) * 10 + await ask(2) }",
            "[1,2]",
            "(12, 12)",
        ),
        (
            "task { if (0 = await ask(1), 2 = await ask(2)) {5} else {await ask(3)} }",
            "[1,3]",
            "(13, 3)",
        ),
        (
            "task { match (await ask(1),await ask(2)) { (2,_) => 4, _ => await ask(3) } }",
            "[1,3]",
            "(13, 3)",
        ),
        (
            "task { match (await ask(1),await ask(2)) { (2,_) => 4, (1,let n) => n, _ => await ask(3) } }",
            "[1,2]",
            "(12, 2)",
        ),
        (
            "task { match ((await ask(1),await ask(2)),await ask(3)) { ((1,3),_) => 5, _ => 4 } }",
            "[1,2]",
            "(12, 4)",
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
        List.inductor[Int](_ => Int, 0, (n,_,k) => n + 10*k, results)
    }"#;
    assert_eq!(scenario(DRIVER, body, "[2,1]"), "(12, 21)");
    let poll = DRIVER
        .replace(
            "() => task.Poll[Int,Reply].Pending {}",
            "() => task.Poll[Int,Reply].Ready {completed: answer(ready)}",
        )
        .replace(
            "wait_any: () => answer(ready)",
            "wait_any: () => {mark(log,8); answer(ready)}",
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
        List.inductor[Int](_ => Int, 0, (n,_,k) => n + 10*k, xs)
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
fn the_empty_group_finishes_without_waiting_and_bad_live_tickets_are_diagnosed() {
    let empty = "task { let xs=await task.Task.all[Int,Reply,Int]([]); 4 }";
    assert_eq!(scenario(DRIVER, empty, "[]"), "(0, 4)");
    let race = "task { let x=await task.Task.race[Int,Reply,Int,Int](ask(1),ask(1)); 0 }";
    for (body, replies, message) in [
        (race, "[1]", "reused a live ticket"),
        ("ask(1)", "[7]", "completed an unknown ticket"),
        (
            "scoped(1,ask(2),3)",
            "[1,2,9]",
            "invalid completion during cleanup",
        ),
    ] {
        let problem = check(&program(DRIVER, body, replies)).run().unwrap_err();
        assert!(problem.to_string().contains(message), "{problem}");
    }
}

#[test]
fn a_dependent_reply_must_belong_to_the_submitted_request() {
    let wrong = r#"import task;
fn Reply(q: Bool) -> Type {
    match q { Bool.True {} => Int, Bool.False {} => Bool }
}
fn issue(q: Bool) -> task.Ticket[Bool, Reply] {
    task.Ticket[Bool, Reply] { id: 7, request: q }
}
fn main() ~> Int {
    let d = task.Driver[Bool, Reply] {
        submit: issue, submit_cleanup: issue,
        poll: () => task.Poll[Bool, Reply].Pending {},
        wait_any: () => task.Completed[Bool, Reply] { ticket: issue(false), reply: false },
        cancel: t => task.CancelOutcome[Bool, Reply, t.request].Cancelled {},
    };
    task.run(d, task.Task.request[Bool,Reply](true))
}"#;
    let valid = wrong.replace("issue(false), reply: false", "issue(true), reply: 17");
    assert_eq!(run(&valid), "17");
    let wrong_submit = valid.replace("submit: issue,", "submit: _ => issue(false),");
    for (source, message) in [
        (wrong, "different request"),
        (&wrong_submit, "ticket for another request"),
    ] {
        assert!(check(source).run().unwrap_err().contains(message));
    }
}

#[test]
fn await_does_not_cross_a_new_binding_or_type_scope() {
    for body in [
        "await ask(1)",
        "task { let f=() => await ask(1); 0 }",
        "task { fn f() -> Int { await ask(1) } 0 }",
        "task { if h: 1 = await ask(1) {1} else {2} }",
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
