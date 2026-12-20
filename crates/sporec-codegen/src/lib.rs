//! Stack machine for the checked next-edition core. Every run owns its
//! mutable cells. A closure captures values, including stable cell indices.
#[cfg(unix)]
mod file_read;
mod native;
mod output;
pub mod platform;
mod product;
mod task;
mod values;

use Control::{Apply, Eval, Return};
use sporec_typeck::Layout;
use sporec_typeck::core::{Alternatives, Arm, Form::*, Image, Pat, Slot, Subst, T};
use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};
use values::{Bindings, Data, Value};

type Result<A> = std::result::Result<A, String>;

#[derive(Default, Clone)]
struct Context {
    locals: Bindings,
}

#[derive(Clone, Copy, Default)]
struct Convention {
    direct: bool,
    implicit: bool,
}

impl Convention {
    fn sends(self, layout: &Layout, p: &Slot) -> bool {
        !p.erased && (!self.direct || layout.variables.contains(&p.key))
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
    Task(Box<task::Executor>, task::After),
    Let(String, T, Context),
    Product(Box<product::Trial>),
    Guard(Box<product::Guard>),
    AtLevels(Subst),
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

struct Machine<'a> {
    image: &'a Image,
    layout: &'a Layout,
    stack: Vec<Frame>,
    heap: Vec<Value>,
    next_ticket: num_bigint::BigInt,
}

/// The host supplies only explicitly selected capabilities.
#[derive(Default, Clone, Copy)]
pub enum Host {
    #[default]
    Pure,
    FileRead,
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
    let definition = image
        .definitions
        .get(entry)
        .ok_or_else(|| format!("missing test '{entry}'"))?;
    if !matches!(&*definition.ty, Pi(params, purity, ty) if params.is_empty() && purity.is_pure() && ty.is("builtin.Bool"))
    {
        return Err("a test must have type () -> Bool".into());
    }
    let (value, _) = evaluate(image, entry, Host::Pure)?;
    if let Data::Atom(t) = &*value
        && let Bool(result) = &**t
    {
        return Ok(*result);
    }
    Err("test did not return a boolean".into())
}

pub fn validate_entry(image: &Image, entry: &str, host: Host) -> Result<()> {
    prepare(image, entry, host).map(|_| ())
}

fn prepare<'a>(image: &'a Image, entry: &str, host: Host) -> Result<(Layout, Control, &'a T)> {
    let local = format!("#root.{entry}");
    let entry = if image.definitions.contains_key(&local) {
        &local
    } else {
        entry
    };
    let mut initial = Context::default();
    let def = image
        .definitions
        .get(entry)
        .ok_or_else(|| format!("missing executable entry '{entry}'"))?;
    if !def.levels.is_empty() {
        return Err("entry needs level arguments".into());
    }
    let layout = image.layout(entry, native::accelerated);
    if !layout.assumptions.is_empty() {
        return Err(format!("'{entry}' depends on a runtime axiom"));
    }
    let mut result = &def.ty;
    let mut term = T::global(entry);
    if image.functions.contains(entry) {
        let Pi(ps, _, ty) = &*def.ty else {
            return Err("entry needs implicit arguments".into());
        };
        let args = match ps.as_slice() {
            [] => vec![],
            [p] if !p.erased && p.ty.is("os.FileRead") => {
                if !matches!(host, Host::FileRead) {
                    return Err("os.FileRead requires --allow-file-read".into());
                }
                #[cfg(not(unix))]
                return Err("os.FileRead requires a Unix host".into());
                #[cfg(unix)]
                {
                    initial.locals.insert("#fs".into(), file_read::capability());
                    vec![T::local("#fs")]
                }
            }
            _ => return Err("entry must take no arguments or one os.FileRead".into()),
        };
        term = term.call(args);
        result = ty;
    }
    Ok((layout, Eval(term, initial), result))
}

fn evaluate<'a>(image: &'a Image, entry: &str, host: Host) -> Result<(Value, &'a T)> {
    let (layout, control, result) = prepare(image, entry, host)?;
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
            stack: vec![],
            heap: vec![],
            next_ticket: 0.into(),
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

    fn eval(&mut self, t: T, mut env: Context) -> Result<Control> {
        Ok(match &*t {
            Natural(n) => Return(Data::Natural(n.clone()).into()),
            Local(n) => Return(
                env.locals
                    .get(n)
                    .cloned()
                    .ok_or_else(|| format!("unbound runtime name '{n}'"))?,
            ),
            Global(n, levels) => {
                if native::accelerated(n) {
                    Return(Data::Native(n.clone(), vec![]).into())
                } else if let Some(def) = self.image.definitions.get(n) {
                    Eval(def.at_levels(levels), Context::default())
                } else if self.image.assumptions.contains(n) {
                    return Err(format!("attempted to evaluate axiom '{n}'"));
                } else {
                    Return(Data::Native(n.clone(), vec![]).into())
                }
            }
            Lambda(ps, b) => {
                env.locals
                    .retain(|k, _| self.layout.variables.contains(k) && t.contains(k));
                Return(Data::Closure(ps.clone(), b.clone(), env.locals).into())
            }
            Argument {
                execute: false,
                erased: true,
                ..
            }
            | Witness(_) => Return(Value::unit()),
            Argument { value, .. } | Block(value) => Eval(value.clone(), env),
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
            Select(x, key) => {
                self.stack.push(Frame::Select(key.clone()));
                Eval(x.clone(), env)
            }
            Call(f, args) | Instantiate(f, args) => {
                self.stack.push(Frame::Callee(
                    args.clone(),
                    env.clone(),
                    Convention {
                        direct: self
                            .image
                            .direct_parameters(f, native::accelerated)
                            .is_some(),
                        implicit: matches!(&*t, Instantiate(..)),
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
            Match(x, arms) if product::direct(x).is_some() => {
                self.advance_product(product::Trial::new(x, arms, env, self.layout), None)?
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
                    closed: env.locals.clone(),
                };
                self.stack.push(Frame::ApplyTo(fun.into()));
                Eval(value.clone(), env)
            }
            AtLevels(value, levels) => {
                self.stack.push(Frame::AtLevels(levels.clone()));
                Eval(value.clone(), env)
            }
            At(p, coords, _) => {
                let args = coords
                    .iter()
                    .map(|n| {
                        if matches!(n.as_str(), "0" | "1") {
                            T::named(n)
                        } else {
                            T::local(n)
                        }
                    })
                    .collect();
                self.stack
                    .push(Frame::Callee(args, env.clone(), Convention::default()));
                Eval(p.clone(), env)
            }
            Impossible(_) => return Err("reached an eliminated empty case".into()),
            Meta(n) => return Err(format!("unsolved runtime variable '{n}'")),
            _ => Return(Data::Atom(env.resolve(&t)).into()),
        })
    }

    fn next(&mut self, frame: Frame, value: Value) -> Result<Control> {
        Ok(match frame {
            Frame::Task(executor, after) => executor.returned(self, after, value)?,
            Frame::Product(trial) => self.advance_product(trial, Some(value))?,
            Frame::AtLevels(levels) => Return(value.at_levels(&levels)),
            Frame::Let(n, b, mut env) => {
                env.locals.insert(n, value);
                Eval(b, env)
            }
            Frame::ApplyTo(f) => Apply(f, vec![value], Convention::default()),
            Frame::Select(n) => {
                if let Some(field) = value.field(&n) {
                    Return(field)
                } else if let Some(q) = value.tag().and_then(|tag| {
                    std::iter::once(tag)
                        .chain(
                            self.image
                                .parents
                                .get(tag)
                                .into_iter()
                                .flatten()
                                .map(String::as_str),
                        )
                        .find_map(|owner| self.image.methods.get(&(owner.into(), n.clone())))
                }) {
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
            Frame::Guard(guard) => self.resume_guard(guard, value)?,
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

    fn choose(&mut self, value: Value, arms: Alternatives, mut env: Context) -> Result<Control> {
        let mut arms = arms.into_iter();
        while let Some(arm) = arms.next() {
            let mut bindings = Bindings::new();
            if !value.matches(&arm.pattern, &mut bindings, self.image, self.layout) {
                continue;
            }
            if !arm.guards.is_empty() {
                let retry = product::Trial::saved(value, arms, env);
                return Ok(self.start_guard(arm, bindings, retry));
            }
            env.locals.extend(bindings);
            return Ok(Eval(arm.body, env));
        }
        Err("no arm covers this value".into())
    }
}
