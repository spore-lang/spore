//! Runtime for compiled programs. The only executable payload is a Rust
//! function pointer. No source, checker, or expression tree is needed.
#![forbid(unsafe_code)]
mod effects;
mod integer;
mod list;
pub mod task;
pub use integer::*;
use num_bigint::BigInt;
use std::{borrow::Cow, io::Write, process::ExitCode, rc::Rc};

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
    Natural(BigInt),
    Text(String),
    Type(&'static str),
    Bytes(Rc<[u8]>, usize),
    Handle(Box<dyn std::any::Any>),
    Reference(usize),
    Ticket {
        id: BigInt,
        request: Value,
    },
    Record {
        tag: &'static str,
        label: Cow<'static, str>,
        fields: Vec<(&'static str, Value)>,
    },
    Closure(Code, Vec<Value>),
    Primitive(Code),
}

impl Node {
    fn detach(&mut self, pending: &mut Vec<Value>) {
        match self {
            Self::Record { fields, .. } => pending.extend(fields.drain(..).map(|(_, v)| v)),
            Self::Closure(_, captures) => pending.append(captures),
            Self::Ticket { request, .. } => pending.push(std::mem::replace(request, Value::unit())),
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
    pub fn as_bool(&self) -> Result<bool> {
        match &*self.0 {
            Node::Bool(b) => Ok(*b),
            _ => Err("not a boolean".into()),
        }
    }
    pub fn ty(label: &'static str) -> Self {
        Self(Rc::new(Node::Type(label)))
    }
    pub fn text(s: impl Into<String>) -> Self {
        Self(Rc::new(Node::Text(s.into())))
    }
    pub fn as_str(&self) -> Result<&str> {
        match &*self.0 {
            Node::Text(s) => Ok(s),
            _ => Err("not a string".into()),
        }
    }
    pub fn handle<T: 'static>(h: T) -> Self {
        Self(Rc::new(Node::Handle(Box::new(h))))
    }
    pub fn as_handle<T: 'static>(&self) -> Result<&T> {
        let Node::Handle(h) = &*self.0 else {
            return Err("not a handle".into());
        };
        h.downcast_ref().ok_or_else(|| "wrong handle type".into())
    }
    pub fn primitive(code: Code) -> Self {
        Self(Rc::new(Node::Primitive(code)))
    }
    pub fn closure(code: Code, captures: Vec<Self>) -> Self {
        Self(Rc::new(Node::Closure(code, captures)))
    }
    pub fn record(
        tag: &'static str,
        label: impl Into<Cow<'static, str>>,
        fields: Vec<(&'static str, Self)>,
    ) -> Self {
        if tag == "builtin.Nat.Zero" {
            return Self::natural(0.into());
        }
        if tag == "builtin.Nat.Succ"
            && let Some((_, previous)) = fields.first()
            && let Node::Natural(n) = &*previous.0
        {
            return Self::natural(n + 1);
        }
        Self(Rc::new(Node::Record {
            tag,
            label: label.into(),
            fields,
        }))
    }
    pub fn tag(&self) -> Option<&'static str> {
        match &*self.0 {
            Node::Record { tag, .. } => Some(tag),
            Node::Ticket { .. } => Some("task.Ticket"),
            Node::Natural(n) => Some(if n.bits() == 0 {
                "builtin.Nat.Zero"
            } else {
                "builtin.Nat.Succ"
            }),
            Node::Bytes(bytes, i) => Some(if *i == bytes.len() {
                "builtin.List.Empty"
            } else {
                "builtin.List.Item"
            }),
            _ => None,
        }
    }
    pub fn field(&self, key: &str) -> Option<Self> {
        match &*self.0 {
            Node::Natural(n) if key == "previous" && n.bits() != 0 => Some(Self::natural(n - 1)),
            Node::Ticket { id, .. } if key == "id" => Some(Self::int(id.clone())),
            Node::Ticket { request, .. } if key == "request" => Some(request.clone()),
            Node::Bytes(bytes, i) if key == "value" => bytes.get(*i).copied().map(Self::byte),
            Node::Bytes(bytes, i) if key == "rest" && *i < bytes.len() => {
                Some(Self(Rc::new(Node::Bytes(bytes.clone(), i + 1))))
            }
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

    pub fn render(&self) -> Result<String> {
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
                Node::Natural(n) => render_nat(&mut text, n)?,
                Node::Type(label) => text.push_str(label),
                Node::Text(s) => text.push_str(&format!("{s:?}")),
                Node::Bytes(bytes, i) => text.push_str(
                    &Self::list(
                        "List[os.Byte].Empty",
                        "List[os.Byte].Item",
                        bytes[*i..].iter().copied().map(Self::byte),
                    )
                    .render()?,
                ),
                Node::Handle(_) => text.push_str("<host handle>"),
                Node::Ticket { .. } => text.push_str("<ticket>"),
                Node::Reference(_) => text.push_str("<ref>"),
                Node::Unit => text.push_str("()"),
                Node::Bool(b) => text.push_str(if *b { "true" } else { "false" }),
                Node::Closure(..) | Node::Primitive(_) => text.push_str("<function>"),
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
        Ok(text)
    }
}

#[derive(Default)]
pub struct Runtime {
    host: Option<Box<dyn std::any::Any>>,
    heap: Vec<Value>,
    next_ticket: BigInt,
}

impl Runtime {
    pub fn connect<T: 'static>(&mut self, state: T) {
        self.host = Some(Box::new(state));
    }
    pub fn host<T: 'static>(&mut self) -> Result<&mut T> {
        self.host
            .as_mut()
            .and_then(|h| h.downcast_mut())
            .ok_or_else(|| "unavailable platform operation".into())
    }
    // An alias can hide a primitive until after its implicit application.
    // Its implementation consumes only the explicit arguments.
    pub fn instantiate(&mut self, f: Value, args: Vec<Value>) -> Result<Value> {
        if matches!(&*f.0, Node::Primitive(_)) {
            Ok(f)
        } else {
            self.call(f, args)
        }
    }
    pub fn call(&mut self, mut f: Value, mut args: Vec<Value>) -> Result<Value> {
        loop {
            let (code, env) = match &*f.0 {
                Node::Closure(code, env) => (code, env.as_slice()),
                Node::Primitive(code) => (code, &[][..]),
                _ => return Err("not a function".into()),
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
    match entry(&mut Runtime::default()).and_then(|v| v.render()) {
        Ok(value) => {
            let mut out = std::io::stdout().lock();
            ExitCode::from(u8::from(
                writeln!(out, "{value}").and_then(|()| out.flush()).is_err(),
            ))
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
