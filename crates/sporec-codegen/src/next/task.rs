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
    Submitted {
        id: usize,
        node: Value,
        request: Value,
    },
    CleanupSubmitted {
        next: Value,
        request: Value,
    },
    Poll,
    Completion,
    CleanupCompletion {
        ticket: Value,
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
    pending: VecDeque<(BigInt, Value)>,
}

impl Value {
    fn required(&self, name: &str) -> Result<Value> {
        self.field(name)
            .ok_or_else(|| format!("missing {name} in {:?}", self.tag()))
    }

    fn ticket_id(&self) -> Result<BigInt> {
        native::integer(&self.required("id")?)
    }

    pub(super) fn items(&self) -> Result<Vec<Value>> {
        let mut items = vec![];
        let mut current = self.clone();
        while current.tag() == Some("builtin.List.Item") {
            items.push(current.required("value")?);
            current = current.required("rest")?;
        }
        if current.tag() != Some("builtin.List.Empty") {
            return Err("expected a list of tasks".into());
        }
        Ok(items)
    }

    pub(super) fn list(ty: T, values: Vec<Value>) -> Value {
        let tag = |n| Nominal(format!("builtin.List.{n}"), vec![ty.clone()]).into();
        values
            .into_iter()
            .rev()
            .fold(Self::record(tag("Empty"), vec![]), |rest, v| {
                Self::record(
                    tag("Item"),
                    vec![("value".into(), v), ("rest".into(), rest)],
                )
            })
    }
}

impl Machine<'_> {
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
                        self.step(id, node)?;
                    }
                }
                Some(Work::Cancel(id)) => self.cancel(id)?,
                Some(Work::Release(cleanup)) => self.release(cleanup)?,
                None => {
                    if let State::Done(value) = &self.fibers[0].state {
                        return Ok(Return(value.clone()));
                    }
                    if let Some((id, reply)) = self.pending.pop_front() {
                        self.deliver(&id, reply)?;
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
            After::Submitted { id, node, request } => {
                let key = self.check_submission(&request, &value)?;
                self.active.insert(key, id);
                self.fibers[id].state = State::Waiting {
                    ticket: value,
                    node,
                };
            }
            After::CleanupSubmitted { next, request } => {
                self.check_submission(&request, &value)?;
                self.wait_cleanup(value, next)?;
            }
            After::Poll => match value.tag() {
                Some("task.Poll.Ready") => self.complete(value.required("completed")?)?,
                Some("task.Poll.Pending") => {
                    self.driver_call("wait_any", vec![], After::Completion)?
                }
                _ => return Err("invalid poll response".into()),
            },
            After::Completion => self.complete(value)?,
            After::CleanupCompletion { ticket, next } => {
                let (id, reply) = self.receive(value, Some(&ticket))?;
                if id == ticket.ticket_id()? {
                    self.work
                        .push(Work::Call(next, vec![reply], After::Released));
                } else {
                    self.pending.push_back((id, reply));
                    self.wait_cleanup(ticket, next)?;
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

    fn wait_cleanup(&mut self, ticket: Value, next: Value) -> Result<()> {
        self.driver_call(
            "wait_any",
            vec![],
            After::CleanupCompletion { ticket, next },
        )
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

    fn step(&mut self, id: usize, node: Value) -> Result<()> {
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
                let request = node.required(field)?;
                self.driver_call(
                    "submit",
                    vec![request.clone()],
                    After::Submitted { id, node, request },
                )?;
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
            self.resume(id, next, Value::list(ty, values));
        } else {
            // The continuation sits below every cancellation and release.
            self.resume(id, next, winner);
            self.cancel_children(children);
        }
        Ok(())
    }

    fn check_submission(&self, request: &Value, ticket: &Value) -> Result<BigInt> {
        if !request.same_request(&ticket.required("request")?) {
            return Err("driver returned a ticket for another request".into());
        }
        let id = ticket.ticket_id()?;
        if self.active.contains_key(&id) {
            return Err("driver reused a live ticket".into());
        }
        Ok(id)
    }

    // The type of a reply only refers to the *returned* ticket. Validate
    // its request against the submitted one before buffering or resuming.
    fn receive(&self, completed: Value, cleanup: Option<&Value>) -> Result<(BigInt, Value)> {
        let ticket = completed.required("ticket")?;
        let id = ticket.ticket_id()?;
        let expected = if let Some(i) = self.active.get(&id) {
            let State::Waiting { ticket, .. } = &self.fibers[*i].state else {
                return Err("driver repeated a completion".into());
            };
            if self.pending.iter().any(|(k, _)| *k == id) {
                return Err("invalid completion during cleanup".into());
            }
            ticket
        } else if let Some(ticket) = cleanup {
            if ticket.ticket_id()? != id {
                return Err("invalid completion during cleanup".into());
            }
            ticket
        } else {
            return Err("driver completed an unknown ticket".into());
        };
        if !expected
            .required("request")?
            .same_request(&ticket.required("request")?)
        {
            return Err("driver completed a different request with the same ticket id".into());
        }
        Ok((id, completed.required("reply")?))
    }

    fn complete(&mut self, completed: Value) -> Result<()> {
        let (ticket, value) = self.receive(completed, None)?;
        self.deliver(&ticket, value)
    }

    fn deliver(&mut self, ticket: &BigInt, reply: Value) -> Result<()> {
        let id = self
            .active
            .remove(ticket)
            .ok_or("driver completed an unknown ticket")?;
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

    fn release(&mut self, cleanup: Value) -> Result<()> {
        match cleanup.tag() {
            Some("task.Cleanup.Step") => {
                let request = cleanup.required("request")?;
                self.driver_call(
                    "submit_cleanup",
                    vec![request.clone()],
                    After::CleanupSubmitted {
                        next: cleanup.required("next")?,
                        request,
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
                let id = ticket.ticket_id()?;
                self.active.remove(&id);
                if let Some(k) = self.pending.iter().position(|(n, _)| *n == id) {
                    let (_, reply) = self.pending.remove(k).unwrap();
                    self.cancel_completed(node, reply)?;
                } else {
                    self.driver_call("cancel", vec![ticket], After::Cancelled(node))?;
                }
            }
            State::Group { children, .. } => self.cancel_children(children),
            _ => {}
        }
        Ok(())
    }
}
