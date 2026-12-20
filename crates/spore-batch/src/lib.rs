//! Instance-local Unix jobs shared by batch-v1 and basic-cli.
//!
//! The embedding program supplies a trusted platform root and creates each
//! instance with its own authorization policy. No command is authorized by
//! the application manifest, a task ticket, or a preceding successful call.
#![cfg(unix)]
#![forbid(unsafe_code)]

mod bindings;
mod capture;
pub mod cli;
mod worker;

#[cfg(test)]
mod tests;

use sporec_driver::platform::{Checked, DataValue, Origin, Program, Wake};
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    task::Poll,
    time::Duration,
};
use worker::Worker;

/// Defaults are choices of this provider. Each pipe has its own retention cap.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub workers: usize,
    pub stdout: usize,
    pub stderr: usize,
    /// Maximum additional drain time after observing direct-child exit.
    pub drain: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            workers: 4,
            stdout: 64 * 1024,
            stderr: 64 * 1024,
            drain: Duration::from_millis(100),
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub tool: String,
    pub args: Vec<String>,
    pub input: Vec<u8>,
}

/// A grant is for the exact argument vector and input just inspected.
/// Both paths must be absolute. Only the listed environment is inherited.
pub struct Grant {
    pub program: PathBuf,
    pub directory: PathBuf,
    pub environment: BTreeMap<OsString, OsString>,
}

impl Grant {
    fn command(self, args: Vec<String>) -> Option<Command> {
        if !self.program.is_absolute() || !self.directory.is_absolute() {
            return None;
        }
        let mut cmd = Command::new(self.program);
        cmd.args(args)
            .current_dir(self.directory)
            .env_clear()
            .envs(self.environment);
        Some(cmd)
    }
}

#[derive(Debug)]
enum Outcome {
    Denied,
    Unavailable,
    StartFailed,
    Finished(capture::Finished),
    Sum(u128),
    Elapsed,
}

type Key = u64;
type Policy = dyn Fn(&Request) -> Option<Grant>;
type Report = dyn FnMut(i32, Vec<u8>, Vec<u8>) -> Result<(), String>;

#[derive(Clone, Copy)]
enum Selection {
    Any,
    Cancel(Key),
}

pub struct Host {
    policy: Box<Policy>,
    cli: cli::Io,
    commands: VecDeque<Vec<String>>,
    report: Option<Box<Report>>,
    compute: bool,
    limits: Limits,
    next: Key,
    active: BTreeMap<Key, Worker>,
    ready: VecDeque<(Key, Option<Outcome>)>,
    notify: mpsc::Sender<Key>,
    events: mpsc::Receiver<Key>,
    suspended: Option<(Wake, Selection)>,
    selected: Option<Outcome>,
}

impl Default for Host {
    fn default() -> Self {
        Self::new(Limits::default(), |_| None)
    }
}

impl Host {
    /// The policy is called synchronously at submission. It must not block.
    pub fn new(limits: Limits, policy: impl Fn(&Request) -> Option<Grant> + 'static) -> Self {
        let (notify, events) = mpsc::channel();
        Self {
            policy: Box::new(policy),
            cli: cli::Io::default(),
            commands: VecDeque::new(),
            report: None,
            compute: false,
            limits,
            next: 0,
            active: BTreeMap::new(),
            ready: VecDeque::new(),
            notify,
            events,
            suspended: None,
            selected: None,
        }
    }

    /// Supply command data and a report sink. Neither grants permission to run anything.
    pub fn with_batch(
        mut self,
        commands: Vec<Vec<String>>,
        report: impl FnMut(i32, Vec<u8>, Vec<u8>) -> Result<(), String> + 'static,
    ) -> Result<Self, String> {
        if commands.iter().any(Vec::is_empty) {
            return Err("empty argument vector is reserved for end of batch".into());
        }
        self.commands = commands.into();
        self.report = Some(Box::new(report));
        Ok(self)
    }

    /// Opt in to this platform's fixed, data-only CPU service.
    pub fn with_computation(mut self) -> Self {
        self.compute = true;
        self
    }

    fn capture(&mut self, request: Request) -> Result<Key, String> {
        let grant = (self.policy)(&request).and_then(|g| g.command(request.args));
        self.submit(grant.map(|cmd| worker::Job::Capture(cmd, request.input)))
    }

    fn submit(&mut self, job: Option<worker::Job>) -> Result<Key, String> {
        self.next = self.next.checked_add(1).ok_or("job identity exhausted")?;
        let key = self.next;
        let Some(job) = job else {
            self.ready.push_back((key, Some(Outcome::Denied)));
            return Ok(key);
        };
        // Overload has a typed answer. Cancellation and draining never have
        // to obtain one of the worker slots they are trying to release.
        if self.active.len() < self.limits.workers
            && let Ok(worker) = Worker::start(key, self.notify.clone(), job, self.limits)
        {
            self.active.insert(key, worker);
        } else {
            self.ready.push_back((key, Some(Outcome::Unavailable)));
        }
        Ok(key)
    }

    fn collect(&mut self, key: Key) -> Result<(), String> {
        let worker = self
            .active
            .remove(&key)
            .ok_or("foreign worker completion")?;
        self.ready.push_back((key, worker.join()?));
        Ok(())
    }

    fn select(&mut self, selection: Selection) -> Result<Poll<DataValue>, String> {
        if self.selected.is_some() {
            return Err("unconsumed job reply".into());
        }
        let index = match selection {
            Selection::Any => (!self.ready.is_empty()).then_some(0),
            Selection::Cancel(key) => self.ready.iter().position(|(k, _)| key == *k),
        };
        let Some(index) = index else {
            if self.active.is_empty() {
                return Err("no job can satisfy this wait".into());
            }
            return Ok(Poll::Pending);
        };
        let (key, reply) = self.ready.remove(index).expect("position in ready queue");
        self.selected = reply;
        Ok(Poll::Ready(match selection {
            Selection::Any if self.selected.is_some() => DataValue::Int(key.into()),
            Selection::Any => return Err("unsolicited cancellation".into()),
            Selection::Cancel(_) => DataValue::Bool(self.selected.is_some()),
        }))
    }

    fn begin(&mut self, wake: Wake, selection: Selection) -> Result<Poll<DataValue>, String> {
        if self.suspended.is_some() {
            return Err("overlapping waits on one instance".into());
        }
        if let Selection::Cancel(key) = selection {
            if let Some(worker) = self.active.get(&key) {
                worker.cancel();
            } else if !self.ready.iter().any(|(k, _)| *k == key) {
                return Err("unknown job to cancel".into());
            }
        }
        let poll = self.select(selection)?;
        if poll.is_pending() {
            self.suspended = Some((wake, selection));
        }
        Ok(poll)
    }

    /// Poll one parked import. Other completed jobs retain their own keys.
    pub fn try_wait(&mut self, wake: &Wake) -> Result<Poll<DataValue>, String> {
        let Some((expected, selection)) = &self.suspended else {
            return Err("instance has no suspended wait".into());
        };
        if expected != wake {
            return Err("wake belongs to another wait".into());
        }
        let selection = *selection;
        while let Ok(key) = self.events.try_recv() {
            self.collect(key)?;
        }
        let answer = self.select(selection)?;
        if answer.is_ready() {
            self.suspended = None;
        }
        Ok(answer)
    }

    /// Blocking adapter for Instance::run, using the same resumption path.
    pub fn wait(&mut self, wake: &Wake) -> Result<DataValue, String> {
        loop {
            if let Poll::Ready(reply) = self.try_wait(wake)? {
                return Ok(reply);
            }
            let key = self.events.recv().map_err(|e| e.to_string())?;
            self.collect(key)?;
        }
    }

    /// Includes finished replies that have not yet been consumed.
    pub fn outstanding(&self) -> usize {
        self.active.len() + self.ready.len() + usize::from(self.selected.is_some())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        for worker in self.active.values() {
            worker.cancel();
        }
        for (_, worker) in std::mem::take(&mut self.active) {
            let _ = worker.join();
        }
    }
}

/// Only the embedding program chooses the platform implementation.
pub fn link(app: &Path, platform: &Path) -> Result<Program<Host>, String> {
    let provider = Origin {
        root: platform.canonicalize().map_err(|e| e.to_string())?,
        package: "batch".into(),
        version: "0.0.1-alpha.1".into(),
        module: "native".into(),
        target: "batch-v1".into(),
    };
    Checked::load(app)
        .map_err(|e| e.to_string())?
        .link(&provider, bindings::operations()?)
        .map_err(|e| e.to_string())
}
