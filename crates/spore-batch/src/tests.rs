use super::*;
use std::{os::unix::process::ExitStatusExt, time::Instant};

fn command(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    command
}

fn capture(script: &str, input: &[u8], limits: Limits) -> capture::Finished {
    let deadline = Instant::now() + Duration::from_secs(15);
    let result = capture::run(command(script), input, limits, || {
        Instant::now() >= deadline
    });
    let Some(Outcome::Finished(value)) = result.unwrap() else {
        panic!("child stalled or failed to start")
    };
    value
}

#[test]
fn concurrent_pipe_traffic_keeps_only_the_requested_prefixes() {
    // Fill both output pipes before the child reads a byte of stdin.
    let script = r#"
        printf '\000\377a' >&2
        dd if=/dev/zero bs=65536 count=16 1>&2 2>/dev/null || exit 20
        printf '\377\000b'
        dd if=/dev/zero bs=65536 count=16 2>/dev/null || exit 21
        cat >/dev/null || exit 22
        exit 7"#;
    let reply = capture(
        script,
        &vec![0x81; 1024 * 1024],
        Limits {
            stdout: 2,
            stderr: 3,
            ..Limits::default()
        },
    );
    assert_eq!(reply.status.code(), Some(7));
    assert!(reply.written);
    assert_eq!(reply.stdout.bytes, [255, 0]);
    assert_eq!(reply.stderr.bytes, [0, 255, 97]);
    assert!(reply.stdout.truncated && reply.stderr.truncated);
    assert!(reply.stdout.eof && reply.stderr.eof);
}

#[test]
fn concurrent_siblings_do_not_delay_eof_until_they_exit() {
    use std::sync::{
        Barrier,
        atomic::{AtomicBool, Ordering},
    };

    const SIBLINGS: usize = 3;
    let start = Barrier::new(SIBLINGS + 1);
    let done = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(5);
    let cancelled = || done.load(Ordering::Relaxed) || Instant::now() >= deadline;
    std::thread::scope(|scope| {
        for _ in 0..SIBLINGS {
            scope.spawn(|| {
                let mut slow = Command::new("/bin/sleep");
                slow.arg("30");
                start.wait();
                let result = capture::run(slow, &[], Limits::default(), cancelled);
                assert!(result.unwrap().is_none());
            });
        }
        let quick = command("printf out; printf err >&2; exit 7");
        start.wait();
        let result = capture::run(quick, &[], Limits::default(), cancelled);
        done.store(true, Ordering::Relaxed);
        let Some(Outcome::Finished(reply)) = result.unwrap() else {
            panic!("the short job must complete before cancelling its siblings")
        };
        assert_eq!(reply.status.code(), Some(7));
        assert_eq!(reply.stdout.bytes, b"out");
        assert_eq!(reply.stderr.bytes, b"err");
        assert!(reply.stdout.eof && reply.stderr.eof, "{reply:?}");
        assert!(!reply.stdout.truncated && !reply.stderr.truncated);
    });
}

#[test]
fn a_full_buffer_is_not_truncated_until_an_extra_byte_arrives() {
    let limits = Limits {
        stdout: 0,
        stderr: 2,
        ..Limits::default()
    };
    let reply = capture("printf ab >&2", &[], limits);
    assert!(reply.stdout.bytes.is_empty() && reply.stdout.eof && !reply.stdout.truncated);
    assert_eq!(reply.stderr.bytes, b"ab");
    assert!(reply.stderr.eof && !reply.stderr.truncated);
    let reply = capture("printf x", &[], limits);
    assert!(reply.stdout.bytes.is_empty() && reply.stdout.truncated && reply.stdout.eof);
}

#[test]
fn broken_input_and_signal_are_independent_of_output() {
    let reply = capture(
        "exec 0<&-; printf z; kill -TERM $$",
        &vec![1; 1024 * 1024],
        Limits::default(),
    );
    assert!(!reply.written);
    assert_eq!(reply.status.signal(), Some(15));
    assert_eq!(reply.code(), Ok(-15));
    assert_eq!(reply.stdout.bytes, b"z");
    assert!(reply.stdout.eof);
}

#[test]
fn only_the_exact_argv_directory_and_environment_reach_the_child() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"printf '%s' "$1;$APP;${HOME-unset}"; printf y > sentinel"#;
    let grant = Grant {
        program: "/bin/sh".into(),
        directory: dir.path().to_owned(),
        environment: [("APP".into(), "test".into())].into(),
    };
    let command = grant
        .command(vec![
            "-c".into(),
            script.into(),
            "tool".into(),
            "a b *.sp $HOME".into(),
        ])
        .unwrap();
    let result = capture::run(command, &[], Limits::default(), || false);
    let Some(Outcome::Finished(value)) = result.unwrap() else {
        panic!()
    };
    assert_eq!(value.stdout.bytes, b"a b *.sp $HOME;test;unset");
    assert_eq!(std::fs::read(dir.path().join("sentinel")).unwrap(), b"y");
    let relative = Grant {
        program: "sh".into(),
        directory: dir.path().to_owned(),
        environment: Default::default(),
    };
    assert!(relative.command(vec![]).is_none());
}

#[test]
fn cancellation_after_commit_delivers_the_original_result_once() {
    let mut host = Host::default().with_computation();
    let job = worker::Job::SumSquares(vec![0, 255, 1]);
    let key = host.submit(Some(job)).unwrap();
    let done = host.events.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(key, done);
    host.active[&key].cancel();
    host.collect(key).unwrap();
    assert_eq!(
        host.select(Selection::Cancel(key)).unwrap(),
        Poll::Ready(DataValue::Bool(true))
    );
    assert!(matches!(host.selected.take(), Some(Outcome::Sum(65026))));
    assert!(host.select(Selection::Any).is_err());
    assert_eq!(host.outstanding(), 0);
}
