//! Structured execution of the ordinary task constructors. The driver is
//! a user value. Its callbacks share the caller's heap and lexical closures.
//! A group resumes only after its children have left their resource scopes.
use super::*;
use num_bigint::BigInt;

enum State {
    Running,
    Waiting {
        ticket: Value,
        node: Value,
    },
    Group {
        children: Vec<usize>,
        remaining: usize,
        node: Value,
    },
    Done(Value),
    Cancelled,
}

struct Fiber {
    parent: Option<usize>,
    state: State,
    // Cleanup and the continuation outside the corresponding bracket.
    scopes: Vec<(Value, Value)>,
}

// Work is a LIFO stack. A suspension leaves both the outstanding call
// and everything that must happen *after* it on the VM's own stack.
// No callback drives the interpreter recursively.
enum Work {
    Run(usize, Value),
    Call(Value, Vec<Value>, After),
    Cancel(usize),
    Release(Value),
}

pub(super) enum After {
    Continue(usize),
    Acquired {
        id: usize,
        node: Value,
        reply: Value,
    },
    Submitted,
    CleanupSubmitted {
        next: Value,
        key: BigInt,
    },
    Poll,
    Completion,
    CleanupCompletion {
        key: BigInt,
        next: Value,
    },
    Cancelled(Value),
    Released,
}

pub(super) struct Executor {
    driver: Value,
    fibers: Vec<Fiber>,
    work: Vec<Work>,
    active: BTreeMap<BigInt, usize>,
    // Validated completions delivered during an uninterruptible release.
    pending: VecDeque<(usize, Value)>,
}

impl Value {
    fn waited(&self) -> Result<Value> {
        if self.tag() != Some("task.Poll.Ready") {
            return Err("driver.wait_any returned without a completion".into());
        }
        self.required("completed")
    }

    fn ticket_id(&self) -> Result<&BigInt> {
        match &**self {
            Data::Ticket { id, .. } => Ok(id),
            _ => Err("expected an executor-issued ticket".into()),
        }
    }
}

impl Machine<'_> {
    // The counter belongs to this instance, not to an individual run.
    // Tickets cannot cross the native ABI or be minted by Spore code.
    fn issue(&mut self, request: Value) -> Value {
        let id = self.next_ticket.clone();
        self.next_ticket += 1;
        Data::Ticket { id, request }.into()
    }

    pub(super) fn run_task(&mut self, driver: Value, root: Value) -> Result<Control> {
        let mut executor = Box::new(Executor {
            driver,
            fibers: vec![],
            work: vec![],
            active: BTreeMap::new(),
            pending: VecDeque::new(),
        });
        executor.start(None, root);
        executor.advance(self)
    }
}

impl Executor {
    fn advance(mut self: Box<Self>, vm: &mut Machine<'_>) -> Result<Control> {
        loop {
            match self.work.pop() {
                Some(Work::Call(function, args, after)) => {
                    vm.stack.push(Frame::Task(self, after));
                    return Ok(Apply(function, args, Convention::default()));
                }
                Some(Work::Run(id, node)) => {
                    if matches!(self.fibers[id].state, State::Running) {
                        self.step(vm, id, node)?;
                    }
                }
                Some(Work::Cancel(id)) => self.cancel(id)?,
                Some(Work::Release(cleanup)) => self.release(vm, cleanup)?,
                None => {
                    if let State::Done(value) = &self.fibers[0].state {
                        return Ok(Return(value.clone()));
                    }
                    if let Some((id, reply)) = self.pending.pop_front() {
                        self.deliver(id, reply)?;
                    } else {
                        self.driver_call("poll", vec![], After::Poll)?;
                    }
                }
            }
        }
    }

    fn driver_call(&mut self, op: &str, args: Vec<Value>, after: After) -> Result<()> {
        self.work
            .push(Work::Call(self.driver.required(op)?, args, after));
        Ok(())
    }

    pub(super) fn returned(
        mut self: Box<Self>,
        vm: &mut Machine<'_>,
        after: After,
        value: Value,
    ) -> Result<Control> {
        match after {
            After::Continue(id) => self.work.push(Work::Run(id, value)),
            After::Acquired { id, node, reply } => {
                self.fibers[id].scopes.push((value, node.required("next")?));
                self.resume(id, node.required("use")?, reply);
            }
            After::Submitted => {}
            After::CleanupSubmitted { next, key } => self.wait_cleanup(key, next)?,
            After::Poll => match value.tag() {
                Some("task.Poll.Ready") => self.complete(value.required("completed")?)?,
                Some("task.Poll.Pending") => {
                    self.driver_call("wait_any", vec![], After::Completion)?
                }
                _ => return Err("invalid poll response".into()),
            },
            After::Completion => self.complete(value.waited()?)?,
            After::CleanupCompletion { key, next } => {
                let value = value.waited()?;
                let ticket = value.required("ticket")?;
                let reply = value.required("reply")?;
                if ticket.ticket_id()? == &key {
                    self.work
                        .push(Work::Call(next, vec![reply], After::Released));
                } else {
                    // Claim it now. A duplicate cannot race with delayed delivery.
                    let id = self.claim(&ticket)?;
                    self.pending.push_back((id, reply));
                    self.wait_cleanup(key, next)?;
                }
            }
            After::Cancelled(node) => match value.tag() {
                Some("task.CancelOutcome.Cancelled") => {}
                Some("task.CancelOutcome.AlreadyCompleted") => {
                    self.cancel_completed(node, value.required("reply")?)?;
                }
                _ => return Err("invalid cancellation response".into()),
            },
            After::Released => self.work.push(Work::Release(value)),
        }
        self.advance(vm)
    }

    fn wait_cleanup(&mut self, key: BigInt, next: Value) -> Result<()> {
        self.driver_call("wait_any", vec![], After::CleanupCompletion { key, next })
    }

    fn resume(&mut self, id: usize, next: Value, result: Value) {
        self.work
            .push(Work::Call(next, vec![result], After::Continue(id)));
    }

    fn start(&mut self, parent: Option<usize>, task: Value) -> usize {
        let id = self.fibers.len();
        self.fibers.push(Fiber {
            parent,
            state: State::Running,
            scopes: vec![],
        });
        self.work.push(Work::Run(id, task));
        id
    }

    fn step(&mut self, vm: &mut Machine<'_>, id: usize, node: Value) -> Result<()> {
        match node.tag() {
            Some("task.Task.Done") => {
                let value = node.required("value")?;
                if let Some((cleanup, next)) = self.fibers[id].scopes.pop() {
                    self.resume(id, next, value);
                    self.work.push(Work::Release(cleanup));
                } else {
                    self.fibers[id].state = State::Done(value.clone());
                    if let Some(parent) = self.fibers[id].parent {
                        self.settle(parent, value)?;
                    }
                }
            }
            Some("task.Task.Suspend" | "task.Task.Bracket") => {
                let field = if node.tag() == Some("task.Task.Bracket") {
                    "acquire"
                } else {
                    "request"
                };
                let ticket = vm.issue(node.required(field)?);
                self.active.insert(ticket.ticket_id()?.clone(), id);
                self.fibers[id].state = State::Waiting {
                    ticket: ticket.clone(),
                    node,
                };
                self.driver_call("submit", vec![ticket], After::Submitted)?;
            }
            Some("task.Task.Race" | "task.Task.All") => {
                let tasks = if node.tag() == Some("task.Task.Race") {
                    vec![node.required("left")?, node.required("right")?]
                } else {
                    node.required("items")?.items()?
                };
                // Left first, including its synchronous continuations. A
                // finished left branch cancels a still-unstarted right one.
                let mut children: Vec<_> = tasks
                    .into_iter()
                    .rev()
                    .map(|t| self.start(Some(id), t))
                    .collect();
                children.reverse();
                let remaining = children.len();
                self.fibers[id].state = State::Group {
                    children,
                    remaining,
                    node,
                };
                if remaining == 0 {
                    self.settle(id, Value::unit())?;
                }
            }
            _ => return Err("invalid task constructor".into()),
        }
        Ok(())
    }

    fn settle(&mut self, id: usize, winner: Value) -> Result<()> {
        let State::Group {
            remaining, node, ..
        } = &mut self.fibers[id].state
        else {
            return Err("task has no active group".into());
        };
        let all = node.tag() == Some("task.Task.All");
        if all && *remaining > 1 {
            *remaining -= 1;
            return Ok(());
        }
        let State::Group { children, node, .. } =
            std::mem::replace(&mut self.fibers[id].state, State::Running)
        else {
            unreachable!()
        };
        let next = node.required("next")?;
        if all {
            let mut values = Vec::with_capacity(children.len());
            for i in children {
                let State::Done(v) = std::mem::replace(&mut self.fibers[i].state, State::Cancelled)
                else {
                    unreachable!()
                };
                values.push(v);
            }
            let ty = node
                .required("Item")?
                .reflect()
                .ok_or("missing item type")?;
            self.resume(id, next, Value::list(ty, values.into_iter()));
        } else {
            // The continuation sits below every cancellation and release.
            self.resume(id, next, winner);
            self.cancel_children(children);
        }
        Ok(())
    }

    fn claim(&mut self, ticket: &Value) -> Result<usize> {
        self.active
            .remove(ticket.ticket_id()?)
            .ok_or("driver returned a stale, foreign or repeated ticket".into())
    }

    fn complete(&mut self, completed: Value) -> Result<()> {
        let id = self.claim(&completed.required("ticket")?)?;
        self.deliver(id, completed.required("reply")?)
    }

    fn deliver(&mut self, id: usize, reply: Value) -> Result<()> {
        let State::Waiting { node, .. } =
            std::mem::replace(&mut self.fibers[id].state, State::Running)
        else {
            return Err("driver repeated a completion".into());
        };
        if node.tag() == Some("task.Task.Bracket") {
            self.work.push(Work::Call(
                node.required("release")?,
                vec![reply.clone()],
                After::Acquired { id, node, reply },
            ));
        } else {
            self.resume(id, node.required("next")?, reply);
        }
        Ok(())
    }

    fn release(&mut self, vm: &mut Machine<'_>, cleanup: Value) -> Result<()> {
        match cleanup.tag() {
            Some("task.Cleanup.Step") => {
                let ticket = vm.issue(cleanup.required("request")?);
                let key = ticket.ticket_id()?.clone();
                self.driver_call(
                    "submit_cleanup",
                    vec![ticket],
                    After::CleanupSubmitted {
                        next: cleanup.required("next")?,
                        key,
                    },
                )
            }
            Some("task.Cleanup.Done") => Ok(()),
            _ => Err("invalid cleanup".into()),
        }
    }

    fn cancel_children(&mut self, children: Vec<usize>) {
        self.work
            .extend(children.into_iter().rev().map(Work::Cancel));
    }

    fn cancel_completed(&mut self, node: Value, reply: Value) -> Result<()> {
        if node.tag() == Some("task.Task.Bracket") {
            self.work.push(Work::Call(
                node.required("release")?,
                vec![reply],
                After::Released,
            ));
        }
        Ok(())
    }

    fn cancel(&mut self, i: usize) -> Result<()> {
        // Older scopes go on the bottom. First cancel an in-flight
        // operation or unwind children, then release scopes inside out.
        self.work.extend(
            self.fibers[i]
                .scopes
                .drain(..)
                .map(|(cleanup, _)| Work::Release(cleanup)),
        );
        match std::mem::replace(&mut self.fibers[i].state, State::Cancelled) {
            State::Waiting { ticket, node } => {
                if let Some(k) = self.pending.iter().position(|(n, _)| *n == i) {
                    let (_, reply) = self.pending.remove(k).unwrap();
                    self.cancel_completed(node, reply)?;
                } else {
                    self.claim(&ticket)?;
                    self.driver_call("cancel", vec![ticket], After::Cancelled(node))?;
                }
            }
            State::Group { children, .. } => self.cancel_children(children),
            _ => {}
        }
        Ok(())
    }
}
