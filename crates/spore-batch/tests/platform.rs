#![cfg(unix)]
use spore_batch::{Grant, Host, Limits, link};
use sporec_driver::platform::{DataValue, Program, Progress};
use std::{
    cell::Cell,
    fs,
    path::PathBuf,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/batch")
}

fn grant(executable: &str) -> Grant {
    Grant {
        program: executable.into(),
        directory: "/".into(),
        environment: Default::default(),
    }
}

fn program(body: &str) -> Program<Host> {
    let temp = tempfile::tempdir().unwrap();
    let app = temp.path();
    let platform = root().join("platform").canonicalize().unwrap();
    fs::create_dir(app.join("src")).unwrap();
    let manifest = fs::read_to_string(root().join("spore.toml")).unwrap();
    let (header, _) = manifest.split_once("[dependencies]").unwrap();
    fs::write(
        app.join("spore.toml"),
        format!("{header}[dependencies]\nbatch = {{ path = {platform:?} }}\n"),
    )
    .unwrap();
    let prelude = r#"
        import jobs;
        import process;
        import workers;
        import task;
        import os;
        import numeric;
        static Q = jobs.Request;
        static P = jobs.Reply;
        static cmd = process.command("echo", [], [0u8, 255u8, 65u8]);
        fn value(result: jobs.Outcome) -> Int {
            match result {
                jobs.Outcome.Denied {} => 91,
                jobs.Outcome.Unavailable {} => 92,
                jobs.Outcome.StartFailed {} => 93,
                jobs.Outcome.Finished { status: jobs.Termination.Signaled { signal: let s }, ... } => 100 + s,
                jobs.Outcome.Finished { status: jobs.Termination.Exited { code: let status },
                    written: let written, stdout: let out, stderr: let err } =>
                        if written, out.eof, err.eof {
                            let n = List.induct[os.Byte](_ => Int, 0, (b, _, x) => numeric.U8.to_int(b) + x, out.bytes);
                            if out.truncated { 1000 + n } else { n + status }
                        } else { 94 },
            }
        }
    "#;
    fs::write(app.join("src/main.sp"), format!("{prelude}\n{body}")).unwrap();
    link(app, &platform).unwrap()
}

fn run(program: &Program<Host>, host: Host, expected: i32) {
    let mut instance = program.instantiate(host).unwrap();
    let value = instance.run("run", vec![], Host::wait).unwrap();
    assert_eq!(instance.state_mut().outstanding(), 0);
    instance.close().unwrap();
    assert_eq!(value, DataValue::Int(expected.into()));
}

#[test]
fn one_checked_report_supports_different_instance_policies() {
    let program = link(&root(), &root().join("platform")).unwrap();
    let permit = |limits| {
        Host::new(limits, |request| {
            (request.tool == "exporter" && request.args.is_empty()).then(|| grant("/bin/cat"))
        })
    };
    run(&program, Host::default(), -1);
    run(&program, permit(Limits::default()), -4);
    run(
        &program,
        permit(Limits {
            stdout: 3,
            ..Limits::default()
        })
        .with_computation(),
        -2,
    );
    run(
        &program,
        permit(Limits {
            workers: 1,
            ..Limits::default()
        })
        .with_computation(),
        -4,
    );
    run(&program, permit(Limits::default()).with_computation(), 30);
    assert!(link(&root(), &root()).is_err());
}

#[test]
fn delayed_immediate_and_raw_submissions_all_check_the_actual_arguments() {
    let program = program(
        r#"
        static idle = process.capture(process.command("never", [], []));
        fn main() ~> Int {
            let a = process.run(cmd);
            let b = jobs.execute[jobs.Outcome](process.capture(cmd));
            let bad = process.command("echo", ["--write"], []);
            let request = jobs.Request.Capture { command: bad };
            let raw = task.Task.request[Q, P](request);
            let reply = jobs.execute[P(request)](raw);
            let c = Id.transport[Type, P(request), jobs.Outcome](t => t, jobs.capture_reply(bad), reply);
            value(a) + value(b) + value(c)
        }
    "#,
    );
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    let host = Host::new(Limits::default(), move |request| {
        counter.set(counter.get() + 1);
        assert_eq!(request.tool, "echo");
        (request.args.is_empty() && request.input == [0, 255, 65]).then(|| grant("/bin/cat"))
    });
    assert_eq!(calls.get(), 0);
    run(&program, host, 731);
    assert_eq!(calls.get(), 3);
}

#[test]
fn a_queued_command_is_data_not_an_execution_grant() {
    let program = program(
        r#"
        fn main() ~> Int {
            match jobs.next_command() {
                List[Str].Empty {} => 0,
                List[Str].Item { value: let tool, rest: let args } =>
                    value(process.run(process.command(tool, args, []))),
            }
        }
    "#,
    );
    run(&program, Host::default(), 0);
    let batch = vec![vec!["/bin/echo".into(), "hello".into()]];
    run(
        &program,
        Host::default().with_batch(batch, |_, _, _| Ok(())).unwrap(),
        91,
    );
    assert!(
        Host::default()
            .with_batch(vec![vec![]], |_, _, _| Ok(()))
            .is_err()
    );
}

#[test]
fn launch_failure_overload_denial_and_truncation_are_distinct() {
    let program = program("fn main() ~> Int { value(process.run(cmd)) }");
    run(&program, Host::default(), 91);
    run(
        &program,
        Host::new(
            Limits {
                workers: 0,
                ..Limits::default()
            },
            |_| Some(grant("/bin/cat")),
        ),
        92,
    );
    run(
        &program,
        Host::new(Limits::default(), |_| Some(grant("/no/such/spore/tool"))),
        93,
    );
    run(
        &program,
        Host::new(
            Limits {
                stdout: 2,
                ..Limits::default()
            },
            |_| Some(grant("/bin/cat")),
        ),
        1255,
    );
}

#[test]
fn the_spore_reply_preserves_nonzero_exit_stderr_and_signals() {
    let program = program(
        r#"
        fn main() ~> Int {
            let status = process.run(process.command("fixed", ["-c", "printf ab >&2; exit 7"], []));
            let signal = process.run(process.command("fixed", ["-c", "kill -TERM $$"], []));
            match status {
                jobs.Outcome.Finished {
                    status: jobs.Termination.Exited { code: let n },
                    stderr: let err, stdout: let out, ...
                } => if err.eof, err.truncated, out.eof {
                    let kept = List.induct[os.Byte](_ => Int, 0, (b, _, sum) => numeric.U8.to_int(b) + sum, err.bytes);
                    n * 1000000 + kept * 1000 + value(signal)
                } else { 0 },
                _ => 0,
            }
        }
    "#,
    );
    let host = Host::new(
        Limits {
            stderr: 1,
            ..Limits::default()
        },
        |r| {
            (r.tool == "fixed"
                && (r.args == ["-c", "printf ab >&2; exit 7"] || r.args == ["-c", "kill -TERM $$"]))
            .then(|| grant("/bin/sh"))
        },
    );
    run(&program, host, 7_097_115);
}

#[test]
fn all_restores_input_order_and_identical_requests_have_separate_tickets() {
    let program = program(
        r#"
        fn main() ~> Int {
            let good = process.capture(cmd);
            let denied = process.capture(process.command("other", [], []));
            let group = task.Task.all[Q, P, jobs.Outcome]([good, denied, good]);
            let values = jobs.execute[List[jobs.Outcome]](group);
            List.induct[jobs.Outcome](_ => Int, 0, (v, _, rest) => value(v) + 1000 * rest, values)
        }
    "#,
    );
    let host = Host::new(Limits::default(), |r| {
        (r.tool == "echo").then(|| grant("/bin/cat"))
    });
    run(&program, host, 320091320);
}

#[test]
fn race_waits_for_the_cancelled_jobs_before_reusing_slots() {
    let program = program(
        r#"
        fn main() ~> Int {
            let slow = process.capture(process.command("sleep", ["30"], []));
            let group = task.Task.all[Q, P, jobs.Outcome]([slow, slow]);
            let race = task.Task.race[Q, P, List[jobs.Outcome], Unit](group, task.Task.done[Q, P, Unit](()));
            let winner = jobs.execute[Either[List[jobs.Outcome], Unit]](race);
            match winner {
                Either.Right { ... } => value(process.run(cmd)),
                Either.Left { ... } => 0,
            }
        }
    "#,
    );
    let host = Host::new(
        Limits {
            workers: 2,
            ..Limits::default()
        },
        |r| match r.tool.as_str() {
            "sleep" if r.args == ["30"] => Some(grant("/bin/sleep")),
            "echo" if r.args.is_empty() => Some(grant("/bin/cat")),
            _ => None,
        },
    );
    run(&program, host, 320);
}

#[test]
fn committed_acquisition_losing_a_race_still_executes_cleanup() {
    let program = program(
        r#"
        fn main() ~> Int {
            let body = task.Task.with_resource[Q, P, Int](
                jobs.Request.Capture { command: cmd },
                _ => task.Task.done[Q, P, Int](0),
                _ => task.Cleanup.request[Q, P](jobs.Request.SumSquares { input: [2u8] })
            );
            let race = task.Task.race[Q, P, Int, Int](body, task.Task.done[Q, P, Int](7));
            let winner = jobs.execute[Either[Int, Int]](race);
            match winner {
                Either.Right { value: let n } => n,
                Either.Left { ... } => 0,
            }
        }
    "#,
    );
    let mut instance = program
        .instantiate(Host::default().with_computation())
        .unwrap();
    // The denied acquisition already has a reply. The only parked job is release.
    let Progress::Waiting(wake) = instance.start("run", vec![]).unwrap() else {
        panic!()
    };
    assert_eq!(instance.state_mut().outstanding(), 1);
    let answer = instance.state_mut().wait(&wake).unwrap();
    assert_eq!(
        instance.resume(&wake, answer).unwrap(),
        Progress::Returned(DataValue::Int(7.into()))
    );
    assert_eq!(instance.state_mut().outstanding(), 0);
    instance.close().unwrap();
}

fn slow_tool(dir: &tempfile::TempDir) -> Host {
    let cwd = dir.path().to_owned();
    Host::new(Limits::default(), move |r| {
        (r.tool == "fixed" && r.args == ["-c", "echo $$ > child; exec sleep 30"]).then(|| Grant {
            directory: cwd.clone(),
            ..grant("/bin/sh")
        })
    })
}

fn started(dir: &tempfile::TempDir) -> rustix::process::Pid {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(pid) = fs::read_to_string(dir.path().join("child"))
            .ok()
            .and_then(|s| s.strip_suffix('\n')?.parse().ok())
            .and_then(rustix::process::Pid::from_raw)
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "child never reported its pid");
        thread::sleep(Duration::from_millis(1));
    }
}

fn assert_reaped(pid: rustix::process::Pid) {
    assert!(matches!(
        rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::NOHANG),
        Err(rustix::io::Errno::CHILD)
    ));
}

#[test]
fn a_cpu_winner_cannot_resume_the_parent_before_the_live_child_is_reaped() {
    let program = program(
        r#"
        fn main() ~> Int {
            let cmd = process.command("fixed", ["-c", "echo $$ > child; exec sleep 30"], []);
            let race = task.Task.race[Q, P, jobs.Outcome, jobs.Sum](
                process.capture(cmd), workers.sum_squares([3u8, 4u8])
            );
            let winner = jobs.execute[Either[jobs.Outcome, jobs.Sum]](race);
            match winner {
                Either.Right { value: jobs.Sum.Value { value: let n } } => n,
                _ => 0,
            }
        }
    "#,
    );
    let dir = tempfile::tempdir().unwrap();
    let host = slow_tool(&dir).with_computation();
    let mut instance = program.instantiate(host).unwrap();
    let Progress::Waiting(wait) = instance.start("run", vec![]).unwrap() else {
        panic!()
    };
    assert_eq!(instance.state_mut().outstanding(), 2);
    // Hold the VM parked until the direct child definitely exists.
    let pid = started(&dir);
    let completed = instance.state_mut().wait(&wait).unwrap();
    let Progress::Waiting(cancel) = instance.resume(&wait, completed).unwrap() else {
        panic!("race bypassed cancellation")
    };
    assert_eq!(instance.state_mut().outstanding(), 1);
    let ack = instance.state_mut().wait(&cancel).unwrap();
    assert_eq!(ack, DataValue::Bool(false));
    assert_reaped(pid);
    assert_eq!(
        instance.resume(&cancel, ack).unwrap(),
        Progress::Returned(DataValue::Int(25.into()))
    );
    assert_eq!(instance.state_mut().outstanding(), 0);
    instance.close().unwrap();
}

#[test]
fn parked_instances_reject_foreign_wakes_and_drop_joins_live_work() {
    let program = program(
        r#"
        fn main() ~> Int {
            value(process.run(process.command("fixed", ["-c", "echo $$ > child; exec sleep 30"], [])))
        }
    "#,
    );
    let dir = tempfile::tempdir().unwrap();
    let mut instance = program.instantiate(slow_tool(&dir)).unwrap();
    let mut other = program
        .instantiate(Host::new(Limits::default(), |_| Some(grant("/bin/true"))))
        .unwrap();
    let Progress::Waiting(first) = instance.start("run", vec![]).unwrap() else {
        panic!()
    };
    let Progress::Waiting(second) = other.start("run", vec![]).unwrap() else {
        panic!()
    };
    assert!(instance.state_mut().try_wait(&second).is_err());
    assert!(instance.resume(&second, DataValue::Int(1.into())).is_err());
    assert!(instance.close().is_err());
    assert!(other.state_mut().try_wait(&first).is_err());
    let answer = other.state_mut().wait(&second).unwrap();
    assert!(other.state_mut().try_wait(&second).is_err());
    assert!(matches!(
        other.resume(&second, answer).unwrap(),
        Progress::Returned(_)
    ));
    other.close().unwrap();

    let pid = started(&dir);
    drop(instance);
    assert_reaped(pid);
}
