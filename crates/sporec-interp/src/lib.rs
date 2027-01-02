//! Stack machine for the checked next-edition core. Every run owns its
//! mutable cells. A closure captures values, including stable cell indices.
#[cfg(unix)]
mod file_read;
mod native;
mod output;
pub mod platform;
mod scc;
mod task;
mod values;

use Control::{Apply, Eval, Return};
use spore_rt::{
    Result,
    aot::Script,
    buffer::{ByteBuffer, ByteList},
    task::{After, Executor, TaskValue},
};
use sporec_exec::{
    Convention, Host, accelerated, coordinates, entry_name, executable_layout, script_entry,
};
use sporec_typeck::Layout;
use sporec_typeck::core::{Alternatives, Form::*, Image, Pat, Slot, Subst, T};
use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};
use values::{Bindings, Data, Value};

#[derive(Default, Clone)]
struct Context {
    // Saved frames share a lexical snapshot until one scope binds a name.
    locals: Rc<Bindings>,
}

impl Context {
    fn new(locals: Bindings) -> Self {
        Self {
            locals: Rc::new(locals),
        }
    }

    fn locals_mut(&mut self) -> &mut Bindings {
        Rc::make_mut(&mut self.locals)
    }

    fn extend(&mut self, bindings: Bindings) {
        if !bindings.is_empty() {
            self.locals_mut().extend(bindings);
        }
    }
}

enum Boundary {
    Returned(Value),
    Request(String, Vec<Value>),
}

enum Control {
    Request(String, Vec<Value>),
    Eval(T, Context),
    Return(Value),
    Apply(Value, Vec<Value>, Convention),
}

enum Action {
    Invoke {
        target: Value,
        mode: Convention,
        position: usize,
    },
    Construct(T, Vec<Option<String>>),
}

enum Frame {
    Task(Box<Executor<Value>>, After<Value>),
    Let(String, T, Context),
    Rec {
        id: u64,
        names: Vec<String>,
        current: usize,
        remaining: VecDeque<T>,
        slots: Vec<Option<Value>>,
        body: T,
        env: Context,
    },
    Guard(Box<Guard>),
    AtLevels(Subst),
    ArrayIndex(String),
    Select(String),
    Match(Alternatives, Context),
    Callee(Vec<T>, Context, Convention),
    ApplyTo(Value),
    Inputs(Action, Vec<Value>, VecDeque<T>, Context, bool),
    Fold {
        step: Value,
        prefix: Vec<Value>,
    },
    Subtree {
        inductor: Value,
        motive: Value,
        step: Value,
    },
}

struct Guard {
    subject: Value,
    remaining: Alternatives,
    outer: Context,
    scope: Context,
    tests: VecDeque<(Pat, T)>,
    body: T,
}

struct Machine<'a> {
    image: &'a Image,
    layout: &'a Layout,
    instances: BTreeMap<&'a str, (Vec<T>, T)>,
    stack: Vec<Frame>,
    next_ticket: num_bigint::BigInt,
    next_rec_id: u64,
}

/// A static binding computes its initializer. Functions may receive a
/// single FileRead capability when the host explicitly grants one.
pub fn run(image: &Image, entry: &str) -> Result<String> {
    run_with(image, entry, Host::Pure)
}

pub fn run_with(image: &Image, entry: &str, host: Host) -> Result<String> {
    let (value, result) = evaluate(image, entry, host)?;
    value.display(image, Some(result))
}

pub fn run_test(image: &Image, entry: &str) -> Result<bool> {
    sporec_exec::test_entry(image, entry)?;
    let (value, _) = evaluate(image, entry, Host::Pure)?;
    if let Data::Atom(t) = &*value
        && let Bool(result) = &**t
    {
        return Ok(*result);
    }
    Err("test did not return a boolean".into())
}

fn evaluate<'a>(image: &'a Image, entry: &str, host: Host) -> Result<(Value, &'a T)> {
    let entry = entry_name(image, entry);
    let (script, result) = script_entry(image, entry, host)?;
    let layout = executable_layout(image, entry, accelerated)?;
    let term = T::global(entry);
    let control = match script {
        Script::Value => Eval(term, Context::default()),
        Script::Function => Eval(term.call(vec![]), Context::default()),
        #[cfg(unix)]
        Script::FileRead => {
            let mut initial = Context::default();
            initial
                .locals_mut()
                .insert("#fs".into(), file_read::capability());
            Eval(term.call(vec![T::local("#fs")]), initial)
        }
    };
    let mut machine = Machine::new(image, &layout);
    match machine.drive(control)? {
        Boundary::Returned(value) => Ok((value, result)),
        Boundary::Request(name, _) => Err(format!("unavailable runtime primitive '{name}'")),
    }
}

impl<'a> Machine<'a> {
    fn new(image: &'a Image, layout: &'a Layout) -> Self {
        Self {
            image,
            layout,
            instances: BTreeMap::new(),
            stack: vec![],
            next_ticket: 0.into(),
            next_rec_id: 0,
        }
    }

    fn drive(&mut self, mut state: Control) -> Result<Boundary> {
        loop {
            state = match state {
                Eval(t, env) => self.eval(t, env)?,
                Apply(f, args, mode) => self.invoke(f, args, mode)?,
                Control::Request(name, args) => return Ok(Boundary::Request(name, args)),
                Return(value) if self.stack.is_empty() => return Ok(Boundary::Returned(value)),
                Return(value) => {
                    let frame = self.stack.pop().unwrap();
                    self.next(frame, value)?
                }
            };
        }
    }

    fn eval(&mut self, t: T, env: Context) -> Result<Control> {
        Ok(match &*t {
            Natural(n) => Return(Data::Natural(n.clone()).into()),
            Local(n) => Return(
                env.locals
                    .get(n)
                    .cloned()
                    .ok_or_else(|| format!("unbound runtime name '{n}'"))?,
            ),
            Global(n, levels) => {
                if accelerated(n) {
                    Return(Data::Native(n.clone(), vec![]).into())
                } else if let Some(body) = self.global_body(n, levels) {
                    Eval(body, Context::default())
                } else if self.image.assumptions.contains(n) {
                    return Err(format!("attempted to evaluate axiom '{n}'"));
                } else {
                    Return(Data::Native(n.clone(), vec![]).into())
                }
            }
            Lambda(ps, b) => {
                let mut closed = Rc::unwrap_or_clone(env.locals);
                closed.retain(|k, _| self.layout.variables.contains(k) && t.contains(k));
                Return(Data::Closure(ps.clone(), b.clone(), closed).into())
            }
            Argument {
                execute: false,
                erased: true,
                ..
            }
            | Witness(_) => Return(Value::unit()),
            Argument { value, .. } | Block(value) => Eval(value.clone(), env),
            Specialized(q, args, value) => {
                let next = self
                    .image
                    .specialize_body(q, args, value)
                    .unwrap_or_else(|| value.clone());
                Eval(next, env)
            }
            Let(k, x, b) => {
                if !self.layout.variables.contains(k)
                    && !matches!(&**x, Argument { execute: true, .. })
                {
                    Eval(b.clone(), env)
                } else {
                    self.stack
                        .push(Frame::Let(k.clone(), b.clone(), env.clone()));
                    Eval(x.clone(), env)
                }
            }
            Rec(bindings, body) => {
                let kept: Vec<(String, T)> = bindings
                    .iter()
                    .filter(|(k, x)| {
                        self.layout.variables.contains(k)
                            || matches!(&**x, Argument { execute: true, .. })
                    })
                    .cloned()
                    .collect();
                if kept.is_empty() {
                    Eval(body.clone(), env)
                } else {
                    self.next_rec_id += 1;
                    let id = self.next_rec_id;
                    let mut names = Vec::with_capacity(kept.len());
                    let mut remaining = VecDeque::with_capacity(kept.len());
                    let mut inner = env.clone();
                    for (i, (k, x)) in kept.into_iter().enumerate() {
                        if k != "_" {
                            inner
                                .locals_mut()
                                .insert(k.clone(), Data::RecSlot(id, i).into());
                        }
                        names.push(k);
                        remaining.push_back(x);
                    }
                    let slots = vec![None; names.len()];
                    let first = remaining.pop_front().unwrap();
                    self.stack.push(Frame::Rec {
                        id,
                        names,
                        current: 0,
                        remaining,
                        slots,
                        body: body.clone(),
                        env: inner.clone(),
                    });
                    Eval(first, inner)
                }
            }
            Select(x, key) => {
                self.stack.push(Frame::Select(key.name.clone()));
                Eval(x.clone(), env)
            }
            Call(f, args) | Instantiate(f, args) => {
                let direct = self.image.direct_parameters(f, accelerated);
                let implicit = matches!(&*t, Instantiate(..));
                // Let the source helper determine which captures and fields
                // survive erasure. Index its result only after the call.
                if !implicit
                    && let Instantiate(g, _) = &**f
                    && matches!(&**g, Global(q, _) if q == "builtin.Array.index")
                    && let Some([xs]) = direct
                {
                    self.stack.push(Frame::ArrayIndex(xs.key.clone()));
                }
                self.stack.push(Frame::Callee(
                    args.clone(),
                    env.clone(),
                    Convention {
                        direct: direct.is_some(),
                        implicit,
                    },
                ));
                Eval(f.clone(), env)
            }
            Record(ty, fields) => {
                let head = env.resolve(ty);
                let indices = self.image.case_arguments(ty);
                let mut inputs = VecDeque::new();
                let mut names = vec![];
                for (name, x) in fields.iter().chain(&indices) {
                    let keep = !matches!(&**x, Argument { erased: true, .. })
                        && self.layout.keeps(ty, name);
                    if keep || matches!(&**x, Argument { execute: true, .. }) {
                        inputs.push_back(x.clone());
                        names.push(keep.then(|| name.clone()));
                    }
                }
                self.inputs(Action::Construct(head, names), vec![], inputs, env)?
            }
            Match(x, arms) => {
                self.stack.push(Frame::Match(arms.clone(), env.clone()));
                Eval(x.clone(), env)
            }
            Rebuild {
                recur,
                input,
                body,
                value,
            } => {
                let fun = Data::Mapper {
                    recur: recur.clone(),
                    input: input.clone(),
                    body: body.clone(),
                    closed: (*env.locals).clone(),
                };
                self.stack.push(Frame::ApplyTo(fun.into()));
                Eval(value.clone(), env)
            }
            AtLevels(value, levels) => {
                self.stack.push(Frame::AtLevels(levels.clone()));
                Eval(value.clone(), env)
            }
            At(p, coords, _) => {
                let args = coordinates(coords);
                self.stack
                    .push(Frame::Callee(args, env.clone(), Convention::default()));
                Eval(p.clone(), env)
            }
            Impossible(_) => return Err("reached an eliminated empty case".into()),
            Meta(n) => return Err(format!("unsolved runtime variable '{n}'")),
            _ => Return(Data::Atom(env.resolve(&t)).into()),
        })
    }

    // Retain only the last level substitution per declaration. Its checked
    // body can be shared, but each reference still evaluates it afresh.
    fn global_body(&mut self, name: &str, levels: &[T]) -> Option<T> {
        let (key, def) = self.image.definitions.get_key_value(name)?;
        if levels.is_empty() {
            return Some(def.body.clone());
        }
        let (previous, body) = self
            .instances
            .entry(key)
            .or_insert_with(|| (vec![], def.body.clone()));
        if previous != levels {
            levels.clone_into(previous);
            *body = def.at_levels(levels);
        }
        Some(body.clone())
    }

    fn next(&mut self, frame: Frame, value: Value) -> Result<Control> {
        Ok(match frame {
            Frame::Task(mut executor, after) => {
                executor.returned(after, value)?;
                self.advance_task(executor)?
            }
            Frame::AtLevels(levels) => Return(value.at_levels(&levels)),
            Frame::ArrayIndex(xs) => Return(value.indexed(xs)),
            Frame::Let(n, b, mut env) => {
                env.locals_mut().insert(n, value);
                Eval(b, env)
            }
            Frame::Rec {
                id,
                names,
                current,
                mut remaining,
                mut slots,
                body,
                mut env,
            } => {
                slots[current] = Some(value);
                if let Some(next_init) = remaining.pop_front() {
                    self.stack.push(Frame::Rec {
                        id,
                        names,
                        current: current + 1,
                        remaining,
                        slots,
                        body,
                        env: env.clone(),
                    });
                    Eval(next_init, env)
                } else {
                    let sealed = scc::seal(id, &slots)?;
                    let locals = env.locals_mut();
                    for (name, val) in names.into_iter().zip(sealed) {
                        if name != "_" {
                            locals.insert(name, val);
                        }
                    }
                    Eval(body, env)
                }
            }
            Frame::ApplyTo(f) => Apply(f, vec![value], Convention::default()),
            Frame::Select(n) => {
                if let Some(field) = value.field(&n) {
                    Return(field)
                } else if let Some(q) = value.tag().and_then(|tag| self.image.method(tag, &n)) {
                    let body = &self.image.definitions[q].body;
                    let Lambda(ps, b) = &**body else {
                        return Err(format!("invalid receiver for {q}"));
                    };
                    Apply(
                        Data::Closure(ps.clone(), b.clone(), Bindings::new()).into(),
                        vec![value],
                        Convention::default(),
                    )
                } else {
                    return Err(format!("runtime value has no field '{n}'"));
                }
            }
            Frame::Match(arms, env) => self.choose(value, arms, env)?,
            Frame::Guard(mut guard) => {
                let (pattern, _) = guard.tests.pop_front().unwrap();
                if let Some(bindings) = self.bindings(&value, &pattern) {
                    guard.scope.extend(bindings);
                    self.next_guard(guard)
                } else {
                    self.choose(guard.subject, guard.remaining, guard.outer)?
                }
            }
            Frame::Callee(args, env, mode) => self.inputs(
                Action::Invoke {
                    target: value,
                    mode,
                    position: 0,
                },
                vec![],
                args.into(),
                env,
            )?,
            Frame::Inputs(action, mut values, pending, env, keep) => {
                if keep {
                    values.push(value);
                }
                self.inputs(action, values, pending, env)?
            }
            Frame::Fold { step, mut prefix } => {
                prefix.push(value);
                Apply(step, prefix, Convention::default())
            }
            Frame::Subtree {
                inductor,
                motive,
                step,
            } => Apply(inductor, vec![motive, step, value], Convention::default()),
        })
    }

    fn inputs(
        &mut self,
        mut action: Action,
        values: Vec<Value>,
        mut rest: VecDeque<T>,
        env: Context,
    ) -> Result<Control> {
        while let Some(arg) = rest.pop_front() {
            let mut keep = true;
            if let Action::Invoke {
                target,
                mode,
                position,
            } = &mut action
            {
                let slot = target.slot(*position);
                *position += 1;
                if let Some(p) = slot {
                    keep = mode.sends(self.layout, p);
                    if !keep && !matches!(&*arg, Argument { execute: true, .. }) {
                        continue;
                    }
                }
            }
            self.stack
                .push(Frame::Inputs(action, values, rest, env.clone(), keep));
            return Ok(Eval(arg, env));
        }
        match action {
            Action::Invoke { target, mode, .. } => Ok(Apply(target, values, mode)),
            Action::Construct(ty, names) => {
                let fields = names
                    .into_iter()
                    .zip(values)
                    .filter_map(|(name, v)| name.map(|n| (n, v)))
                    .collect();
                Ok(Return(Value::record(ty, fields)))
            }
        }
    }

    fn next_guard(&mut self, guard: Box<Guard>) -> Control {
        let Some((_, test)) = guard.tests.front() else {
            return Eval(guard.body, guard.scope);
        };
        let step = Eval(test.clone(), guard.scope.clone());
        self.stack.push(Frame::Guard(guard));
        step
    }

    fn bindings(&self, value: &Value, pattern: &Pat) -> Option<Bindings> {
        let mut bindings = Bindings::new();
        value
            .matches(pattern, &mut bindings, self.image, self.layout)
            .then_some(bindings)
    }

    fn choose(&mut self, value: Value, arms: Alternatives, mut env: Context) -> Result<Control> {
        let mut arms = arms.into_iter();
        while let Some((arm, body)) = arms.next() {
            let Some(bindings) = self.bindings(&value, &arm.pattern) else {
                continue;
            };
            if !arm.guards.is_empty() {
                let mut scope = env.clone();
                scope.extend(bindings);
                return Ok(self.next_guard(Box::new(Guard {
                    subject: value,
                    remaining: arms.collect(),
                    outer: env,
                    scope,
                    tests: arm.guards.into(),
                    body,
                })));
            }
            env.extend(bindings);
            return Ok(Eval(body, env));
        }
        Err("no arm covers this value".into())
    }
}
