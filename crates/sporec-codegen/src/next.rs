//! Explicit evaluation frames let a request suspend at the nearest matching
//! handler. Resuming appends those frames above the caller of the continuation.
use sporec_parser::next::*;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
type Env<'a> = BTreeMap<String, Value<'a>>;
type Stack<'a> = Vec<Frame<'a>>;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
enum Value<'a> {
    Int(i64),
    Bool(bool),
    Str(&'a str),
    Unit,
    Nat(u64),
    Function(&'a Function),
    Closure(&'a [String], &'a Expr, Env<'a>),
    Continuation(Rc<RefCell<Option<Stack<'a>>>>),
}
impl Value<'_> {
    fn display(&self) -> String {
        match self {
            Self::Int(v) => v.to_string(),
            Self::Bool(v) => v.to_string(),
            Self::Str(v) => format!("{v:?}"),
            Self::Unit => "()".into(),
            Self::Nat(n) => n.to_string(),
            _ => "<function>".into(),
        }
    }
}
enum Control<'a> {
    Eval(&'a Expr, Env<'a>),
    Done(Value<'a>),
}
enum Action<'a> {
    Apply(Value<'a>),
    Request(&'a Label, &'a str),
}
enum Frame<'a> {
    Let(&'a str, &'a Expr, Env<'a>),
    Succ,
    Match(&'a Expr, &'a str, &'a Expr, Env<'a>),
    If(&'a Expr, &'a Expr, Env<'a>),
    Left(&'a str, &'a Expr, Env<'a>),
    Right(&'a str, Value<'a>),
    Call(&'a [Expr], Env<'a>),
    Args(Action<'a>, Vec<Value<'a>>, &'a [Expr], Env<'a>),
    Boundary(&'a Handler, Env<'a>),
    Reply(Stack<'a>),
}
use Control::{Done, Eval};

struct Machine<'a> {
    functions: BTreeMap<&'a str, &'a Function>,
    stack: Stack<'a>,
}
/// Evaluate the ASTs that passed checking. No files are reopened.
pub fn run(modules: &[Module], entry: &str) -> Result<String> {
    let functions = modules
        .iter()
        .flat_map(|m| &m.functions)
        .filter(|f| !f.is_declaration())
        .map(|f| (f.name.as_str(), f))
        .collect();
    let mut machine = Machine {
        functions,
        stack: vec![],
    };
    let Some(f) = machine.functions.get(entry) else {
        return Err(format!("missing entry '{entry}'"));
    };
    if !f.params.is_empty() {
        return Err("entry must take no arguments".into());
    }
    let mut control = Eval(f.body.as_ref().ok_or("entry has no body")?, Env::new());
    loop {
        control = match control {
            Eval(e, env) => machine.eval(e, env)?,
            Done(v) => match machine.stack.pop() {
                None => return Ok(v.display()),
                Some(frame) => machine.step(frame, v)?,
            },
        };
    }
}
impl<'a> Machine<'a> {
    fn eval(&mut self, expr: &'a Expr, mut env: Env<'a>) -> Result<Control<'a>> {
        Ok(match &expr.node {
            Term::Int(n) => Done(Value::Int(*n)),
            Term::Str(s) => Done(Value::Str(s)),
            Term::Bool(b) => Done(Value::Bool(*b)),
            Term::Unit => Done(Value::Unit),
            Term::Nat(None) => Done(Value::Nat(0)),
            Term::Nat(Some(previous)) => {
                self.stack.push(Frame::Succ);
                Eval(previous, env)
            }
            Term::Var(n) => {
                if let Some(v) = env.remove(n) {
                    Done(v)
                } else {
                    let f = self
                        .functions
                        .get(n.as_str())
                        .ok_or_else(|| format!("unknown value '{n}'"))?;
                    if f.is_static {
                        Eval(f.body.as_ref().ok_or("missing initializer")?, Env::new())
                    } else {
                        Done(Value::Function(f))
                    }
                }
            }
            Term::Let(n, x, y) => {
                self.stack.push(Frame::Let(n, y, env.clone()));
                Eval(x, env)
            }
            Term::Lambda(names, body) => Done(Value::Closure(names, body, env)),
            Term::Call(callee, args) => {
                self.stack.push(Frame::Call(args, env.clone()));
                Eval(callee, env)
            }
            Term::Binary(op, x, y) => {
                self.stack.push(Frame::Left(op, y, env.clone()));
                Eval(x, env)
            }
            Term::If(c, x, y) => {
                self.stack.push(Frame::If(x, y, env.clone()));
                Eval(c, env)
            }
            Term::MatchNat {
                value,
                zero,
                previous,
                succ,
            } => {
                self.stack
                    .push(Frame::Match(zero, previous, succ, env.clone()));
                Eval(value, env)
            }
            Term::Perform(label, op, args) => {
                return self.args(Action::Request(label, op), vec![], args, env);
            }
            Term::Handle(value, h) => {
                self.stack.push(Frame::Boundary(h, env.clone()));
                Eval(value, env)
            }
        })
    }
    fn step(&mut self, frame: Frame<'a>, value: Value<'a>) -> Result<Control<'a>> {
        Ok(match frame {
            Frame::Let(n, y, mut env) => {
                env.insert(n.into(), value);
                Eval(y, env)
            }
            Frame::Succ => {
                let Value::Nat(n) = value else {
                    return Err("expected Nat".into());
                };
                Done(Value::Nat(n.checked_add(1).ok_or("Nat overflow")?))
            }
            Frame::Match(zero, name, succ, mut env) => {
                let Value::Nat(n) = value else {
                    return Err("expected Nat".into());
                };
                if n == 0 {
                    Eval(zero, env)
                } else {
                    env.insert(name.into(), Value::Nat(n - 1));
                    Eval(succ, env)
                }
            }
            Frame::If(yes, no, env) => {
                let Value::Bool(b) = value else {
                    return Err("expected Bool".into());
                };
                Eval(if b { yes } else { no }, env)
            }
            Frame::Left(op, y, env) => {
                self.stack.push(Frame::Right(op, value));
                Eval(y, env)
            }
            Frame::Right(op, left) => Done(binary(op, left, value)?),
            Frame::Call(args, env) => return self.args(Action::Apply(value), vec![], args, env),
            Frame::Args(action, mut args, rest, env) => {
                args.push(value);
                return self.args(action, args, rest, env);
            }
            Frame::Boundary(h, mut env) => {
                if let Some((n, body)) = &h.returned {
                    env.insert(n.clone(), value);
                    Eval(body, env)
                } else {
                    Done(value)
                }
            }
            Frame::Reply(stack) => {
                self.stack.extend(stack);
                Done(value)
            }
        })
    }

    fn args(
        &mut self,
        action: Action<'a>,
        mut values: Vec<Value<'a>>,
        rest: &'a [Expr],
        env: Env<'a>,
    ) -> Result<Control<'a>> {
        if let Some((first, more)) = rest.split_first() {
            self.stack
                .push(Frame::Args(action, values, more, env.clone()));
            return Ok(Eval(first, env));
        }
        match action {
            Action::Apply(Value::Function(f)) => {
                let body = f
                    .body
                    .as_ref()
                    .ok_or_else(|| format!("no implementation for '{}'", f.name))?;
                let env = f
                    .params
                    .iter()
                    .map(|(n, _)| n.clone())
                    .zip(values)
                    .collect();
                Ok(Eval(body, env))
            }
            Action::Apply(Value::Closure(params, body, mut scope)) => {
                scope.extend(params.iter().cloned().zip(values));
                Ok(Eval(body, scope))
            }
            Action::Apply(Value::Continuation(k)) => {
                let reply = values.pop().ok_or("missing reply")?;
                self.stack.extend(
                    k.borrow_mut()
                        .take()
                        .ok_or("continuation already consumed")?,
                );
                Ok(Done(reply))
            }
            Action::Request(label, op) => self.request(label, op, values),
            _ => Err("expected a callable value".into()),
        }
    }
    fn request(&mut self, label: &Label, op: &str, values: Vec<Value<'a>>) -> Result<Control<'a>> {
        let found = self.stack.iter().enumerate().rev().find_map(|(i, frame)| {
            let Frame::Boundary(h, env) = frame else {
                return None;
            };
            let arm = h
                .arms
                .iter()
                .find(|a| a.label == *label && a.operation == op)?;
            Some((i, arm, env.clone()))
        });
        let Some((i, arm, mut scope)) = found else {
            return Err(format!("unhandled request '{label}.{op}'"));
        };
        // Include the boundary and any intervening handlers. The operation
        // arm itself executes outside this boundary, so it can forward.
        let suspended = self.stack.split_off(i);
        scope.extend(arm.args.iter().cloned().zip(values));
        match arm.resume.as_deref() {
            None => self.stack.push(Frame::Reply(suspended)),
            Some("_") => {}
            Some(k) => {
                scope.insert(
                    k.into(),
                    Value::Continuation(Rc::new(RefCell::new(Some(suspended)))),
                );
            }
        }
        Ok(Eval(&arm.body, scope))
    }
}
fn binary<'a>(op: &str, x: Value<'a>, y: Value<'a>) -> Result<Value<'a>> {
    let (Value::Int(x), Value::Int(y)) = (x, y) else {
        return Err("expected integers".into());
    };
    let value = match op {
        "+" => x.checked_add(y),
        "-" => x.checked_sub(y),
        "*" => x.checked_mul(y),
        "==" => return Ok(Value::Bool(x == y)),
        "!=" => return Ok(Value::Bool(x != y)),
        "<" => return Ok(Value::Bool(x < y)),
        "<=" => return Ok(Value::Bool(x <= y)),
        ">" => return Ok(Value::Bool(x > y)),
        ">=" => return Ok(Value::Bool(x >= y)),
        _ => return Err(format!("unknown operator '{op}'")),
    };
    Ok(Value::Int(value.ok_or("integer overflow")?))
}
