//! Private, same-build calling convention. Generated functions own control
//! flow; only the runtime knows the representation or lifetime of a Value.
mod parallel;
mod primitives;
mod records;
use super::{Hint, Label, Next, Node, Result, Runtime, Value};
pub use primitives::primitive;
use serde::{Deserialize, Serialize};
use std::rc::Rc;

pub mod text;
pub mod web;

#[derive(Serialize, Deserialize)]
pub enum Script {
    Value,
    Function,
    #[cfg(unix)]
    FileRead,
}

#[derive(Serialize, Deserialize)]
pub enum Entry {
    Script(Script),
    Console,
    Stdout,
    Basic {
        read: bool,
        output_file: bool,
        terminal: bool,
        exec: Option<(usize, String)>,
    },
    Tests(Vec<(String, Result<u32>)>),
    Worker(Vec<u8>),
}

#[derive(Serialize, Deserialize)]
pub struct Data {
    pub entry: Entry,
    pub strings: Vec<String>,
    pub keys: Vec<Vec<u32>>,
    pub view: super::display::View,
    pub functions: Vec<Function>,
}

#[derive(Serialize, Deserialize)]
pub struct Function {
    pub offset: usize,
    pub slots: usize,
}

pub fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    postcard::to_allocvec(value).map_err(|e| e.to_string())
}

// String indices are local to a program. Share immutable values, never the
// results of calling a primitive (which can allocate or mutate a reference).
#[derive(Default)]
pub(super) struct Constants {
    integers: Vec<Option<Value>>,
    primitives: Vec<Option<Value>>,
}

impl Data {
    fn text(&self, i: u32) -> &str {
        &self.strings[i as usize]
    }

    fn constant(
        &self,
        slots: &mut Vec<Option<Value>>,
        i: u32,
        build: impl FnOnce(&str) -> Result<Value>,
    ) -> Result<Value> {
        if slots.is_empty() {
            slots.resize(self.strings.len(), None);
        }
        let slot = &mut slots[i as usize];
        if let Some(value) = slot {
            return Ok(value.clone());
        }
        let value = build(self.text(i))?;
        *slot = Some(value.clone());
        Ok(value)
    }
}

#[derive(Clone, Copy)]
pub struct Program {
    pub data: &'static Data,
    pub invoke: fn(usize, &mut Frame<'_>),
    pub request: fn(&mut Runtime, &str, Vec<Value>) -> Result<Value>,
}

impl Program {
    /// Each test starts with fresh cells and no platform bindings.
    pub fn test(self, id: u32) -> Result<bool> {
        let mut vm = Runtime {
            program: Some(self),
            ..Runtime::default()
        };
        let function = vm.call(compiled(id, vec![]), vec![])?;
        vm.call(function, vec![])?.as_bool()
    }

    pub fn start(self, vm: &mut Runtime) -> Result<Value> {
        if matches!(self.data.entry, Entry::Tests(_)) {
            return Err("test suites have no main entry".into());
        }
        vm.program = Some(self);
        vm.closed_functions.clear();
        vm.constants = Constants::default();
        let root = vm.call(compiled(0, vec![]), vec![])?;
        match self.data.entry {
            Entry::Script(Script::Value) => Ok(root),
            Entry::Script(Script::Function) => vm.call(root, vec![]),
            #[cfg(unix)]
            Entry::Script(Script::FileRead) => vm.call(root, vec![super::file::capability()]),
            Entry::Console | Entry::Stdout | Entry::Worker(_) | Entry::Basic { .. } => {
                vm.call(root.required("run")?, vec![])
            }
            Entry::Tests(_) => unreachable!(),
        }
    }

    pub fn render(self, value: &Value) -> Result<String> {
        let view = &self.data.view;
        value.render_with(
            view.root.instantiate(&Hint::default(), &Label::from("")),
            view,
        )
    }
}

fn compiled(id: u32, env: Vec<Value>) -> Value {
    Value(Rc::new(Node::Compiled(id, env)))
}

// Only empty vectors move between calls. Bound both the number of idle
// frames and their capacity so one unusually large function or deep call
// cannot permanently inflate a long-lived runtime.
#[derive(Default)]
pub(super) struct Scratch {
    records: records::Records,
    locals: Vec<Vec<Option<Value>>>,
    arguments: Vec<Vec<Value>>,
}

fn recycle<T>(pool: &mut Vec<Vec<T>>, mut values: Vec<T>) {
    if pool.len() < 32 && (1..=256).contains(&values.capacity()) {
        values.clear();
        pool.push(values);
    }
}

pub struct Frame<'a> {
    vm: &'a mut Runtime,
    data: &'static Data,
    env: &'a [Value],
    args: Vec<Value>,
    slots: Vec<Option<Value>>,
    inputs: Vec<Value>,
    result: Option<Result<Next>>,
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        let scratch = &mut self.vm.scratch;
        recycle(&mut scratch.arguments, std::mem::take(&mut self.args));
        scratch.records.release(self.slots.drain(..));
        recycle(&mut scratch.locals, std::mem::take(&mut self.slots));
        recycle(&mut scratch.arguments, std::mem::take(&mut self.inputs));
    }
}

pub(super) fn call(vm: &mut Runtime, id: u32, env: &[Value], args: Vec<Value>) -> Result<Next> {
    let program = vm.program.ok_or("no compiled program")?;
    let f = &program.data.functions[id as usize];
    let mut slots = vm.scratch.locals.pop().unwrap_or_default();
    slots.resize(f.slots, None);
    let mut frame = Frame {
        vm,
        data: program.data,
        env,
        args,
        slots,
        inputs: vec![],
        result: None,
    };
    loop {
        (program.invoke)(f.offset, &mut frame);
        match frame.result.take().ok_or("missing native result")?? {
            // A function id alone does not identify a closure. Only a closed
            // self call can start over without replacing the environment.
            Next::Tail(target, inputs) if env.is_empty() && is_closed_call(&target, id) => {
                frame.inputs = std::mem::replace(&mut frame.args, inputs);
                frame.inputs.clear();
                frame
                    .vm
                    .scratch
                    .records
                    .release(frame.slots.iter_mut().map(Option::take));
            }
            next => return Ok(next),
        }
    }
}

fn is_closed_call(target: &Value, id: u32) -> bool {
    matches!(&*target.0, Node::Compiled(next, captures) if *next == id && captures.is_empty())
}

impl Frame<'_> {
    fn get(&self, i: u32) -> &Value {
        self.slots[i as usize]
            .as_ref()
            .expect("initialized native local")
    }
    fn take_local(&mut self, i: u32) -> Value {
        self.slots[i as usize]
            .take()
            .expect("initialized native local")
    }
    fn put(&mut self, i: u32, value: Value) -> Result<bool> {
        self.slots[i as usize] = Some(value);
        Ok(true)
    }
    fn text(&self, i: u32) -> &'static str {
        self.data.text(i)
    }
    fn integer(&mut self, i: u32) -> Result<Value> {
        self.data
            .constant(&mut self.vm.constants.integers, i, Value::decimal)
    }
    fn prepare_inputs(&mut self) {
        if self.inputs.capacity() == 0 {
            self.inputs = self.vm.scratch.arguments.pop().unwrap_or_default();
        }
    }

    // Keep the move/clone branch inside the argument loop and specialize
    // projection at the two service entries, where the last-use flag is known.
    #[inline(always)]
    fn push(&mut self, i: u32, consume: bool) {
        let value = if consume {
            self.take_local(i)
        } else {
            self.get(i).clone()
        };
        self.inputs.push(value);
    }

    #[inline(always)]
    fn project(&mut self, d: u32, i: u32, key: u32, last: bool) -> Result<bool> {
        let field = self.get(i).field(self.text(key));
        if last {
            self.vm
                .scratch
                .records
                .release(std::iter::once(self.slots[i as usize].take()));
        }
        match field {
            Some(v) => self.put(d, v),
            None => Ok(false),
        }
    }

    fn take(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.inputs)
    }
    fn pairs(&mut self, keys: u32) -> Vec<(&'static str, Value)> {
        let values = self.take();
        self.data.keys[keys as usize]
            .iter()
            .map(|&k| self.text(k))
            .zip(values)
            .collect()
    }
}

pub type Service = extern "C" fn(&mut Frame<'_>, u32, u32, u32) -> i32;

// Keep the ABI index and function pointer in one declaration. No instruction
// stream or opcode dispatcher is linked into the application.
macro_rules! services {
    // Both calling conventions use the same arithmetic, including unwrapping
    // refined operands. Keep the existing service indices by appending these.
    (integers { $($api:ident($op:ident, $a:ident, $b:ident) => $fast:expr, $value:expr;)* } $($rest:tt)*) => {
        $(
            fn $op(left: &Value, right: &Value) -> Result<Value> {
                use super::integer::Int::Small;
                let (a,b) = (left.operand()?, right.operand()?);
                if let (Small($a,_), Small($b,_)) = (a,b)
                    && let Some(value) = $fast
                {
                    return Ok(value);
                }
                let ($a,$b) = (a.big(),b.big());
                Ok($value)
            }
        )*
        pub fn binary_int(name: &str) -> Option<(Api, super::Code)> {
            Some(match name {
                $(concat!("builtin.Int.", stringify!($op)) => (
                    Api::$api,
                    |_, _, args| Ok(Next::Done($op(&args[0], &args[1])?)),
                ),)*
                _ => return None,
            })
        }
        services! {
            $($rest)*
            $($api(s,d,x,y) { s.put(d, $op(s.get(x), s.get(y))?) })*
        }
    };
    ($($name:ident($s:ident, $x:ident, $y:ident, $z:ident) $body:block)*) => {
        #[derive(Clone, Copy, Serialize, Deserialize)]
        #[repr(u32)]
        pub enum Api { $($name),* }
        pub static SERVICES: &[Service] = &[$({
            extern "C" fn service($s: &mut Frame<'_>, $x:u32, $y:u32, $z:u32) -> i32 {
                fn apply($s: &mut Frame<'_>, $x:u32, $y:u32, $z:u32) -> Result<bool> $body
                match apply($s, $x, $y, $z) {
                    Ok(ok) => i32::from(ok),
                    Err(error) => {
                        $s.result = Some(Err(error));
                        -1
                    }
                }
            }
            service
        }),*];
    };
}

services! {
    integers {
        IntAdd(add, x, y) => x.checked_add(*y).map(Value::small_int), Value::int(x + y);
        IntSubtract(subtract, x, y) => x.checked_sub(*y).map(Value::small_int), Value::int(x - y);
        IntMultiply(multiply, x, y) => x.checked_mul(*y).map(Value::small_int), Value::int(x * y);
        IntDivide(divide, x, y) => x.checked_div_euclid(*y).map(Value::small_int), Value::int(super::divide(x, y)?.0);
        IntRemainder(remainder, x, y) => x.checked_rem_euclid(*y).map(Value::small_int), Value::int(super::divide(x, y)?.1);
        IntSame(same, x, y) => Some(Value::boolean(x == y)), Value::boolean(x == y);
        IntLe(le, x, y) => Some(Value::boolean(x <= y)), Value::boolean(x <= y);
        IntGe(ge, x, y) => Some(Value::boolean(x >= y)), Value::boolean(x >= y);
        IntLt(lt, x, y) => Some(Value::boolean(x < y)), Value::boolean(x < y);
        IntGt(gt, x, y) => Some(Value::boolean(x > y)), Value::boolean(x > y);
    }
    Unit(s,d,_y,_z) { s.put(d, Value::unit()) }
    Bool(s,d,b,_z) { s.put(d, Value::boolean(b != 0)) }
    Int(s,d,n,_z) {
        let value = s.integer(n)?;
        s.put(d, value)
    }
    Nat(s,d,n,_z) { s.put(d, Value::natural(s.text(n).parse().map_err(|_| "invalid natural")?)) }
    Text(s,d,n,_z) { s.put(d, Value::text(s.text(n))) }
    Type(s,d,n,_z) {
        let label = Label::new(s.text(n), s.take());
        s.put(d, Value::ty(label))
    }
    Level(s,d,n,keys) {
        let parts = s.pairs(keys);
        let offsets = parts.iter().map(|(n,v)| (v,*n)).collect::<Vec<_>>();
        s.put(d, Value::level(s.text(n), &offsets))
    }
    Parameter(s,d,n,i) {
        s.put(d, s.args.get(i as usize).cloned().unwrap_or_else(|| Value::parameter(s.text(n))))
    }
    Specialize(s,d,i,keys) {
        let subst = s.pairs(keys);
        s.put(d, s.get(i).at_levels(&subst))
    }
    Args(s,d,keys,_z) {
        // Arguments are bound once, in ascending source order. Removing in
        // reverse leaves every lower index intact, including sparse layouts.
        let indices = &s.data.keys[keys as usize];
        let slots = &mut s.slots[d as usize..][..indices.len()];
        for (slot, &i) in slots.iter_mut().zip(indices).rev() {
            *slot = Some(s.args.swap_remove(i as usize));
        }
        Ok(true)
    }
    Capture(s,d,i,_z) { s.put(d, s.env[i as usize].clone()) }
    Copy(s,d,i,_z) { s.put(d, s.get(i).clone()) }
    Push(s,i,consume,_z) {
        s.prepare_inputs();
        s.push(i, consume != 0);
        Ok(true)
    }
    Closure(s,d,id,_z) {
        let captures = s.take();
        s.put(d, compiled(id, captures))
    }
    Recur(s,d,id,_z) { s.put(d, compiled(id, s.env.to_vec())) }
    Primitive(s,d,key,_z) {
        let value = s.data.constant(&mut s.vm.constants.primitives, key, |name| {
            Ok(Value::primitive(primitive(name).ok_or("unknown primitive")?))
        })?;
        s.put(d, value)
    }
    Import(s,d,key,_z) {
        s.put(d, Value::closure(|vm,env,args| {
            let request = vm.program.ok_or("no compiled program")?.request;
            request(vm, env[0].as_str()?, args).map(Next::Done)
        },vec![Value::text(s.text(key))]))
    }
    Global(s,d,id,closed) {
        if closed != 0 {
            if s.vm.closed_functions.is_empty() {
                s.vm.closed_functions.resize(s.data.functions.len(), None);
            }
            if let Some(f) = &s.vm.closed_functions[id as usize] {
                return s.put(d, f.clone());
            }
        }
        let args = s.take();
        let result = s.vm.call(compiled(id,vec![]),args)?;
        if closed != 0 {
            s.vm.closed_functions[id as usize] = Some(result.clone());
        }
        s.put(d,result)
    }
    Call(s,d,i,implicit) {
        let f = s.get(i).clone();
        let args = s.take();
        let value = if implicit != 0 { s.vm.instantiate(f,args)? } else { s.vm.call(f,args)? };
        s.put(d,value)
    }
    // Both exits transfer the local to the result before releasing the frame.
    Tail(s,i,_y,_z) {
        s.result = Some(Ok(Next::Tail(s.take_local(i),s.take())));
        Ok(true)
    }
    Return(s,i,_y,_z) {
        s.result = Some(Ok(Next::Done(s.take_local(i))));
        Ok(true)
    }
    Record(s,d,keys,slots) {
        let (&[tag, label], names) = s.data.keys[keys as usize]
            .split_first_chunk().expect("native record tag and label");
        let (values, levels) = s.data.keys[slots as usize].split_at(names.len());
        let label = Label::new(s.text(label), levels.iter().map(|&i| s.get(i).clone()).collect());
        let data = s.data;
        let slots = &s.slots;
        let fields = names.iter().zip(values).map(|(&k, &i)| {
            (data.text(k), slots[i as usize].as_ref().expect("native field").clone())
        });
        let value = s.vm.scratch.records.construct(data.text(tag), label, fields);
        s.put(d, value)
    }
    Field(s,d,i,key) { s.project(d, i, key, false) }
    Tag(s,i,keys,_z) { Ok(s.data.keys[keys as usize].iter().any(|&k| s.get(i).tag() == Some(s.text(k)))) }
    IsBool(s,i,b,_z) { Ok(s.get(i).is_bool(b != 0)) }
    IsInt(s,i,n,_z) {
        let pattern = s.integer(n)?;
        Ok(s.get(i).integer()? == pattern.integer()?)
    }
    Fail(s,msg,_y,_z) { Err(s.text(msg).into()) }
    MapBytes(s,d,i,_z) {
        let f = s.get(i).clone();
        let args = s.take();
        let result = parallel::map(s.vm, f, args)?;
        s.put(d, result)
    }
    Rational(s,d,num,den) {
        let n = s.text(num).parse().map_err(|_| "invalid rational numerator")?;
        let d_val = s.text(den).parse().map_err(|_| "invalid rational denominator")?;
        let r = super::rational::Rational::from_parts(n, d_val).ok_or("invalid rational denominator")?;
        s.put(d, Value::rational_val(r))
    }
    Scalar(s,d,code,_z) {
        let c = char::from_u32(code).ok_or("invalid scalar")?;
        s.put(d, Value::scalar(c))
    }
    MachineInt(s,d,tag,bits) {
        let width = super::machine_int::Width::from_tag(tag).ok_or("invalid width tag")?;
        let raw: u64 = s.text(bits).parse().map_err(|_| "invalid machine int bits")?;
        s.put(d, Value::machine_int_val(width.from_bits(raw)))
    }
    Float(s,d,is_f64,bits) {
        let val = if is_f64 == 0 {
            let b: u32 = s.text(bits).parse().map_err(|_| "invalid f32 bits")?;
            super::float::FloatBits::F32(b)
        } else {
            let b: u64 = s.text(bits).parse().map_err(|_| "invalid f64 bits")?;
            super::float::FloatBits::F64(b)
        };
        s.put(d, Value::float_val(val))
    }
    IsMachineInt(s,i,tag,bits) {
        let width = super::machine_int::Width::from_tag(tag).ok_or("invalid width tag")?;
        let raw: u64 = s.text(bits).parse().map_err(|_| "invalid machine int bits")?;
        Ok(s.get(i).machine_int()? == width.from_bits(raw))
    }
    LastField(s,d,i,key) { s.project(d, i, key, true) }
    Inputs(s,keys,moves,_z) {
        let slots = &s.data.keys[keys as usize];
        s.prepare_inputs();
        s.inputs.reserve(slots.len());
        let mut mask = moves;
        for &i in slots {
            s.push(i, mask & 1 != 0);
            mask >>= 1;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    #[test]
    fn a_literal_pool_entry_is_interpreted_at_the_requested_width() {
        static DATA: LazyLock<Data> = LazyLock::new(|| Data {
            entry: Entry::Script(Script::Value),
            strings: ["18446744073709551615", "15", "2", "2147483648"]
                .map(String::from)
                .into(),
            keys: vec![],
            view: Default::default(),
            functions: vec![Function {
                offset: 0,
                slots: 1,
            }],
        });
        let program = Program {
            data: &DATA,
            request: |_, _, _| unreachable!(),
            invoke: |_, frame| {
                use Api::*;
                let mut emit = |op: Api, x, y, expected: &str| {
                    assert_eq!(SERVICES[op as usize](frame, 0, x, y), 1);
                    assert_eq!(frame.get(0).render().unwrap(), expected);
                };
                for (tag, value) in [
                    "255u8",
                    "65535u16",
                    "4294967295u32",
                    "18446744073709551615u64",
                    "-1i8",
                    "-1i16",
                    "-1i32",
                    "-1i64",
                ]
                .into_iter()
                .enumerate()
                {
                    emit(MachineInt, tag as u32, 0, value);
                }
                emit(Rational, 1, 2, "Rat(15/2)");
                emit(Scalar, 0x10ffff, 0, "Scalar(1114111)");
                emit(Float, 0, 3, "numeric.F32.from_bits(2147483648u32)");
                emit(
                    Float,
                    1,
                    0,
                    "numeric.F64.from_bits(18446744073709551615u64)",
                );
                emit(MachineInt, 4, 0, "-1i8");
                assert_eq!(SERVICES[IsMachineInt as usize](frame, 0, 0, 0), 0);
                assert_eq!(SERVICES[IsMachineInt as usize](frame, 0, 4, 0), 1);
                assert_eq!(SERVICES[Return as usize](frame, 0, 0, 0), 1);
            },
        };
        program.start(&mut Runtime::default()).unwrap();
    }

    #[test]
    fn sparse_arguments_and_shared_projections_transfer_only_dead_slots() {
        static DATA: LazyLock<Data> = LazyLock::new(|| Data {
            entry: Entry::Script(Script::Value),
            strings: vec!["value".into()],
            keys: vec![vec![0, 2], vec![1, 1, 2]],
            view: Default::default(),
            functions: vec![Function {
                offset: 0,
                slots: 3,
            }],
        });
        fn invoke(_: usize, frame: &mut Frame<'_>) {
            let run = |frame: &mut Frame<'_>, api: Api, x, y, z| {
                assert_eq!(SERVICES[api as usize](frame, x, y, z), 1);
            };
            run(frame, Api::Args, 0, 0, 0);
            assert_eq!(frame.args.len(), 1);
            assert!(frame.args[0].is_bool(false));
            run(frame, Api::LastField, 2, 0, 0);
            assert!(frame.slots[0].is_none());
            run(frame, Api::Inputs, 1, 0b110, 0);
            assert!(frame.slots.iter().all(Option::is_none));
            assert!(frame.inputs[0].is_bool(true) && frame.inputs[1].is_bool(true));
            frame.result = Some(Ok(Next::Done(frame.inputs.pop().unwrap())));
        }
        let mut vm = Runtime {
            program: Some(Program {
                data: &DATA,
                invoke,
                request: |_, _, _| unreachable!(),
            }),
            ..Runtime::default()
        };
        let value = Value::record("Wrapper", "", vec![("value", Value::int(7))]);
        let args = vec![value.clone(), Value::boolean(false), Value::boolean(true)];
        let Next::Done(result) = call(&mut vm, 0, &[], args).unwrap() else {
            unreachable!()
        };
        assert_eq!(result.render().unwrap(), "7");
        assert_eq!(value.required("value").unwrap().render().unwrap(), "7");
    }

    #[test]
    fn recycled_frames_release_values_on_error_and_start_empty() {
        static DATA: LazyLock<Data> = LazyLock::new(|| Data {
            entry: Entry::Script(Script::Value),
            strings: vec![],
            keys: vec![],
            view: Default::default(),
            functions: vec![Function {
                offset: 0,
                slots: 2,
            }],
        });
        fn invoke(_: usize, frame: &mut Frame<'_>) {
            assert!(frame.slots.iter().all(Option::is_none));
            assert!(frame.inputs.is_empty());
            if let Some(value) = frame.args.first() {
                frame.slots[0] = Some(value.clone());
                frame.inputs.push(value.clone());
                frame.result = Some(Err("failed".into()));
            } else {
                frame.result = Some(Ok(Next::Done(Value::unit())));
            }
        }
        let mut vm = Runtime {
            program: Some(Program {
                data: &DATA,
                invoke,
                request: |_, _, _| unreachable!(),
            }),
            ..Runtime::default()
        };
        let v = Value::handle(());
        assert!(call(&mut vm, 0, &[], vec![v.clone()]).is_err());
        assert_eq!(Rc::strong_count(&v.0), 1);
        assert_eq!(vm.scratch.arguments.len(), 2);
        let ptr = vm.scratch.locals[0].as_ptr();
        assert!(call(&mut vm, 0, &[], vec![]).is_ok());
        assert_eq!(vm.scratch.locals[0].as_ptr(), ptr);
        recycle(&mut vm.scratch.locals, Vec::with_capacity(1024));
        assert_eq!(vm.scratch.locals.len(), 1);
    }

    #[test]
    fn self_tail_calls_reuse_storage_but_never_a_different_environment() {
        static DATA: LazyLock<Data> = LazyLock::new(|| Data {
            entry: Entry::Script(Script::Value),
            strings: vec![],
            keys: vec![],
            view: Default::default(),
            functions: vec![Function {
                offset: 0,
                slots: 1,
            }],
        });

        fn invoke(_: usize, f: &mut Frame<'_>) {
            assert!(f.slots[0].is_none() && f.inputs.is_empty());
            if !f.env.is_empty() {
                f.result = Some(Ok(Next::Tail(compiled(0, vec![]), vec![])));
            } else if f.args[0].is_bool(false) {
                f.slots[0] = Some(f.args[1].clone());
                f.result = Some(Ok(Next::Tail(
                    compiled(0, vec![]),
                    vec![Value::boolean(true)],
                )));
            } else {
                assert!(f.args[0].is_bool(true));
                assert_eq!(f.args.len(), 1);
                assert!(f.inputs.capacity() >= 2);
                f.result = Some(Ok(Next::Tail(compiled(0, vec![Value::int(17)]), vec![])));
            }
        }

        let mut vm = Runtime {
            program: Some(Program {
                data: &DATA,
                invoke,
                request: |_, _, _| unreachable!(),
            }),
            ..Runtime::default()
        };
        let old = Value::handle(());
        let args = vec![Value::boolean(false), old.clone()];
        let Next::Tail(target, args) = call(&mut vm, 0, &[], args).unwrap() else {
            panic!("expected a transfer to a different closure")
        };
        assert!(args.is_empty());
        assert_eq!(Rc::strong_count(&old.0), 1);
        let Node::Compiled(0, env) = &*target.0 else {
            panic!("expected a compiled closure")
        };
        assert_eq!(env[0].render().unwrap(), "17");
        assert!(matches!(call(&mut vm, 0, env, args), Ok(Next::Tail(..))));
    }

    #[test]
    fn checked_arithmetic_preserves_unbounded_and_euclidean_results() {
        use num_bigint::BigInt;
        let min = Value::int(i64::MIN);
        let max = Value::int(i64::MAX);
        let one = Value::int(1);
        let negative = Value::int(-1);
        let large = BigInt::from(1) << 63;
        let sum = add(&max, &one).unwrap();
        assert_eq!(sum.integer().unwrap(), &large);
        assert_eq!(subtract(&sum, &one).unwrap().integer(), max.integer());
        assert_eq!(
            subtract(&min, &one).unwrap().integer().unwrap(),
            &(-&large - 1)
        );
        assert_eq!(
            multiply(&min, &negative).unwrap().integer().unwrap(),
            &large
        );
        assert_eq!(divide(&min, &negative).unwrap().integer().unwrap(), &large);
        assert_eq!(
            remainder(&min, &negative).unwrap().integer().unwrap(),
            &0.into()
        );
        for (a, b, q, r) in [(-7, 3, -3, 2), (-7, -3, 3, 2), (7, -3, -2, 1)] {
            let a = Value::record("builtin.Refined", "Refined", vec![("value", Value::int(a))]);
            let b = Value::int(b);
            assert_eq!(divide(&a, &b).unwrap().integer().unwrap(), &q.into());
            let op = Value::primitive(primitive("builtin.Int.remainder").unwrap());
            let result = Runtime::default().call(op, vec![a, b]).unwrap();
            assert_eq!(result.integer().unwrap(), &r.into());
        }
        for op in [divide, remainder] {
            assert_eq!(
                op(&one, &Value::int(0)).err().as_deref(),
                Some("division by zero")
            );
        }
    }
}
