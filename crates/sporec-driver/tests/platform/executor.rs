use super::*;
use std::collections::VecDeque;

// A third-party driver is ordinary Spore. The host supplies five small
// I/O operations and has no knowledge of continuation, race or scope state.
const DRIVER: &str = r#"import native;
import task;
pub static App = () ~> Int;
fn Reply(q: Int) -> Type { Int }
static T = task.Ticket[Int,Reply];
static Event = task.Poll[Int,Reply];
fn driver() ~> task.Driver[Int, Reply] {
    # The scripted host uses distinct operation numbers. It never sees or
    # manufactures the executor's tickets.
    let issued = Ref.new[List[T]]([]);
    let save = (t:T) => Ref.set(issued, List[T].Item {value:t,rest:Ref.get(issued)});
    let answer = (i:Int) => {
        let ts = Ref.get(issued);
        List.inductor[T](_ => Event, task.Poll[Int,Reply].Pending {},
        (t,_,other) => if t.request == i {
            task.Poll[Int,Reply].Ready {completed:task.Completed[Int,Reply] {ticket:t,reply:i}}
        } else {other}, ts)
    };
    task.Driver[Int, Reply] {
        submit: t => {save(t); native.send(t.request); ()},
        submit_cleanup: t => {save(t); native.release(t.request); ()},
        poll: () => answer(native.poll()),
        wait_any: () => answer(native.wait()),
        cancel: t => {
            if native.stop(t.request) {
                task.CancelOutcome[Int,Reply,t.request].Cancelled {}
            } else {
                task.CancelOutcome[Int,Reply,t.request].AlreadyCompleted {reply:t.request}
            }
        },
    }
}
static Job = task.Task[Int,Reply,Int];
fn ask(n:Int) -> Job { task.Task.request[Int,Reply](n) }
fn done(n:Int) -> Job { task.Task.done[Int,Reply,Int](n) }
fn scoped(a:Int,t:Job,z:Int) -> Job {
    task.Task.with_resource[Int,Reply,Int](a,_ => t,_ => task.Cleanup.request[Int,Reply](z))
}
fn race(left:Job,right:Job) -> Job {
    task {
        match await task.Task.race[Int,Reply,Int,Int](left,right) {
            Either[Int,Int].Left {value: let n} => n,
            Either[Int,Int].Right {value: let n} => n,
        }
    }
}
fn job() -> Job { JOB }
pub fn execute() ~> Int { task.run(driver(), job()) }
"#;

const OPS: &str = "pub fn send(q:Int) ~> Int;
pub fn release(q:Int) ~> Int;
pub fn poll() ~> Int;
pub fn wait() ~> Int;
pub fn stop(q:Int) ~> Bool;";

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Immediate,
    Blocking,
    Stepped,
}

struct Script {
    mode: Mode,
    replies: VecDeque<i32>,
    early: VecDeque<(Wake, DataValue)>,
    trace: Vec<String>,
}

impl Script {
    fn new(mode: Mode, replies: &[i32]) -> Self {
        Self {
            mode,
            replies: replies.iter().copied().collect(),
            early: VecDeque::new(),
            trace: vec![],
        }
    }

    fn event(
        &mut self,
        wake: Wake,
        label: String,
        reply: DataValue,
    ) -> Result<Poll<DataValue>, String> {
        self.trace.push(label);
        if self.mode == Mode::Immediate {
            return Ok(Poll::Ready(reply));
        }
        // The completion arrives *before* Pending is returned. It is
        // consumed once, after the VM gives control back to this host.
        self.early.push_back((wake, reply));
        Ok(Poll::Pending)
    }

    fn wait(&mut self, expected: &Wake) -> Result<DataValue, String> {
        assert_eq!(self.early.len(), 1);
        let (wake, reply) = self.early.pop_front().unwrap();
        assert_eq!(&wake, expected);
        Ok(reply)
    }

    fn read(&mut self) -> i32 {
        self.replies.pop_front().expect("unexpected wait or cancel")
    }
}

fn provider() -> Bindings<Script> {
    let mut host = Bindings::<Script>::new();
    let int = Signature::runtime([Abi::Int], Abi::Int);
    let read = Signature::runtime([], Abi::Int);
    host.export("run", read.clone()).unwrap();
    host.operation("send", int.clone(), |s, args, wake| {
        let DataValue::Int(n) = &args[0] else {
            panic!()
        };
        s.event(wake, format!("send{n}"), args[0].clone())
    })
    .unwrap();
    host.operation("release", int, |s, args, wake| {
        let DataValue::Int(n) = &args[0] else {
            panic!()
        };
        s.event(wake, format!("release{n}"), args[0].clone())
    })
    .unwrap();
    host.operation("poll", read.clone(), |s, _, wake| {
        let n = if s.replies.front().is_some_and(|n| *n < 0) {
            -s.read()
        } else {
            0
        };
        s.event(wake, format!("poll{n}"), number(n))
    })
    .unwrap();
    host.operation("wait", read, |s, _, wake| {
        let n = s.read();
        s.event(wake, format!("wait{n}"), number(n))
    })
    .unwrap();
    host.operation(
        "stop",
        Signature::runtime([Abi::Int], Abi::Bool),
        |s, args, wake| {
            let DataValue::Int(n) = &args[0] else {
                panic!()
            };
            let cancelled = s.read() == 0;
            s.event(
                wake,
                format!("stop{n}:{cancelled}"),
                DataValue::Bool(cancelled),
            )
        },
    )
    .unwrap();
    host
}

fn program(job: &str) -> Program<Script> {
    let p = Project::new();
    p.write("third-party/src/native.sp", OPS);
    p.write("third-party/src/api.sp", &DRIVER.replace("JOB", job));
    p.write("src/main.sp","import api; fn main() ~> Int { let cell = Ref.new(1); let result = api.execute(); result + Ref.get(cell) - 1 }");
    p.write("third-party/src/bridge.sp","import api; type Exports { pub field run: () ~> Int; } fn connect(app: api.App) -> Exports { Exports { run: () => app() } }");
    p.link(provider()).unwrap_or_else(|e| panic!("{job}\n{e}"))
}

fn trace(job: &str, replies: &[i32], expected: &str, result: i32) {
    let program = program(job);
    for mode in [Mode::Immediate, Mode::Blocking, Mode::Stepped] {
        let mut instance = program.instantiate(Script::new(mode, replies)).unwrap();
        assert!(instance.state().trace.is_empty());
        let value = if mode == Mode::Stepped {
            let mut next = instance.start("run", vec![]).unwrap();
            loop {
                match next {
                    Progress::Returned(v) => break v,
                    Progress::Waiting(wake) => {
                        assert!(instance.start("run", vec![]).is_err());
                        assert!(instance.close().is_err());
                        let reply = instance.state_mut().wait(&wake).unwrap();
                        next = instance.resume(&wake, reply.clone()).unwrap();
                        assert!(instance.resume(&wake, reply).is_err());
                    }
                }
            }
        } else {
            instance.run("run", vec![], Script::wait).unwrap()
        };
        assert_eq!(instance.state().trace.join(" "), expected, "{job}");
        assert_eq!(value, number(result), "{job}");
        assert!(instance.state().replies.is_empty() && instance.state().early.is_empty());
        instance.close().unwrap();
    }
}

#[test]
fn race_starts_left_first_and_delivers_only_after_the_loser_stops() {
    trace("race(done(1),ask(2))", &[], "", 1);
    trace("race(done(1),done(2))", &[], "", 1);
    trace("race(ask(2),done(1))", &[0], "send2 stop2:true", 1);
    trace(
        "race(ask(1),ask(2))",
        &[-2, 0],
        "send1 send2 poll2 stop1:true",
        2,
    );
    trace(
        "race(ask(1),ask(2))",
        &[1, 0],
        "send1 send2 poll0 wait1 stop2:true",
        1,
    );
}

#[test]
fn a_timer_cannot_overtake_a_release_or_cancel_a_buffered_completion() {
    let race = "race(scoped(1,done(1),7),ask(2))";
    trace(
        race,
        &[1, 2, 7],
        "send1 send2 poll0 wait1 release7 wait2 wait7",
        1,
    );
    trace(
        race,
        &[1, 7, 0],
        "send1 send2 poll0 wait1 release7 wait7 stop2:true",
        1,
    );
    trace(race, &[2, 0], "send1 send2 poll0 wait2 stop1:true", 2);
    trace(
        race,
        &[2, 1, 7],
        "send1 send2 poll0 wait2 stop1:false release7 wait7",
        2,
    );
    trace(
        "race(scoped(1,done(1),7),scoped(2,ask(3),8))",
        &[1, 2, 7, 8],
        "send1 send2 poll0 wait1 release7 wait2 wait7 release8 wait8",
        1,
    );
}

#[test]
fn nested_release_precedes_outer_continuation_and_all_preserves_input_order() {
    trace(
        "task { let x = await race(scoped(1,scoped(3,ask(5),7),8),ask(2)); x + await ask(4) }",
        &[1, 3, 2, 0, 7, 8, 4],
        "send1 send2 poll0 wait1 send3 poll0 wait3 send5 poll0 wait2 stop5:true release7 wait7 release8 wait8 send4 poll0 wait4",
        6,
    );
    trace(
        "task { let xs = await task.Task.all[Int,Reply,Int]([ask(1),ask(2),ask(3),ask(4)]); List.inductor[Int](_ => Int, 0, (n,_,k) => n+10*k, xs) }",
        &[4, 3, 2, 1],
        "send1 send2 send3 send4 poll0 wait4 poll0 wait3 poll0 wait2 poll0 wait1",
        4321,
    );
    trace(
        "task { match (await ask(1), await ask(2)) { (0,_) => 7, (1,let n) => n, _ => 0 } }",
        &[1, 2],
        "send1 poll0 wait1 send2 poll0 wait2",
        2,
    );
}

#[test]
fn cancelling_a_nested_all_drains_buffered_and_racing_acquisitions_before_the_parent() {
    let job = r#"task {
        let acquire = task.Task.with_resource[Int,Reply,Int](
            4, _ => ask(5), handle => task.Cleanup.request[Int,Reply](handle + 4)
        );
        let batch = task {
            let _ = await task.Task.all[Int,Reply,Int]([ask(3),acquire]);
            await ask(6)
        };
        let winner = await race(scoped(1,done(1),7),scoped(2,batch,9));
        winner + await ask(10)
    }"#;
    // While release 7 is pending, request 3 finishes. Acquisition 4 can
    // still be stopped, commit during cancellation, or already be buffered.
    let prefix = "send1 send2 poll0 wait2 send3 send4 poll0 wait1 release7 wait3";
    for (replies, middle) in [
        (&[2, 1, 3, 7, 0, 9, 10][..], "wait7 stop4:true"),
        (
            &[2, 1, 3, 7, 1, 8, 9, 10][..],
            "wait7 stop4:false release8 wait8",
        ),
        (&[2, 1, 3, 4, 7, 8, 9, 10][..], "wait4 wait7 release8 wait8"),
    ] {
        trace(
            job,
            replies,
            &format!("{prefix} {middle} release9 wait9 send10 poll0 wait10"),
            11,
        );
    }
}

#[test]
fn a_nested_race_uses_arrival_order_after_sibling_cleanup() {
    let job = r#"task {
        let xs = await task.Task.all[Int,Reply,Int]([scoped(1,done(1),7),race(ask(2),ask(3))]);
        List.inductor[Int](_ => Int, 0, (n,_,k) => n + 10*k, xs)
    }"#;
    for (first, second) in [(2, 3), (3, 2)] {
        trace(
            job,
            &[1, first, second, 7],
            &format!("send1 send2 send3 poll0 wait1 release7 wait{first} wait{second} wait7"),
            1 + 10 * first,
        );
    }
}

#[test]
fn a_foreign_or_mistyped_wake_does_not_consume_the_real_continuation() {
    let program = program("ask(1)");
    let mut a = program
        .instantiate(Script::new(Mode::Stepped, &[-1]))
        .unwrap();
    let mut b = program
        .instantiate(Script::new(Mode::Stepped, &[-1]))
        .unwrap();
    let Progress::Waiting(wa) = a.start("run", vec![]).unwrap() else {
        panic!()
    };
    let Progress::Waiting(wb) = b.start("run", vec![]).unwrap() else {
        panic!()
    };
    assert!(a.resume(&wb, number(1)).is_err());
    assert!(a.resume(&wa, DataValue::Unit).is_err());
    for (instance, first) in [(&mut a, wa), (&mut b, wb)] {
        let reply = instance.state_mut().wait(&first).unwrap();
        let Progress::Waiting(second) = instance.resume(&first, reply).unwrap() else {
            panic!()
        };
        let reply = instance.state_mut().wait(&second).unwrap();
        assert_eq!(
            instance.resume(&second, reply).unwrap(),
            Progress::Returned(number(1))
        );
        assert_eq!(instance.state().trace, ["send1", "poll1"]);
    }
}

#[test]
fn an_interrupted_blocking_wait_can_resume_cleanup_in_the_event_loop() {
    let program = program("scoped(1,done(6),7)");
    let mut instance = program
        .instantiate(Script::new(Mode::Blocking, &[1, 7, 1, 7]))
        .unwrap();
    let mut previous = None;
    for round in 1..=2 {
        assert!(instance.pending_wake().is_none());
        let result = instance.run("run", vec![], |s, wake| {
            if s.trace.last().unwrap() == "wait7" {
                return Err("wait interrupted".into());
            }
            s.wait(wake)
        });
        assert_eq!(result, Err("wait interrupted".into()));
        assert!(instance.close().is_err());
        let wake = instance.pending_wake().unwrap().clone();
        if let Some(stale) = &previous {
            assert!(instance.resume(stale, number(7)).is_err());
        }
        let reply = instance.state_mut().wait(&wake).unwrap();
        assert_eq!(
            instance.resume(&wake, reply).unwrap(),
            Progress::Returned(number(6))
        );
        assert!(instance.pending_wake().is_none());
        assert_eq!(
            instance.state().trace,
            ["send1", "poll0", "wait1", "release7", "wait7"].repeat(round)
        );
        previous = Some(wake);
    }
    instance.close().unwrap();
}
