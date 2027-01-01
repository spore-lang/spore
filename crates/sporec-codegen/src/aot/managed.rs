//! Lift closures and lower checked terms to native control flow over the
//! runtime's value ABI. No compiler IR is needed by a linked application.
mod emit;
mod labels;
mod web;
use super::Result;
use serde::Serialize;
use spore_rt::aot::{self, Api, Data, Entry};
use sporec_exec::{Convention, Host, constructor};
use sporec_typeck::{
    Layout,
    core::{Alternatives, Form::*, Image, Pat, T},
    platform::{Abi, CONNECTION, CheckedImage, Signature},
};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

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
        matches!(
            self.data.entry,
            Entry::Console | Entry::Stdout | Entry::Worker(_) | Entry::Basic { .. }
        )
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

#[derive(Clone, Copy, Serialize)]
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

// Only literal construction may share data. In particular, retaining a
// computed field can keep arbitrarily large call results alive until exit.
fn literal(image: &Image, t: &T) -> bool {
    match &**t {
        Unit | Bool(_) | Integer(_) | Natural(_) | ByteArray(_) | Text(_) | Rational(_)
        | Scalar(_) | MachineInt(_) | Float(_) => true,
        Argument {
            value,
            execute: false,
            ..
        } => literal(image, value),
        Record(tag, fields) => {
            let Nominal(name, _) = &**tag else {
                return false;
            };
            !name.starts_with("task.")
                && !matches!(name.as_str(), "builtin.Ref" | "builtin.HostHandle")
                && fields
                    .iter()
                    .chain(&image.case_arguments(tag))
                    .all(|(_, value)| literal(image, value))
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct GlobalSlot {
    id: u32,
    share: bool,
}

struct Lower<'a> {
    image: &'a Image,
    layout: Layout,
    host: Option<&'a str>,
    globals: BTreeMap<String, GlobalSlot>,
    strings: Scope,
    records: BTreeMap<T, labels::Origin>,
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

pub enum TestPlan {
    Run(Box<Program>),
    Rejected(Vec<(String, String)>),
}

pub fn tests(image: &Image, cases: &[(&str, &str)]) -> Result<TestPlan> {
    if cases.is_empty() {
        return Err("no test_ functions found".into());
    }
    let entries = cases
        .iter()
        .map(|&(name, entry)| (name, sporec_exec::test_entry(image, entry).map(|()| entry)))
        .collect::<Vec<_>>();
    let mut lower = Lower::empty(image, Entry::Tests(vec![]), None);
    let mut suite = Vec::with_capacity(entries.len());
    lower.test_group(&entries, &mut suite)?;
    if lower.program.functions.is_empty() {
        return Ok(TestPlan::Rejected(
            suite
                .into_iter()
                .filter_map(|(name, result)| result.err().map(|error| (name, error)))
                .collect(),
        ));
    }
    lower.program.data.entry = Entry::Tests(suite);
    Ok(TestPlan::Run(Box::new(lower.program)))
}

pub fn project(checked: &CheckedImage, entry: Entry) -> Result<Program> {
    if !matches!(
        entry,
        Entry::Console | Entry::Stdout | Entry::Worker(_) | Entry::Basic { .. }
    ) || checked.exports().get("run") != Some(&Signature::runtime([], Abi::Int))
    {
        return Err("expected a CLI run export".into());
    }
    Ok(Lower::new(checked.image(), CONNECTION, entry, Some(checked.host()))?.program)
}

impl<'a> Lower<'a> {
    fn empty(image: &'a Image, mode: Entry, host: Option<&'a str>) -> Self {
        Self {
            image,
            layout: Layout::default(),
            host,
            globals: BTreeMap::new(),
            strings: Scope::new(),
            records: BTreeMap::new(),
            pending: vec![],
            program: Program {
                data: Data {
                    entry: mode,
                    strings: vec![],
                    keys: vec![],
                    functions: vec![],
                    byte_arrays: vec![],
                    view: Default::default(),
                },
                functions: vec![],
            },
        }
    }

    fn new(image: &'a Image, entry: &str, mode: Entry, host: Option<&'a str>) -> Result<Self> {
        let mut lower = Self::empty(image, mode, host);
        lower.layout = sporec_exec::executable_layout(image, entry, accelerated)?;
        lower.global(entry);
        lower.compile()?;
        Ok(lower)
    }

    /// A field demanded by one test can make an erased axiom in a different
    /// test live. In that case split the group, keeping the generated globals
    /// of different layouts separate even though they share a single binary.
    fn test_group(
        &mut self,
        cases: &[(&str, Result<&str>)],
        suite: &mut Vec<(String, Result<u32>)>,
    ) -> Result<()> {
        let entries = cases
            .iter()
            .filter_map(|(_, result)| result.as_ref().ok().copied())
            .collect::<Vec<_>>();
        if !entries.is_empty() {
            match sporec_exec::executable_layout_for(self.image, &entries, accelerated) {
                Ok(layout) => self.layout = layout,
                Err(message) if cases.len() == 1 => {
                    suite.push((cases[0].0.to_owned(), Err(message)));
                    return Ok(());
                }
                Err(_) => {
                    let (left, right) = cases.split_at(cases.len() / 2);
                    self.test_group(left, suite)?;
                    return self.test_group(right, suite);
                }
            }
        }
        self.globals.clear();
        for (name, entry) in cases {
            suite.push((
                (*name).to_owned(),
                entry.clone().map(|id| self.global(id).id),
            ));
        }
        self.compile()
    }

    fn compile(&mut self) -> Result<()> {
        while let Some(name) = self.pending.pop() {
            let def = &self.image.definitions[&name];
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
                out.call(Api::Parameter, slot, self.string(&key), index);
                scope.insert(key, slot);
            }
            self.term(&def.body, &mut scope, &mut out, None)
                .map_err(|e| format!("in '{}': {e}", sporec_typeck::core::show(&name)))?;
            lower_ownership(&mut out, &self.program.data.keys);
            self.program.functions[self.globals[&name].id as usize] = out;
        }
        Ok(())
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

    fn byte_array(&mut self, bytes: &[u8]) -> u32 {
        if let Some(pos) = self
            .program
            .data
            .byte_arrays
            .iter()
            .position(|existing| existing.as_slice() == bytes)
        {
            return pos as u32;
        }
        let i = self.program.data.byte_arrays.len() as u32;
        self.program.data.byte_arrays.push(bytes.to_vec());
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

    fn global(&mut self, name: &str) -> GlobalSlot {
        if let Some(&slot) = self.globals.get(name) {
            return slot;
        }
        // Check a nested literal once per definition, not once per read.
        let def = &self.image.definitions[name];
        let slot = GlobalSlot {
            id: self.reserve(),
            share: def.levels.is_empty()
                && (matches!(&*def.body, Lambda(..)) || literal(self.image, &def.body)),
        };
        self.pending.push(name.into());
        self.globals.insert(name.into(), slot);
        slot
    }

    fn lambda<'s>(
        &mut self,
        slots: impl IntoIterator<Item = Option<&'s str>>,
        recur: Option<&str>,
        body: &T,
        outer: &Scope,
        caller: &mut Function,
        result: u32,
    ) -> Result<()> {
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
        lower_ownership(&mut out, &self.program.data.keys);
        self.program.functions[id as usize] = out;
        caller.inputs(&captures);
        caller.call(Api::Closure, result, id, 0);
        Ok(())
    }

    fn import<'n>(&self, name: &'n str) -> Option<&'n str> {
        name.strip_prefix(self.host?)?.strip_prefix('.')
    }

    fn primitive(&self, name: &str) -> bool {
        // Let the source definitions determine demands on closures
        // and elements before replacing the list traversals.
        accelerated(name)
            || matches!(
                name,
                "builtin.List.fold_left" | "builtin.List.length" | "builtin.Array.index"
            )
            || !self.image.definitions.contains_key(name)
    }

    fn binary_int(&self, f: &T) -> Option<Api> {
        let Global(name, levels) = &**f else {
            return None;
        };
        let (op, _) = aot::binary_int(name)?;
        (levels.is_empty() && self.import(name).is_none() && self.primitive(name)).then_some(op)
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

    // Inspect the two checked type arguments before erasure. The source
    // definition still determines demand and remains callable as a fallback.
    fn maps_bytes(&self, f: &T) -> bool {
        let Instantiate(target, types) = &**f else {
            return false;
        };
        if !matches!(&**target, Global(name, _) if name == "builtin.List.parallel_map") {
            return false;
        }
        let byte = self.image.whnf(&T::global("builtin.Byte"));
        types.len() == 2
            && types.iter().all(|t| {
                matches!(&*self.image.whnf(t), Nominal(n, args)
                if n == "builtin.List" && args.len() == 1 && self.image.whnf(&args[0]) == byte)
            })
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
        if dest.is_none() && matches!(&**t, Local(_)) {
            let i = self.value(t, scope, out)?;
            out.call(Api::Return, i, 0, 0);
            return Ok(());
        }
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
            Rational(r) => out.call(
                Api::Rational,
                d,
                self.string(&r.numerator().to_string()),
                self.string(&r.denominator().to_string()),
            ),
            Scalar(c) => out.call(Api::Scalar, d, u32::from(*c), 0),
            MachineInt(m) => {
                let bits = self.string(&m.bits_u64().to_string());
                out.call(Api::MachineInt, d, m.width() as u32, bits);
            }
            Float(f) => {
                let (is_f64, bits) = match *f {
                    sporec_typeck::numeric::FloatBits::F32(b) => (0u32, u64::from(b)),
                    sporec_typeck::numeric::FloatBits::F64(b) => (1u32, b),
                };
                out.call(Api::Float, d, is_f64, self.string(&bits.to_string()));
            }
            Natural(n) => out.call(Api::Nat, d, self.string(&n.to_string()), 0),
            Impossible(_) => out.call(
                Api::Fail,
                self.string("reached an eliminated empty case"),
                0,
                0,
            ),
            ByteArray(bs) => out.call(Api::ByteArray, d, self.byte_array(bs), 0),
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
                if let Some(op) = self.import(name) {
                    out.call(Api::Import, d, self.string(op), 0);
                } else if self.primitive(name) {
                    if aot::primitive(name).is_none() {
                        return Err(format!(
                            "unsupported native primitive '{}'",
                            sporec_typeck::core::show(name)
                        ));
                    }
                    self.primitive_records(name);
                    out.call(Api::Primitive, d, self.string(name), 0);
                } else {
                    let mut args = vec![];
                    for arg in levels {
                        let Universe(h) = &**arg else {
                            return Err("expected a universe level".into());
                        };
                        args.push(self.level(h, scope, out));
                    }
                    let slot = self.global(name);
                    let closed = levels.is_empty() && slot.share;
                    out.inputs(&args);
                    out.call(Api::Global, d, slot.id, u32::from(closed));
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
            Block(body) | Specialized(_, _, body) | Argument { value: body, .. } => {
                return self.term(body, scope, out, dest);
            }
            Lambda(..) if self.layout.uncalled(t) => out.call(Api::Unit, d, 0, 0),
            Lambda(slots, body) => {
                let keys = slots.iter().map(|p| (!p.erased).then_some(p.key.as_str()));
                self.lambda(keys, None, body, scope, out, d)?;
            }
            Rebuild {
                recur,
                input,
                body,
                value,
            } => {
                let arg = self.value(value, scope, out)?;
                let mapper = out.slot();
                let slots = [Some(input.as_str())];
                self.lambda(slots, Some(recur), body, scope, out, mapper)?;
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
            Call(f, args)
                if let [left, right] = args.as_slice()
                    && let Some(op) = self.binary_int(f) =>
            {
                // Only the primitive handle is elided. Evaluate each strict
                // operand once in source order before borrowing either slot.
                let x = self.value(left, scope, out)?;
                let y = self.value(right, scope, out)?;
                out.call(op, d, x, y);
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
                if !mode.implicit && self.maps_bytes(f) {
                    out.call(Api::MapBytes, d, callee, 0);
                } else if dest.is_none() && !mode.implicit {
                    out.call(Api::Tail, callee, 0, 0);
                    return Ok(());
                } else {
                    out.call(Api::Call, d, callee, u32::from(mode.implicit));
                }
            }
            Record(tag, fields) => {
                let name = tag.head().ok_or("expected a concrete record type")?;
                let (ty, levels) = self.specialize(tag, scope, out);
                let label = constructor(self.image, &ty, None).0;
                self.records.entry(ty).or_insert(labels::Origin::Source);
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
                // The field names determine the number of field slots. The
                // remaining slots supply the level arguments of the label.
                values.extend(levels);
                out.call(Api::Record, d, self.keys(keys), self.keys(values));
            }
            Select(x, key) => {
                let receiver = self.value(x, scope, out)?;
                self.select(d, receiver, &key.name, out);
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
        // Lower only the field refinements retained by demand analysis.
        if let Some(targets) = self.layout.projections.get(key).cloned() {
            for (tag, method) in targets {
                let next = out.label();
                let tag = self.string(&tag);
                out.test(Api::Tag, [receiver, self.keys(vec![tag]), 0], next);
                let f = out.slot();
                out.call(Api::Global, f, self.global(&method).id, 0);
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
        let subject = self.value(subject, scope, out)?;
        let done = out.label();
        for (arm, body) in arms {
            let mut inner = scope.clone();
            let fail = out.label();
            self.pattern(subject, &arm.pattern, &mut inner, out, fail);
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

    fn pattern(&mut self, reg: u32, pat: &Pat, scope: &mut Scope, out: &mut Function, fail: u32) {
        match pat {
            Pat::Never => out.body.push(Inst::Jump(fail)),
            Pat::Any => {}
            Pat::Bind(k) => {
                scope.insert(k.clone(), reg);
            }
            Pat::Bool(b) => out.test(Api::IsBool, [reg, u32::from(*b), 0], fail),
            Pat::Integer(n) => out.test(Api::IsInt, [reg, self.string(&n.to_string()), 0], fail),
            Pat::MachineInt(m) => {
                let bits = self.string(&m.bits_u64().to_string());
                out.test(Api::IsMachineInt, [reg, m.width() as u32, bits], fail);
            }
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

fn inst_def(inst: &Inst) -> Option<u32> {
    match *inst {
        Inst::Call(op, [d, _, _], _) => match op {
            Api::IntAdd
            | Api::IntSubtract
            | Api::IntMultiply
            | Api::IntDivide
            | Api::IntRemainder
            | Api::IntSame
            | Api::IntLe
            | Api::IntGe
            | Api::IntLt
            | Api::IntGt
            | Api::Unit
            | Api::Bool
            | Api::Int
            | Api::Nat
            | Api::Text
            | Api::Type
            | Api::Level
            | Api::Parameter
            | Api::Specialize
            | Api::Arg
            | Api::Capture
            | Api::Copy
            | Api::Closure
            | Api::Recur
            | Api::Primitive
            | Api::Import
            | Api::Global
            | Api::Call
            | Api::Record
            | Api::Field
            | Api::MapBytes
            | Api::Rational
            | Api::Scalar
            | Api::MachineInt
            | Api::Float
            | Api::ByteArray => Some(d),
            Api::Push
            | Api::Tail
            | Api::Return
            | Api::Tag
            | Api::IsBool
            | Api::IsInt
            | Api::IsMachineInt
            | Api::Fail
            | Api::Drop => None,
        },
        Inst::Jump(_) | Inst::Label(_) => None,
    }
}

fn inst_reads(inst: &Inst, keys: &[Vec<u32>], out: &mut Vec<u32>) {
    out.clear();
    let Inst::Call(op, [a, b, c], _) = *inst else {
        return;
    };
    match op {
        Api::IntAdd
        | Api::IntSubtract
        | Api::IntMultiply
        | Api::IntDivide
        | Api::IntRemainder
        | Api::IntSame
        | Api::IntLe
        | Api::IntGe
        | Api::IntLt
        | Api::IntGt => {
            out.push(b);
            out.push(c);
        }
        Api::Specialize | Api::Copy | Api::Call | Api::Field | Api::MapBytes => out.push(b),
        Api::Push
        | Api::Tail
        | Api::Return
        | Api::Tag
        | Api::IsBool
        | Api::IsInt
        | Api::IsMachineInt => out.push(a),
        Api::Record => out.extend_from_slice(&keys[c as usize]),
        Api::Unit
        | Api::Bool
        | Api::Int
        | Api::Nat
        | Api::Text
        | Api::Type
        | Api::Level
        | Api::Parameter
        | Api::Arg
        | Api::Capture
        | Api::Closure
        | Api::Recur
        | Api::Primitive
        | Api::Import
        | Api::Global
        | Api::Fail
        | Api::Rational
        | Api::Scalar
        | Api::MachineInt
        | Api::Float
        | Api::ByteArray
        | Api::Drop => {}
    }
}

fn is_terminator(inst: &Inst) -> bool {
    matches!(
        inst,
        Inst::Jump(_) | Inst::Call(Api::Return | Api::Tail | Api::Fail, ..)
    )
}

/// Inserts `Api::Drop` and last-use move flags (`Push`/`Copy` with `take=1`)
/// using backward liveness so uniquely owned values retain `RC == 1`.
fn lower_ownership(func: &mut Function, keys: &[Vec<u32>]) {
    let n = func.body.len();
    if n == 0 {
        return;
    }
    let mut label_pos = vec![0usize; func.labels as usize];
    for (i, inst) in func.body.iter().enumerate() {
        if let Inst::Label(id) = *inst {
            label_pos[id as usize] = i;
        }
    }

    let mut reachable = vec![false; n];
    let mut stack = vec![0usize];
    while let Some(i) = stack.pop() {
        if reachable[i] {
            continue;
        }
        reachable[i] = true;
        match func.body[i] {
            Inst::Jump(lbl) => stack.push(label_pos[lbl as usize]),
            Inst::Call(Api::Return | Api::Tail | Api::Fail, ..) => {}
            Inst::Call(_, _, fail) => {
                if let Some(lbl) = fail {
                    stack.push(label_pos[lbl as usize]);
                }
                if i + 1 < n {
                    stack.push(i + 1);
                }
            }
            Inst::Label(_) => {
                if i + 1 < n {
                    stack.push(i + 1);
                }
            }
        }
    }

    let mut live_in = vec![BTreeSet::new(); n];
    let mut reads = Vec::new();
    let mut candidate = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for i in (0..n).rev() {
            if !reachable[i] {
                continue;
            }
            candidate.clear();
            match func.body[i] {
                Inst::Label(_) => {
                    if i + 1 < n {
                        candidate.extend(live_in[i + 1].iter().copied());
                    }
                }
                Inst::Jump(lbl) => {
                    candidate.extend(live_in[label_pos[lbl as usize]].iter().copied());
                }
                Inst::Call(Api::Return | Api::Tail | Api::Fail, ..) => {
                    inst_reads(&func.body[i], keys, &mut reads);
                    candidate.extend(reads.iter().copied());
                }
                Inst::Call(_, _, fail) => {
                    if i + 1 < n {
                        candidate.extend(live_in[i + 1].iter().copied());
                    }
                    if let Some(d) = inst_def(&func.body[i]) {
                        candidate.remove(&d);
                    }
                    if let Some(lbl) = fail {
                        candidate.extend(live_in[label_pos[lbl as usize]].iter().copied());
                    }
                    inst_reads(&func.body[i], keys, &mut reads);
                    candidate.extend(reads.iter().copied());
                }
            }
            if candidate != live_in[i] {
                live_in[i].clone_from(&candidate);
                changed = true;
            }
        }
    }

    let mut label_preds = vec![Vec::new(); func.labels as usize];
    for (i, inst) in func.body.iter().enumerate() {
        if !reachable[i] {
            continue;
        }
        match *inst {
            Inst::Jump(lbl) => label_preds[lbl as usize].push(i),
            Inst::Call(_, _, fail) => {
                if let Some(lbl) = fail {
                    label_preds[lbl as usize].push(i);
                }
                if !is_terminator(inst)
                    && let Some(Inst::Label(lbl)) = func.body.get(i + 1)
                {
                    label_preds[*lbl as usize].push(i);
                }
            }
            Inst::Label(_) => {
                if let Some(Inst::Label(lbl)) = func.body.get(i + 1) {
                    label_preds[*lbl as usize].push(i);
                }
            }
        }
    }

    let empty = BTreeSet::new();
    let mut new_body = Vec::with_capacity(n);
    for i in 0..n {
        let inst = func.body[i];
        if !reachable[i] {
            new_body.push(inst);
            continue;
        }
        let next_live = if i + 1 < n { &live_in[i + 1] } else { &empty };
        match inst {
            Inst::Label(lbl) => {
                new_body.push(Inst::Label(lbl));
                let mut dead = BTreeSet::new();
                for &p in &label_preds[lbl as usize] {
                    for &s in &live_in[p] {
                        if !live_in[i].contains(&s) {
                            dead.insert(s);
                        }
                    }
                }
                for s in dead {
                    new_body.push(Inst::Call(Api::Drop, [s, 0, 0], None));
                }
            }
            Inst::Jump(_) | Inst::Call(Api::Return | Api::Tail | Api::Fail, ..) => {
                new_body.push(inst);
            }
            Inst::Call(Api::Push, [slot, 0, 0], None) => {
                let take = u32::from(!next_live.contains(&slot));
                new_body.push(Inst::Call(Api::Push, [slot, take, 0], None));
            }
            Inst::Call(Api::Copy, [d, src, 0], None) => {
                let moved = !next_live.contains(&src) && d != src;
                new_body.push(Inst::Call(Api::Copy, [d, src, u32::from(moved)], None));
                let mut dead = BTreeSet::new();
                if !next_live.contains(&d) {
                    dead.insert(d);
                }
                for &s in &live_in[i] {
                    if !(next_live.contains(&s) || moved && s == src) {
                        dead.insert(s);
                    }
                }
                for s in dead {
                    new_body.push(Inst::Call(Api::Drop, [s, 0, 0], None));
                }
            }
            Inst::Call(..) => {
                let def = inst_def(&inst);
                new_body.push(inst);
                let mut dead = BTreeSet::new();
                if let Some(d) = def
                    && !next_live.contains(&d)
                {
                    dead.insert(d);
                }
                for &s in &live_in[i] {
                    if !next_live.contains(&s) {
                        dead.insert(s);
                    }
                }
                for s in dead {
                    new_body.push(Inst::Call(Api::Drop, [s, 0, 0], None));
                }
            }
        }
    }
    func.body = new_body;
}

#[test]
fn identity_closure_needs_only_its_result_and_parameter_slots() {
    use sporec_typeck::core::Slot;
    let image = Image::default();
    let mut lower = Lower::empty(&image, Entry::Script(aot::Script::Value), None);
    let identity = T::local("x").lambda(&[Slot::new("x", T::builtin("Int"))]);
    let mut outer = Function::default();
    lower
        .term(&identity, &mut Scope::new(), &mut outer, None)
        .unwrap();
    assert_eq!(outer.slots, 1);
    assert_eq!(lower.program.functions[0].slots, 1);
}

#[test]
fn direct_integer_calls_do_not_stage_inputs_or_build_closures() {
    use sporec_typeck::core::Definition;
    let mut image = Image::default();
    let op = Global("builtin.Int.subtract".into(), vec![]).into();
    let args = vec![Integer(7.into()).into(), Integer(3.into()).into()];
    image.definitions.insert(
        "main".into(),
        Definition {
            body: Call(op, args).into(),
            ty: Nominal("builtin.Int".into(), vec![]).into(),
            levels: vec![],
        },
    );
    let program = Lower::new(&image, "main", Entry::Script(aot::Script::Value), None)
        .unwrap()
        .program;
    assert!(!program.functions[0].body.iter().any(|ins| matches!(
        ins,
        Inst::Call(Api::Primitive | Api::Push | Api::Call | Api::Tail, ..)
    )));
}
