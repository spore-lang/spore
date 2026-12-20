use crate::{Key, Limits, Outcome, capture};
use std::{
    io,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::Sender,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(crate) enum Job {
    Capture(Command, Vec<u8>),
    SumSquares(Vec<u8>),
    Delay(Duration),
}

impl Job {
    fn run(self, limits: Limits, stop: impl Fn() -> bool) -> io::Result<Option<Outcome>> {
        match self {
            Self::Capture(command, bytes) => capture::run(command, &bytes, limits, stop),
            Self::Delay(duration) => {
                let start = Instant::now();
                while !stop() {
                    let remaining = duration.saturating_sub(start.elapsed());
                    if remaining.is_zero() {
                        return Ok(Some(Outcome::Elapsed));
                    }
                    thread::park_timeout(remaining);
                }
                Ok(None)
            }
            Self::SumSquares(bytes) => {
                let mut total = 0u128;
                for chunk in bytes.chunks(4096) {
                    if stop() {
                        return Ok(None);
                    }
                    total += chunk.iter().map(|&n| u128::from(n).pow(2)).sum::<u128>();
                }
                Ok(Some(Outcome::Sum(total)))
            }
        }
    }
}

// Only one of cancel and commit can win. Neither publishes a result to
// Spore. The host joins the worker first, including on the losing path.
const RUNNING: u8 = 0;
const CANCEL: u8 = 1;
const COMMITTED: u8 = 2;

struct Notify(Key, Sender<Key>);
impl Drop for Notify {
    fn drop(&mut self) {
        let _ = self.1.send(self.0);
    }
}

pub(crate) struct Worker {
    state: Arc<AtomicU8>,
    handle: JoinHandle<io::Result<Option<Outcome>>>,
}

impl Worker {
    pub fn start(key: Key, tx: Sender<Key>, job: Job, limits: Limits) -> io::Result<Self> {
        let state = Arc::new(AtomicU8::new(RUNNING));
        let flag = state.clone();
        let handle = thread::Builder::new().spawn(move || {
            let _notify = Notify(key, tx);
            let result = job.run(limits, || flag.load(Ordering::Acquire) == CANCEL)?;
            if flag
                .compare_exchange(RUNNING, COMMITTED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                Ok(result)
            } else {
                Ok(None)
            }
        })?;
        Ok(Self { state, handle })
    }

    pub fn cancel(&self) {
        let _ = self
            .state
            .compare_exchange(RUNNING, CANCEL, Ordering::AcqRel, Ordering::Acquire);
        self.handle.thread().unpark();
    }

    pub fn join(self) -> Result<Option<Outcome>, String> {
        self.handle
            .join()
            .map_err(|_| "batch worker panicked")?
            .map_err(|e| e.to_string())
    }
}

#[test]
fn cancelling_a_timer_wakes_and_joins_the_waiter() {
    let (tx, rx) = std::sync::mpsc::channel();
    let timer = Worker::start(
        7,
        tx,
        Job::Delay(Duration::from_secs(60)),
        Limits::default(),
    )
    .unwrap();
    timer.cancel();
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), 7);
    assert!(timer.join().unwrap().is_none());
}

#[test]
fn an_interrupted_sum_never_returns_a_partial_value() {
    let calls = std::cell::Cell::new(0);
    let job = Job::SumSquares(vec![255; 32768]);
    let result = job.run(Limits::default(), || {
        calls.set(calls.get() + 1);
        calls.get() == 2
    });
    assert!(result.unwrap().is_none());
    assert_eq!(calls.get(), 2);
}
