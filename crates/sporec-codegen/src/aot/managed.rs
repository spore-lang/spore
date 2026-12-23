//! Lift closures and lower checked terms to native control flow over the
//! runtime's value ABI. No compiler IR is needed by a linked application.
mod emit;
mod labels;
use super::Result;
use serde::Serialize;
use spore_rt::aot::{self, Api, Data, Entry};
use sporec_exec::{
    Convention, Host, constructor,
    product::{self, Shape},
};
use sporec_typeck::{
    Layout,
    core::{Alternatives, Form::*, Image, Pat, T},
    platform::{Abi, CONNECTION, CheckedImage, Signature},
};
use std::collections::{BTreeMap, BTreeSet};

type Scope = BTreeMap<String, u32>;

#[derive(Serialize)]
pub struct Program {
    data: Data,
    functions: Vec<Function>,
}

impl Program {
    pub fn key(&self) -> Result<Vec<u8>> {
        aot::encode(self)
    }
    pub fn is_project(&self) -> bool {
        matches!(self.data.entry, Entry::Console | Entry::Basic { .. })
    }
    pub fn compile(mut self) -> Result<(Vec<u8>, Vec<u8>)> {
        let code = emit::compile(&mut self).map_err(|e| e.to_string())?;
        Ok((code, aot::encode(&self.data)?))
    }
}

#[derive(Default, Serialize)]
struct Function {
    slots: u32,
    labels: u32,
    body: Vec<Inst>,
}

#[derive(Serialize)]
enum Inst {
    Call(Api, [u32; 3], Option<u32>),
    Jump(u32),
    Label(u32),
}

impl Function {
    fn slot(&mut self) -> u32 {
        let id = self.slots;
        self.slots += 1;
        id
    }
    fn label(&mut self) -> u32 {
        let id = self.labels;
        self.labels += 1;
        id
    }
    fn call(&mut self, op: Api, x: u32, y: u32, z: u32) {
        self.body.push(Inst::Call(op, [x, y, z], None));
    }
    fn test(&mut self, op: Api, args: [u32; 3], fail: u32) {
        self.body.push(Inst::Call(op, args, Some(fail)));
    }
    fn inputs(&mut self, slots: &[u32]) {
        for &i in slots {
            self.call(Api::Push, i, 0, 0);
        }
    }
}

fn accelerated(name: &str) -> bool {
    name != "builtin.WellFoundedTree.induct" && sporec_exec::accelerated(name)
}

struct Lower<'a> {
    image: &'a Image,
    layout: Layout,
    host: Option<&'a str>,
    globals: Scope,
    strings: Scope,
    records: BTreeSet<T>,
    pending: Vec<String>,
    program: Program,
}

pub fn standalone(image: &Image, entry: &str, host: Host) -> Result<Program> {
    let entry = sporec_exec::entry_name(image, entry);
    let (script, result) = sporec_exec::script_entry(image, entry, host)?;
    let mut lower = Lower::new(image, entry, Entry::Script(script), None)?;
    lower.program.data.view = labels::compile(&lower, result);
    Ok(lower.program)
}

pub fn project(checked: &CheckedImage, entry: Entry) -> Result<Program> {
    if !matches!(entry, Entry::Console | Entry::Basic { .. })
        || checked.exports().get("run") != Some(&Signature::runtime([], Abi::Int))
    {
        return Err("expected a CLI run export".into());
    }
    Ok(Lower::new(checked.image(), CONNECTION, entry, Some(checked.host()))?.program)
}

impl<'a> Lower<'a> {
    fn new(image: &'a Image, entry: &str, mode: Entry, host: Option<&'a str>) -> Result<Self> {
        let mut lower = Self {
            image,
            layout: sporec_exec::executable_layout(image, entry, accelerated)?,
            host,
            globals: Scope::new(),
            strings: Scope::new(),
            records: BTreeSet::new(),
            pending: vec![],
            program: Program {
                data: Data {
                    entry: mode,
                    strings: vec![],
                    keys: vec![],
                    functions: vec![],
                    view: Default::default(),
                },
                functions: vec![],
            },
        };
        lower.global(entry);
        while let Some(name) = lower.pending.pop() {
            let def = &image.definitions[&name];
            let mut out = Function::default();
            let mut scope = Scope::new();
            let mut keys = BTreeSet::new();
            level_keys(&def.body, &mut keys);
            for key in keys {
                let slot = out.slot();
                let index = def
                    .levels
                    .iter()
                    .position(|k| k == &key)
                    .map_or(u32::MAX, |i| i as u32);
                out.call(Api::Parameter, slot, lower.string(&key), index);
                scope.insert(key, slot);
            }
            lower
                .term(&def.body, &mut scope, &mut out, None)
                .map_err(|e| format!("in '{name}': {e}"))?;
            lower.program.functions[lower.globals[&name] as usize] = out;
        }
        Ok(lower)
    }

    fn string(&mut self, text: &str) -> u32 {
        if let Some(&i) = self.strings.get(text) {
            return i;
        }
        let i = self.program.data.strings.len() as u32;
        self.program.data.strings.push(text.into());
        self.strings.insert(text.into(), i);
        i
    }

    fn keys(&mut self, keys: Vec<u32>) -> u32 {
        let id = self.program.data.keys.len() as u32;
        self.program.data.keys.push(keys);
        id
    }

    fn reserve(&mut self) -> u32 {
        let id = self.program.functions.len() as u32;
        self.program.functions.push(Function::default());
        id
    }

    fn global(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.globals.get(name) {
            return id;
        }
        let id = self.reserve();
        self.pending.push(name.into());
        self.globals.insert(name.into(), id);
        id
    }

    fn lambda<'s>(
        &mut self,
        slots: impl IntoIterator<Item = Option<&'s str>>,
        recur: Option<&str>,
        body: &T,
        outer: &Scope,
        caller: &mut Function,
    ) -> Result<u32> {
        let id = self.reserve();
        let mut scope = Scope::new();
        let mut captures = vec![];
        let mut out = Function::default();
        for (key, reg) in outer {
            if body.contains(key)
                || body.any(&|t| matches!(t, Universe(h) if h.1.contains_key(key)))
            {
                let slot = out.slot();
                out.call(Api::Capture, slot, captures.len() as u32, 0);
                scope.insert(key.clone(), slot);
                captures.push(*reg);
            }
        }
        if let Some(key) = recur.filter(|k| body.contains(k)) {
            let slot = out.slot();
            scope.insert(key.into(), slot);
            out.call(Api::Recur, slot, id, 0);
        }
        // Dynamic projections pass a receiver even when no direct call does.
        for (i, slot) in slots.into_iter().enumerate() {
            if let Some(key) = slot.filter(|k| body.contains(k)) {
                let reg = out.slot();
                scope.insert(key.into(), reg);
                out.call(Api::Arg, reg, i as u32, 0);
            }
        }
        self.term(body, &mut scope, &mut out, None)?;
        self.program.functions[id as usize] = out;
        let result = caller.slot();
        caller.inputs(&captures);
        caller.call(Api::Closure, result, id, 0);
        Ok(result)
    }

    fn value(&mut self, t: &T, scope: &mut Scope, out: &mut Function) -> Result<u32> {
        if let Local(k) = &**t {
            return scope
                .get(k)
                .copied()
                .ok_or_else(|| format!("unbound native local '{k}'"));
        }
        let reg = out.slot();
        self.term(t, scope, out, Some(reg))?;
        Ok(reg)
    }

    // No destination means the expression is in tail position. Every branch
    // either fills the same destination or returns a result/tail transfer.
    fn term(
        &mut self,
        t: &T,
        scope: &mut Scope,
        out: &mut Function,
        dest: Option<u32>,
    ) -> Result<()> {
        let d = dest.unwrap_or_else(|| out.slot());
        match &**t {
            Unit
            | Witness(_)
            | Argument {
                erased: true,
                execute: false,
                ..
            } => out.call(Api::Unit, d, 0, 0),
            Integer(n) => out.call(Api::Int, d, self.string(&n.to_string()), 0),
            Natural(n) => out.call(Api::Nat, d, self.string(&n.to_string()), 0),
            Impossible(_) => out.call(
                Api::Fail,
                self.string("reached an eliminated empty case"),
                0,
                0,
            ),
            Text(s) => out.call(Api::Text, d, self.string(s), 0),
            Universe(..) | Nominal(..) | Pi(..) | Sigma(..) | Forall(..) | Cube(..)
            | Predicate(_) => {
                let (ty, levels) = self.specialize(t, scope, out);
                out.inputs(&levels);
                out.call(Api::Type, d, self.string(&ty.to_string()), 0);
            }
            Bool(b) => out.call(Api::Bool, d, u32::from(*b), 0),
            Local(_) => {
                let i = self.value(t, scope, out)?;
                out.call(Api::Copy, d, i, 0);
            }
            Global(name, levels) => {
                // Let the source definitions determine demands on closures
                // and elements before replacing the list traversals.
                if let Some(op) = self
                    .host
                    .and_then(|host| name.strip_prefix(host))
                    .and_then(|s| s.strip_prefix('.'))
                {
                    out.call(Api::Import, d, self.string(op), 0);
                } else if accelerated(name)
                    || matches!(
                        name.as_str(),
                        "builtin.List.fold_left" | "builtin.Array.index"
                    )
                    || !self.image.definitions.contains_key(name)
                {
                    if aot::primitive(name).is_none() {
                        return Err(format!("unsupported native primitive '{name}'"));
                    }
                    out.call(Api::Primitive, d, self.string(name), 0);
                } else {
                    let mut args = vec![];
                    for arg in levels {
                        let Universe(h) = &**arg else {
                            return Err("expected a universe level".into());
                        };
                        args.push(self.level(h, scope, out));
                    }
                    // Only the closed lambda is shared, never a call result or
                    // a closure specialized with the caller's universe levels.
                    let def = &self.image.definitions[name];
                    let closed = levels.is_empty()
                        && def.levels.is_empty()
                        && matches!(&*def.body, Lambda(..));
                    out.inputs(&args);
                    out.call(Api::Global, d, self.global(name), u32::from(closed));
                }
            }
            AtLevels(body, levels) => {
                let reg = self.value(body, scope, out)?;
                let mut args = vec![];
                let mut keys = vec![];
                for (key, arg) in levels {
                    let Universe(h) = &**arg else {
                        return Err("expected a universe level".into());
                    };
                    args.push(self.level(h, scope, out));
                    keys.push(self.string(key));
                }
                out.inputs(&args);
                out.call(Api::Specialize, d, reg, self.keys(keys));
            }
            Block(body) | Argument { value: body, .. } => return self.term(body, scope, out, dest),
            Lambda(..) if self.layout.uncalled(t) => out.call(Api::Unit, d, 0, 0),
            Lambda(slots, body) => {
                let keys = slots.iter().map(|p| (!p.erased).then_some(p.key.as_str()));
                let f = self.lambda(keys, None, body, scope, out)?;
                out.call(Api::Copy, d, f, 0);
            }
            Rebuild {
                recur,
                input,
                body,
                value,
            } => {
                let arg = self.value(value, scope, out)?;
                let mapper = self.lambda([Some(input.as_str())], Some(recur), body, scope, out)?;
                out.inputs(&[arg]);
                out.call(Api::Call, d, mapper, 0);
            }
            Let(k, value, body) => {
                if self.layout.variables.contains(k) || strict(value) {
                    let reg = self.value(value, scope, out)?;
                    scope.insert(k.clone(), reg);
                }
                return self.term(body, scope, out, dest);
            }
            At(path, coords, _) => {
                return self.term(
                    &path.call(sporec_exec::coordinates(coords)),
                    scope,
                    out,
                    dest,
                );
            }
            Call(f, args) | Instantiate(f, args) => {
                let callee = self.value(f, scope, out)?;
                let slots = self.image.direct_parameters(f, accelerated);
                let mode = Convention {
                    direct: true,
                    implicit: matches!(&**t, Instantiate(..)),
                };
                let mut inputs = vec![];
                for (i, arg) in args.iter().enumerate() {
                    let keep = slots
                        .and_then(|ps| ps.get(i))
                        .is_none_or(|p| mode.sends(&self.layout, p));
                    inputs.push(if keep || strict(arg) {
                        self.value(arg, scope, out)?
                    } else {
                        self.value(&Unit.into(), scope, out)?
                    });
                }
                out.inputs(&inputs);
                if dest.is_none() && !mode.implicit {
                    out.call(Api::Tail, callee, 0, 0);
                    return Ok(());
                }
                out.call(Api::Call, d, callee, u32::from(mode.implicit));
            }
            Record(tag, fields) => {
                let name = tag.head().ok_or("expected a concrete record type")?;
                let (ty, levels) = self.specialize(tag, scope, out);
                let label = constructor(self.image, &ty, None).0;
                self.records.insert(ty);
                let mut keys = vec![self.string(name), self.string(&label)];
                let mut values = vec![];
                for (key, x) in fields.iter().chain(&self.image.case_arguments(tag)) {
                    let keep = self.layout.keeps(tag, key)
                        && !matches!(&**x, Argument { erased: true, .. });
                    if keep || strict(x) {
                        let reg = self.value(x, scope, out)?;
                        if keep {
                            keys.push(self.string(key));
                            values.push(reg);
                        }
                    }
                }
                out.inputs(&levels);
                out.inputs(&values);
                out.call(Api::Record, d, self.keys(keys), levels.len() as u32);
            }
            Select(x, key) => {
                let receiver = self.value(x, scope, out)?;
                self.select(d, receiver, key, out);
            }
            Match(x, arms) => return self.branches(x, arms, scope, out, dest),
            Meta(n) => return Err(format!("unsolved runtime variable '{n}'")),
        }
        if dest.is_none() {
            out.call(Api::Return, d, 0, 0);
        }
        Ok(())
    }

    fn select(&mut self, d: u32, receiver: u32, key: &str, out: &mut Function) {
        let done = out.label();
        let first = out.label();
        out.test(Api::Field, [d, receiver, self.string(key)], first);
        out.body.push(Inst::Jump(done));
        out.body.push(Inst::Label(first));
        for tag in self.image.types.keys() {
            if let Some(method) = self.image.method(tag, key) {
                let next = out.label();
                let tag = self.string(tag);
                out.test(Api::Tag, [receiver, self.keys(vec![tag]), 0], next);
                let f = out.slot();
                out.call(Api::Global, f, self.global(method), 0);
                out.inputs(&[receiver]);
                out.call(Api::Call, d, f, 0);
                out.body.push(Inst::Jump(done));
                out.body.push(Inst::Label(next));
            }
        }
        out.call(Api::Fail, self.string(&format!("missing {key}")), 0, 0);
        out.body.push(Inst::Label(done));
    }

    fn branches(
        &mut self,
        subject: &T,
        arms: &Alternatives,
        scope: &mut Scope,
        out: &mut Function,
        dest: Option<u32>,
    ) -> Result<()> {
        let mut inputs = std::collections::VecDeque::new();
        let shape;
        let subject = if product::direct(subject).is_some() {
            shape = Shape::collect(subject, &mut inputs, &self.layout);
            let leaves = inputs.iter().map(|x| (out.slot(), x)).collect::<Vec<_>>();
            Subject::Direct(&shape, leaves)
        } else {
            Subject::Stored(self.value(subject, scope, out)?)
        };
        let done = out.label();
        for (arm, body) in arms {
            let pat = &arm.pattern;
            let mut inner = scope.clone();
            let fail = out.label();
            if !matches!(pat, Pat::Any) {
                match &subject {
                    Subject::Direct(shape, leaves) => {
                        self.direct(shape, leaves, pat, &mut inner, out, fail)?
                    }
                    Subject::Stored(i) => self.pattern(*i, pat, &mut inner, out, fail),
                }
            }
            for (pattern, test) in &arm.guards {
                let value = self.value(test, &mut inner, out)?;
                self.pattern(value, pattern, &mut inner, out, fail);
            }
            self.term(body, &mut inner, out, dest)?;
            out.body.push(Inst::Jump(done));
            out.body.push(Inst::Label(fail));
        }
        out.call(Api::Fail, self.string("no arm covers this value"), 0, 0);
        out.body.push(Inst::Label(done));
        Ok(())
    }

    fn direct(
        &mut self,
        shape: &Shape,
        leaves: &[(u32, &T)],
        pat: &Pat,
        scope: &mut Scope,
        out: &mut Function,
        fail: u32,
    ) -> Result<()> {
        if let (Shape::Product(parts), Pat::Record(_, fields)) = (shape, pat) {
            for (part, (_, p)) in parts.iter().zip(fields) {
                self.direct(part, leaves, p, scope, out, fail)?;
            }
        } else {
            let reg = self.force(shape, leaves, scope, out)?;
            self.pattern(reg, pat, scope, out, fail);
        }
        Ok(())
    }

    fn force(
        &mut self,
        shape: &Shape,
        leaves: &[(u32, &T)],
        scope: &Scope,
        out: &mut Function,
    ) -> Result<u32> {
        match shape {
            Shape::Leaf(i) => {
                // A later arm must reuse the prefix evaluated by a failed arm.
                let (slot, t) = leaves[*i];
                let init = out.label();
                let done = out.label();
                out.test(Api::Ready, [slot, 0, 0], init);
                out.body.push(Inst::Jump(done));
                out.body.push(Inst::Label(init));
                self.term(t, &mut scope.clone(), out, Some(slot))?;
                out.body.push(Inst::Label(done));
                Ok(slot)
            }
            Shape::Product(parts) => {
                let tag = self.string("#tuple");
                let mut keys = vec![tag, tag];
                let mut args = vec![];
                for (i, part) in parts.iter().enumerate() {
                    keys.push(self.string(&i.to_string()));
                    args.push(self.force(part, leaves, scope, out)?);
                }
                out.inputs(&args);
                let reg = out.slot();
                out.call(Api::Record, reg, self.keys(keys), 0);
                Ok(reg)
            }
        }
    }

    fn pattern(&mut self, reg: u32, pat: &Pat, scope: &mut Scope, out: &mut Function, fail: u32) {
        match pat {
            Pat::Never => out.body.push(Inst::Jump(fail)),
            Pat::Any => {}
            Pat::Bind(k) => {
                scope.insert(k.clone(), reg);
            }
            Pat::Bool(b) => out.test(Api::IsBool, [reg, u32::from(*b), 0], fail),
            Pat::Integer(n) => out.test(Api::IsInt, [reg, self.string(&n.to_string()), 0], fail),
            Pat::Record(name, fields) => {
                let mut tags = vec![self.string(name)];
                for (tag, parents) in &self.image.parents {
                    if parents.contains(name) {
                        tags.push(self.string(tag));
                    }
                }
                out.test(Api::Tag, [reg, self.keys(tags), 0], fail);
                for (key, part) in fields {
                    if matches!(part, Pat::Any)
                        || matches!(part,Pat::Bind(k) if !self.layout.variables.contains(k))
                    {
                        continue;
                    }
                    let field = out.slot();
                    out.test(Api::Field, [field, reg, self.string(key)], fail);
                    self.pattern(field, part, scope, out, fail);
                }
            }
        }
    }
}

enum Subject<'a> {
    Stored(u32),
    Direct(&'a Shape, Vec<(u32, &'a T)>),
}

fn level_keys(t: &T, keys: &mut BTreeSet<String>) {
    if let Universe(h) = &**t {
        keys.extend(h.1.keys().cloned());
    }
    t.map(&mut |x| {
        level_keys(x, keys);
        x.clone()
    });
}

fn strict(t: &T) -> bool {
    matches!(&**t, Argument { execute: true, .. })
}
