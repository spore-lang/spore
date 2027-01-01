//! Runtime for native functions. No source, checker, or expression tree is needed.
#![forbid(unsafe_code)]
pub mod aot;
pub mod buffer;
pub mod display;
mod effects;
#[cfg(unix)]
mod file;
pub mod float;
mod integer;
mod levels;
mod list;
pub mod machine_int;
pub mod rational;
pub mod task;
pub use integer::*;
pub use levels::Label;
use num_bigint::BigInt;
use std::{cell::RefCell, rc::Rc};

pub type Result<T> = std::result::Result<T, String>;
pub type Code = fn(&mut Runtime, &[Value], Vec<Value>) -> Result<Next>;

/// Instantiated by the generated printer, never passed as an erased input.
#[derive(Clone, Default)]
pub struct Hint {
    pub id: usize,
    pub text: Rc<str>,
    pub args: Rc<[Self]>,
}

pub enum Next {
    Done(Value),
    Tail(Value, Vec<Value>),
}

#[derive(Clone)]
pub struct Value(Rc<Node>);

enum Node {
    Unit,
    Bool(bool),
    Int(integer::Int),
    Rational(rational::Rational),
    Scalar(char),
    MachineInt(machine_int::MachineInt),
    Float(float::FloatBits),
    Natural(BigInt),
    Text(String),
    // Always points to the original Text node and a UTF-8 character
    // boundary. Advancing a cursor never retains earlier list cells.
    Scalars(Value, usize),
    Type(Label),
    Level(levels::Level),
    Bytes(Rc<Vec<u8>>, usize),
    Buffer(buffer::ByteBuffer),
    Handle(Box<dyn std::any::Any>),
    Reference(RefCell<Value>),
    Ticket {
        id: BigInt,
        request: Value,
    },
    Record {
        tag: &'static str,
        label: Label,
        fields: Vec<(&'static str, Value)>,
    },
    Compiled(u32, Vec<Value>),
    Closure(Code, Vec<Value>),
    Primitive(Code),
}

impl Node {
    fn detach(&mut self, pending: &mut Vec<Value>) {
        // Releasing a shared child cannot recurse. Drop that reference now
        // instead of allocating a work list just to decrement it later.
        let unique = |value: &Value| Rc::strong_count(&value.0) == 1;
        match self {
            Self::Record { fields, .. } => {
                pending.extend(fields.drain(..).map(|(_, v)| v).filter(unique))
            }
            Self::Compiled(_, captures) | Self::Closure(_, captures) => {
                pending.extend(captures.drain(..).filter(unique))
            }
            Self::Ticket { request, .. } => pending.push(std::mem::replace(request, Value::unit())),
            Self::Reference(cell) => {
                let value = std::mem::replace(cell.get_mut(), Value::unit());
                if unique(&value) {
                    pending.push(value);
                }
            }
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

fn list_tag(empty: bool) -> &'static str {
    if empty {
        "builtin.List.Empty"
    } else {
        "builtin.List.Item"
    }
}

impl Value {
    pub fn unit() -> Self {
        Self(Rc::new(Node::Unit))
    }
    pub fn boolean(b: bool) -> Self {
        thread_local! {
            static BOOLS: [Value; 2] = [false, true].map(|b| Value(Rc::new(Node::Bool(b))));
        }
        BOOLS.with(|values| values[usize::from(b)].clone())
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
    pub fn ty(label: impl Into<Label>) -> Self {
        Self(Rc::new(Node::Type(label.into())))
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
    pub fn reference(initial: Self) -> Self {
        Self(Rc::new(Node::Reference(RefCell::new(initial))))
    }
    pub fn get_ref(&self) -> Result<Self> {
        let Node::Reference(cell) = &*self.0 else {
            return Err("invalid reference".into());
        };
        Ok(cell.borrow().clone())
    }
    pub fn set_ref(&self, value: Self) -> Result<()> {
        let Node::Reference(cell) = &*self.0 else {
            return Err("invalid reference".into());
        };
        // Drop the previous value only after releasing the RefCell borrow.
        let old = cell.replace(value);
        drop(old);
        Ok(())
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
        label: impl Into<Label>,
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
    pub fn option(value: Option<Self>, inner_ty: &str) -> Self {
        match value {
            Some(v) => Self::record(
                "builtin.Option.Some",
                format!("Option[{inner_ty}].Some"),
                vec![("value", v)],
            ),
            None => Self::record(
                "builtin.Option.None",
                format!("Option[{inner_ty}].None"),
                vec![],
            ),
        }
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
            Node::Bytes(bytes, i) => Some(list_tag(*i == bytes.len())),
            Node::Scalars(source, i) => Some(list_tag(*i == source.as_str().ok()?.len())),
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
            Node::Scalars(source, i) => {
                let head = source.as_str().ok()?[*i..].chars().next()?;
                match key {
                    "value" => Some(Self::scalar(head)),
                    "rest" => Some(Self(Rc::new(Node::Scalars(
                        source.clone(),
                        i + head.len_utf8(),
                    )))),
                    _ => None,
                }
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
        self.render_with(Hint::default(), &display::View::default())
    }

    fn render_with(&self, root: Hint, labels: &display::View) -> Result<String> {
        enum Part<'a> {
            Item(&'a Value, Hint),
            Text(&'a str),
        }
        use Part::*;
        let mut text = String::new();
        let mut work = vec![Item(self, root)];
        while let Some(part) = work.pop() {
            let (value, hint) = match part {
                Text(s) => {
                    text.push_str(s);
                    continue;
                }
                Item(v, ty) => (v, ty),
            };
            match &*value.0 {
                Node::Int(n) => text.push_str(&n.big().to_string()),
                Node::Rational(r) => text.push_str(&r.to_string()),
                Node::Scalar(c) => text.push_str(&format!("Scalar({})", u32::from(*c))),
                Node::MachineInt(m) => text.push_str(&m.to_string()),
                Node::Float(f) => text.push_str(&f.to_string()),
                Node::Natural(n) => render_nat(&mut text, n)?,
                Node::Type(label) => text.push_str(&label.render()),
                Node::Level(_) => return Err("unexpected standalone level".into()),
                Node::Text(s) => text.push_str(&format!("{s:?}")),
                Node::Scalars(source, i) => text.push_str(
                    &Self::list(
                        "List[Scalar].Empty",
                        "List[Scalar].Item",
                        source.as_str()?[*i..].chars().map(Self::scalar),
                    )
                    .render_with(hint, labels)?,
                ),
                Node::Bytes(bytes, i) => text.push_str(
                    &Self::list(
                        "List[Byte].Empty",
                        "List[Byte].Item",
                        bytes[*i..].iter().copied().map(Self::byte),
                    )
                    .render_with(hint, labels)?,
                ),
                Node::Handle(_) => text.push_str("<host handle>"),
                Node::Ticket { .. } => text.push_str("<ticket>"),
                Node::Reference(_) => text.push_str("<ref>"),
                Node::Buffer(_) => text.push_str("<byte buffer>"),
                Node::Unit => text.push_str("()"),
                Node::Bool(b) => text.push_str(if *b { "true" } else { "false" }),
                Node::Compiled(..) | Node::Closure(..) | Node::Primitive(_) => {
                    text.push_str("<function>")
                }
                Node::Record { tag, label, fields } => {
                    let view = labels.rule(&hint, tag, label);
                    // The compiler appends hidden case indices after source fields.
                    let visible = fields.partition_point(|(key, _)| !key.starts_with("#index:"));
                    let fields = &fields[..visible];
                    let tuple = *tag == "#tuple";
                    if tuple {
                        text.push('(');
                        work.push(Text(if fields.len() == 1 { ",)" } else { ")" }));
                    } else {
                        if let Some(rule) = view {
                            text.push_str(&display::fill(&rule.name, &hint, label));
                        } else {
                            text.push_str(&label.render());
                        }
                        text.push_str(" {");
                        work.push(Text(if fields.is_empty() { "}" } else { " }" }));
                        if !fields.is_empty() {
                            text.push(' ');
                        }
                    }
                    for (i, (key, field)) in fields.iter().enumerate().rev() {
                        let child = if tuple {
                            hint.args.get(i).cloned()
                        } else {
                            view.and_then(|rule| {
                                rule.fields
                                    .iter()
                                    .find(|(k, _)| k == key)
                                    .map(|(_, ty)| ty.instantiate(&hint, label))
                            })
                        };
                        work.push(Item(field, child.unwrap_or_default()));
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
    map_workers: Option<usize>,
    host: Option<Box<dyn std::any::Any>>,
    program: Option<aot::Program>,
    closed_functions: Vec<Option<Value>>,
    constants: aot::Constants,
    scratch: aot::Scratch,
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
            let next = stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || match &*f.0 {
                Node::Compiled(id, env) => aot::call(self, *id, env, args),
                Node::Closure(code, env) => code(self, env, args),
                Node::Primitive(code) => code(self, &[], args),
                _ => Err("not a function".into()),
            })?;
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
