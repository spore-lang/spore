//! One worker owns the direct child and all three parent pipe ends.
//! Bound work per pass so a hot output cannot starve input or cancellation.
use crate::{Limits, Outcome};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
};
use std::{
    io::{self, ErrorKind, Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::process::ExitStatusExt,
    },
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

const CHUNK: usize = 16 * 1024;
const RECHECK: Duration = Duration::from_millis(10);

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Output {
    pub bytes: Vec<u8>,
    pub truncated: bool,
    pub eof: bool,
}

impl Output {
    fn read(&mut self, pipe: &mut Option<impl Read>, limit: usize) {
        let Some(reader) = pipe else { return };
        let mut buffer = [0; CHUNK];
        match reader.read(&mut buffer) {
            Ok(0) => {
                self.eof = true;
                *pipe = None;
            }
            Ok(n) => {
                let retained = (limit - self.bytes.len()).min(n);
                self.bytes.extend_from_slice(&buffer[..retained]);
                self.truncated |= retained < n;
            }
            Err(e) if retry(&e) => {}
            Err(_) => *pipe = None,
        }
    }
}

fn retry(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

#[derive(Debug)]
pub(crate) struct Finished {
    pub status: ExitStatus,
    pub written: bool,
    pub stdout: Output,
    pub stderr: Output,
}

impl Finished {
    // The private batch ABI uses nonnegative exit codes and negative signals.
    pub fn code(&self) -> Result<i32, String> {
        self.status
            .code()
            .or_else(|| self.status.signal().map(|s| -s))
            .ok_or_else(|| "unexpected child wait status".into())
    }
}

fn nonblocking(fd: &impl AsFd) -> io::Result<()> {
    fcntl_setfl(fd, fcntl_getfl(fd)? | OFlags::NONBLOCK)?;
    Ok(())
}

// Exit readiness is a wakeup, not a substitute for reaping. If the kernel
// lacks the facility (or the child already exited), keep the bounded recheck.
#[cfg(target_os = "linux")]
fn exit_event(child: &Child) -> io::Result<OwnedFd> {
    use rustix::process::{Pid, PidfdFlags, pidfd_open};
    Ok(pidfd_open(Pid::from_child(child), PidfdFlags::empty())?)
}

#[cfg(target_os = "macos")]
fn exit_event(child: &Child) -> io::Result<OwnedFd> {
    use nix::sys::event::{EvFlags, EventFilter, FilterFlag, KEvent, Kqueue};
    use rustix::io::{FdFlags, fcntl_setfd};
    let queue = Kqueue::new()?;
    fcntl_setfd(&queue, FdFlags::CLOEXEC)?;
    let exit = KEvent::new(
        child.id() as usize,
        EventFilter::EVFILT_PROC,
        EvFlags::EV_ADD | EvFlags::EV_ONESHOT,
        FilterFlag::NOTE_EXIT,
        0,
        0,
    );
    queue.kevent(&[exit], &mut [], None)?;
    Ok(queue.into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn exit_event(_: &Child) -> io::Result<OwnedFd> {
    Err(ErrorKind::Unsupported.into())
}

struct OwnedChild(Child);

impl OwnedChild {
    fn stop(&mut self) -> io::Result<()> {
        if self.0.try_wait()?.is_none() {
            // Exit can win the race with kill. Only wait confirms reaping.
            let _ = self.0.kill();
            self.0.wait()?;
        }
        Ok(())
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub(crate) fn run(
    mut command: Command,
    input: &[u8],
    limits: Limits,
    cancelled: impl Fn() -> bool,
) -> io::Result<Option<Outcome>> {
    let child = {
        // On macOS std sets CLOEXEC after pipe(). A concurrent spawn can
        // otherwise retain a sibling's writer and delay EOF until it exits.
        #[cfg(target_os = "macos")]
        static SPAWN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        #[cfg(target_os = "macos")]
        let _guard = SPAWN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cancelled() {
            return Ok(None);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    };
    let Ok(child) = child else {
        return Ok(Some(Outcome::StartFailed));
    };
    let mut owner = OwnedChild(child);
    let out = owner.0.stdout.take().expect("piped stdout");
    let err = owner.0.stderr.take().expect("piped stderr");
    pump(owner, input, out, err, limits, cancelled)
}

fn pump(
    mut owner: OwnedChild,
    mut input: &[u8],
    output: impl AsFd + Read,
    errors: impl AsFd + Read,
    limits: Limits,
    cancelled: impl Fn() -> bool,
) -> io::Result<Option<Outcome>> {
    let child = &mut owner.0;
    let mut writer = child.stdin.take();
    nonblocking(writer.as_ref().expect("piped stdin"))?;
    nonblocking(&output)?;
    nonblocking(&errors)?;
    let mut out = Some(output);
    let mut err = Some(errors);
    let mut stdout = Output::default();
    let mut stderr = Output::default();
    let mut exited: Option<(ExitStatus, Instant)> = None;
    let mut exit = exit_event(child).ok();

    loop {
        if cancelled() {
            owner.stop()?;
            return Ok(None);
        }
        if exited.is_none()
            && let Some(status) = child.try_wait()?
        {
            exit = None;
            exited = Some((status, Instant::now()));
        }
        if input.is_empty() || exited.is_some() {
            writer = None;
        }
        if let Some(w) = &mut writer {
            match w.write(&input[..input.len().min(CHUNK)]) {
                Ok(0) => writer = None,
                Ok(n) => {
                    input = &input[n..];
                    if input.is_empty() {
                        writer = None;
                    }
                }
                Err(e) if retry(&e) => {}
                Err(_) => writer = None,
            }
        }
        stdout.read(&mut out, limits.stdout);
        stderr.read(&mut err, limits.stderr);
        let mut timeout = RECHECK;
        if let Some((status, at)) = exited {
            // Descendants can retain a writer. Preserve the observed prefix
            // and leave eof=false for every unfinished pipe.
            timeout = timeout.min(limits.drain.saturating_sub(at.elapsed()));
            if (out.is_none() && err.is_none()) || timeout.is_zero() {
                return Ok(Some(Outcome::Finished(Finished {
                    status,
                    written: input.is_empty(),
                    stdout,
                    stderr,
                })));
            }
        }

        let mut fds = Vec::with_capacity(4);
        if let Some(fd) = &exit {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        if let Some(w) = &writer {
            fds.push(PollFd::new(w, PollFlags::OUT));
        }
        if let Some(r) = &out {
            fds.push(PollFd::new(r, PollFlags::IN));
        }
        if let Some(r) = &err {
            fds.push(PollFd::new(r, PollFlags::IN));
        }
        let wait = Timespec::try_from(timeout).expect("bounded poll interval");
        if let Err(e) = poll(&mut fds, Some(&wait))
            && e != rustix::io::Errno::INTR
        {
            return Err(e.into());
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn direct_exit_wakes_poll_without_any_pipe_traffic() {
    let child = Command::new("/bin/sh")
        .args(["-c", "read line; exit 23"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut owner = OwnedChild(child);
    let event = match exit_event(&owner.0) {
        Ok(fd) => fd,
        // Older kernels and seccomp profiles can deny pidfd_open.
        #[cfg(target_os = "linux")]
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::Unsupported | ErrorKind::PermissionDenied
            ) =>
        {
            return;
        }
        Err(e) => panic!("cannot watch child exit: {e}"),
    };
    let mut fds = [PollFd::new(&event, PollFlags::IN)];
    assert_eq!(poll(&mut fds, Some(&Timespec::default())).unwrap(), 0);
    drop(owner.0.stdin.take());
    let deadline = Timespec::try_from(Duration::from_secs(5)).unwrap();
    assert_eq!(poll(&mut fds, Some(&deadline)).unwrap(), 1);
    assert!(fds[0].revents().contains(PollFlags::IN));
    assert_eq!(owner.0.wait().unwrap().code(), Some(23));
}

#[test]
fn a_retained_writer_is_incomplete_even_without_truncation() {
    // Hold a second writer here to model a descendant without orphaning
    // a process or racing a sleep against a time limit.
    let (read, retained) = io::pipe().unwrap();
    let child = Command::new("/bin/sh")
        .args(["-c", "printf x; exit 3"])
        .stdin(Stdio::piped())
        .stdout(retained.try_clone().unwrap())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // A parallel fork can temporarily inherit a pipe writer until exec.
    // With zero drain time the control stream needs unconditional EOF.
    let err = std::fs::File::open("/dev/null").unwrap();
    let limits = Limits {
        drain: Duration::ZERO,
        ..Limits::default()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let response = pump(OwnedChild(child), &[], read, err, limits, || {
        Instant::now() >= deadline
    });
    drop(retained);
    let Some(Outcome::Finished(reply)) = response.unwrap() else {
        panic!()
    };
    assert_eq!(reply.code(), Ok(3));
    assert_eq!(reply.stdout.bytes, b"x");
    assert!(!reply.stdout.eof && !reply.stdout.truncated && reply.stderr.eof);
}
