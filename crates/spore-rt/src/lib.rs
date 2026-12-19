//! Runtime for compiled programs. The only executable payload is a Rust
//! function pointer. No source, checker, or expression tree is needed.
#![forbid(unsafe_code)]
mod integer;
pub use integer::*;
use num_bigint::BigInt;
use std::{io::Write, process::ExitCode, rc::Rc};

pub type Result<T> = std::result::Result<T, String>;
pub type Code = fn(&mut Runtime, &[Value], Vec<Value>) -> Result<Next>;

pub enum Next {
    Done(Value),
    Tail(Value, Vec<Value>),
}

#[derive(Clone)]
pub struct Value(Rc<Node>);

enum Node {
    Unit,
    Bool(bool),
    Int(BigInt),
    Record {
        tag: &'static str,
        label: &'static str,
        fields: Vec<(&'static str, Value)>,
    },
    Closure(Code, Vec<Value>),
}

impl Node {
    fn detach(&mut self, pending: &mut Vec<Value>) {
        match self {
            Self::Record { fields, .. } => pending.extend(fields.drain(..).map(|(_, v)| v)),
            Self::Closure(_, captures) => pending.append(captures),
            _ => {}
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        // Both a constructor spine and a chain of captured continuations can
        // be much deeper than the native stack. Stop at shared subgraphs.
        let mut pending = Vec::new();
        self.detach(&mut pending);
        while let Some(mut value) = pending.pop() {
            if let Some(node) = Rc::get_mut(&mut value.0) {
                node.detach(&mut pending);
            }
        }
    }
}

impl Value {
    pub fn unit() -> Self {
        Self(Rc::new(Node::Unit))
    }
    pub fn boolean(b: bool) -> Self {
        Self(Rc::new(Node::Bool(b)))
    }
    pub fn is_bool(&self, b: bool) -> bool {
        matches!(&*self.0, Node::Bool(v) if *v == b)
    }
    pub fn closure(code: Code, captures: Vec<Self>) -> Self {
        Self(Rc::new(Node::Closure(code, captures)))
    }
    pub fn record(
        tag: &'static str,
        label: &'static str,
        fields: Vec<(&'static str, Self)>,
    ) -> Self {
        Self(Rc::new(Node::Record { tag, label, fields }))
    }
    pub fn tag(&self) -> Option<&'static str> {
        match &*self.0 {
            Node::Record { tag, .. } => Some(tag),
            _ => None,
        }
    }
    pub fn field(&self, key: &str) -> Option<Self> {
        match &*self.0 {
            Node::Record { fields, .. } => fields
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone()),
            _ => None,
        }
    }
    pub fn required(&self, key: &str) -> Result<Self> {
        self.field(key)
            .ok_or_else(|| format!("missing {key} in {:?}", self.tag()))
    }

    pub fn render(&self) -> String {
        enum Part<'a> {
            Item(&'a Value),
            Text(&'a str),
        }
        use Part::*;
        let mut text = String::new();
        let mut work = vec![Item(self)];
        while let Some(part) = work.pop() {
            let value = match part {
                Text(s) => {
                    text.push_str(s);
                    continue;
                }
                Item(v) => v,
            };
            match &*value.0 {
                Node::Int(n) => text.push_str(&n.to_string()),
                Node::Unit => text.push_str("()"),
                Node::Bool(b) => text.push_str(if *b { "true" } else { "false" }),
                Node::Closure(..) => text.push_str("<function>"),
                Node::Record { tag, label, fields } => {
                    let tuple = *tag == "#tuple";
                    if tuple {
                        text.push('(');
                        work.push(Text(if fields.len() == 1 { ",)" } else { ")" }));
                    } else {
                        text.push_str(label);
                        text.push_str(" {");
                        work.push(Text(if fields.is_empty() { "}" } else { " }" }));
                        if !fields.is_empty() {
                            text.push(' ');
                        }
                    }
                    for (i, (key, field)) in fields.iter().enumerate().rev() {
                        work.push(Item(field));
                        if !tuple {
                            work.push(Text(": "));
                            work.push(Text(key));
                        }
                        if i != 0 {
                            work.push(Text(", "));
                        }
                    }
                }
            }
        }
        text
    }
}

#[derive(Default)]
pub struct Runtime;

impl Runtime {
    pub fn call(&mut self, mut f: Value, mut args: Vec<Value>) -> Result<Value> {
        loop {
            let Node::Closure(code, env) = &*f.0 else {
                return Err("not a function".into());
            };
            let next = stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || code(self, env, args))?;
            match next {
                Next::Done(value) => return Ok(value),
                Next::Tail(target, inputs) => {
                    f = target;
                    args = inputs;
                }
            }
        }
    }
}

pub fn standalone(entry: fn(&mut Runtime) -> Result<Value>) -> ExitCode {
    if std::env::args_os().len() > 1 {
        eprintln!("standalone scripts do not accept arguments");
        return ExitCode::from(2);
    }
    match entry(&mut Runtime) {
        Ok(value) => {
            let mut out = std::io::stdout().lock();
            ExitCode::from(u8::from(
                writeln!(out, "{}", value.render())
                    .and_then(|()| out.flush())
                    .is_err(),
            ))
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
