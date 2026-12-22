//! Typed, in-process host bindings. Only an explicitly linked platform
//! can dispatch a request. The interpreter never loads native code from
//! a manifest or keeps a process-global table of active instances.
mod resources;
use super::*;
pub use num_bigint::BigInt;
pub use resources::{Closing, Handle, Lease, Resources, StaleHandle};
pub use sporec_typeck::platform::{Abi, Signature};
use sporec_typeck::platform::{CONNECTION, CheckedImage};
use std::{sync::Arc, task::Poll};

/// The ABI carries data, never VM references or a host's environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataValue {
    Unit,
    Bool(bool),
    Int(BigInt),
    Str(String),
    Strings(Vec<String>),
    Bytes(Vec<u8>),
    Handle(Handle),
    HandleOk(Box<DataValue>),
    /// Carries the expected success type, including for suspended replies.
    StaleHandle(Abi),
}

impl DataValue {
    pub fn abi(&self) -> Abi {
        match self {
            Self::Unit => Abi::Unit,
            Self::Bool(_) => Abi::Bool,
            Self::Int(_) => Abi::Int,
            Self::Str(_) => Abi::Str,
            Self::Strings(_) => Abi::Strings,
            Self::Bytes(_) => Abi::Bytes,
            Self::Handle(_) => Abi::Handle,
            Self::HandleOk(v) => Abi::HandleResult(Box::new(v.abi())),
            Self::StaleHandle(ty) => Abi::HandleResult(Box::new(ty.clone())),
        }
    }

    fn into_vm(self) -> Value {
        let string = |s| Data::Atom(Text(s).into()).into();
        match self {
            Self::Unit => Value::unit(),
            Self::Bool(b) => Data::Atom(Bool(b).into()).into(),
            Self::Int(n) => Data::Atom(Integer(n).into()).into(),
            Self::Str(s) => string(s),
            Self::Bytes(bytes) => Data::Bytes(bytes.into(), 0).into(),
            Self::Handle(h) => Data::Handle(h).into(),
            Self::HandleOk(v) => Value::record(
                T::named("builtin.HandleResult.Ok"),
                vec![("value".into(), v.into_vm())],
            ),
            Self::StaleHandle(_) => {
                Value::record(T::named("builtin.HandleResult.StaleHandle"), vec![])
            }
            Self::Strings(items) => Value::list(T::builtin("Str"), items.into_iter().map(string)),
        }
    }

    fn from_vm(value: &Value, ty: &Abi) -> Result<Self> {
        match ty {
            Abi::Unit if matches!(&**value, Data::Atom(t) if matches!(&**t, Unit)) => {
                Ok(Self::Unit)
            }
            Abi::Bool
                if let Data::Atom(t) = &**value
                    && let Bool(b) = &**t =>
            {
                Ok(Self::Bool(*b))
            }
            Abi::Int => Ok(Self::Int(native::integer(value)?)),
            Abi::Str => Ok(Self::Str(native::text(value)?.to_owned())),
            Abi::Bytes => Ok(Self::Bytes(native::raw_bytes(value)?)),
            Abi::Handle if let Data::Handle(h) = &**value => Ok(Self::Handle(h.clone())),
            Abi::HandleResult(ok) if value.tag() == Some("builtin.HandleResult.Ok") => {
                Ok(Self::HandleOk(Box::new(Self::from_vm(
                    &value.field("value").ok_or("missing handle result")?,
                    ok,
                )?)))
            }
            Abi::HandleResult(ok) if value.tag() == Some("builtin.HandleResult.StaleHandle") => {
                Ok(Self::StaleHandle(*ok.clone()))
            }
            Abi::Strings => Ok(Self::Strings(
                value
                    .items()?
                    .iter()
                    .map(|v| native::text(v).map(str::to_owned))
                    .collect::<Result<_>>()?,
            )),
            _ => Err(format!("invalid value for platform type {ty:?}")),
        }
    }
}

/// Fresh before calling the host. A host may enqueue its event immediately,
/// return Pending and later deliver the event on the instance's thread.
/// This wake identifies a VM call, independently of a task.Driver ticket.
#[derive(Clone, Debug)]
pub struct Wake(Arc<()>);

impl PartialEq for Wake {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Wake {}

#[derive(Debug, PartialEq, Eq)]
#[must_use = "resume a waiting instance before closing it"]
pub enum Progress {
    Waiting(Wake),
    Returned(DataValue),
}

pub type Operation<S> = fn(&mut S, Vec<DataValue>, Wake) -> Result<Poll<DataValue>>;

/// An operation always has an implementation. Duplicate registrations
/// fail even when they would have the same signature.
pub struct Bindings<S> {
    operations: BTreeMap<String, (Signature, Operation<S>)>,
    exports: BTreeMap<String, Signature>,
}

impl<S> Bindings<S> {
    pub fn new() -> Self {
        Self {
            operations: BTreeMap::new(),
            exports: BTreeMap::new(),
        }
    }

    pub fn operation(
        &mut self,
        name: &str,
        signature: Signature,
        implementation: Operation<S>,
    ) -> Result<()> {
        insert_once(&mut self.operations, name, (signature, implementation))
    }

    pub fn export(&mut self, name: &str, signature: Signature) -> Result<()> {
        insert_once(&mut self.exports, name, signature)
    }

    pub fn signature(&self, name: &str) -> Option<&Signature> {
        self.operations.get(name).map(|(sig, _)| sig)
    }

    /// Exactly the two signature tables compared by `validate`, not the
    /// process-local function pointers of their implementations.
    #[cfg(feature = "native")]
    pub fn interface(&self) -> impl serde::Serialize + '_ {
        let operations: BTreeMap<_, _> = self.operations.iter().map(|(k, (s, _))| (k, s)).collect();
        (operations, &self.exports)
    }

    pub fn validate(&self, checked: &CheckedImage) -> Result<()> {
        check_table(
            "host operation",
            checked.operations(),
            self.operations.iter().map(|(k, (s, _))| (k, s)),
        )?;
        check_table("export", checked.exports(), self.exports.iter())
    }

    /// Invoke one linked import from compiled code. A pending import keeps its
    /// original wake until the provider has delivered the typed reply.
    pub fn call(
        &self,
        state: &mut S,
        name: &str,
        inputs: Vec<DataValue>,
        wait: impl FnOnce(&mut S, &Wake) -> Result<DataValue>,
    ) -> Result<DataValue> {
        let (signature, operation) = self
            .operations
            .get(name)
            .ok_or_else(|| format!("unbound platform operation '{name}'"))?;
        if !inputs
            .iter()
            .map(DataValue::abi)
            .eq(signature.inputs.iter().cloned())
        {
            return Err(format!("wrong arguments for '{name}'"));
        }
        let wake = Wake(Arc::new(()));
        let reply = match operation(state, inputs, wake.clone())? {
            Poll::Ready(value) => value,
            Poll::Pending => wait(state, &wake)?,
        };
        if reply.abi() != signature.result {
            return Err(format!("invalid reply for '{name}'"));
        }
        Ok(reply)
    }
}

impl<S> Default for Bindings<S> {
    fn default() -> Self {
        Self::new()
    }
}

fn insert_once<T>(table: &mut BTreeMap<String, T>, name: &str, value: T) -> Result<()> {
    let std::collections::btree_map::Entry::Vacant(slot) = table.entry(name.to_owned()) else {
        return Err(format!("duplicate platform binding '{name}'"));
    };
    slot.insert(value);
    Ok(())
}

pub struct Linked<S> {
    image: Image,
    layout: Layout,
    prefix: String,
    bindings: Bindings<S>,
}

fn check_table<'a>(
    kind: &str,
    declared: &BTreeMap<String, Signature>,
    supplied: impl Iterator<Item = (&'a String, &'a Signature)>,
) -> Result<()> {
    let mut required = declared.clone();
    for (name, actual) in supplied {
        let expected = required
            .remove(name)
            .ok_or_else(|| format!("unexpected {kind} '{name}'"))?;
        if expected != *actual {
            return Err(format!(
                "wrong signature for {kind} '{name}', expected {expected:?}, found {actual:?}"
            ));
        }
    }
    if let Some((name, _)) = required.first_key_value() {
        return Err(format!("missing {kind} '{name}'"));
    }
    Ok(())
}

impl<S> Linked<S> {
    pub fn link(checked: CheckedImage, bindings: Bindings<S>) -> Result<Self> {
        bindings.validate(&checked)?;
        let prefix = format!("{}.", checked.host());
        let image = checked.into_image();
        let layout = image.layout(CONNECTION, native::accelerated);
        if !layout.assumptions.is_empty() {
            return Err(format!(
                "platform depends on runtime axioms {:?}",
                layout.assumptions
            ));
        }
        Ok(Self {
            image,
            layout,
            prefix,
            bindings,
        })
    }

    pub fn instantiate(&self, state: S) -> Result<Instance<'_, S>> {
        let mut vm = Machine::new(&self.image, &self.layout);
        // Only closures are constructed here. Even a malformed image
        // cannot call out to the host from the connection step.
        let Boundary::Returned(exports) =
            vm.drive(Eval(T::global(CONNECTION), Context::default()))?
        else {
            return Err("platform connection attempted a host operation".into());
        };
        debug_assert!(vm.heap.is_empty(), "pure connection allocated a Ref");
        Ok(Instance {
            program: self,
            state,
            vm,
            exports,
            phase: Phase::Idle,
        })
    }
}

enum Phase {
    Idle,
    Waiting { wake: Wake, reply: Abi, output: Abi },
    Closed,
    Failed,
}

pub struct Instance<'p, S> {
    program: &'p Linked<S>,
    state: S,
    vm: Machine<'p>,
    exports: Value,
    phase: Phase,
}

impl<S> Instance<'_, S> {
    pub fn state(&self) -> &S {
        &self.state
    }
    pub fn state_mut(&mut self) -> &mut S {
        &mut self.state
    }

    pub fn start(&mut self, name: &str, inputs: Vec<DataValue>) -> Result<Progress> {
        self.idle()?;
        let signature = self
            .program
            .bindings
            .exports
            .get(name)
            .ok_or_else(|| format!("unknown platform export '{name}'"))?;
        if !inputs
            .iter()
            .map(DataValue::abi)
            .eq(signature.inputs.iter().cloned())
        {
            return Err(format!(
                "wrong arguments for export '{name}', expected {:?}",
                signature.inputs
            ));
        }
        let f = self
            .exports
            .field(name)
            .ok_or_else(|| format!("missing export '{name}'"))?;
        let args = inputs.into_iter().map(DataValue::into_vm).collect();
        self.advance(
            Apply(f, args, Convention::default()),
            signature.result.clone(),
        )
    }

    /// A rejected event leaves the suspended state available to its
    /// original caller. It cannot settle another operation or instance.
    pub fn resume(&mut self, wake: &Wake, value: DataValue) -> Result<Progress> {
        let Phase::Waiting {
            wake: expected,
            reply,
            output,
        } = &self.phase
        else {
            return Err("no suspended host call".into());
        };
        if wake != expected {
            return Err("wake belongs to a different host call".into());
        }
        if value.abi() != *reply {
            return Err(format!("expected host reply {reply:?}"));
        }
        self.advance(Return(value.into_vm()), output.clone())
    }

    /// A failed wait in run() leaves the call suspended. Its original
    /// wake lets the event loop take over without restarting the export.
    pub fn pending_wake(&self) -> Option<&Wake> {
        match &self.phase {
            Phase::Waiting { wake, .. } => Some(wake),
            _ => None,
        }
    }

    /// Blocking is just a consumer of the same suspension interface.
    pub fn run(
        &mut self,
        name: &str,
        inputs: Vec<DataValue>,
        mut wait: impl FnMut(&mut S, &Wake) -> Result<DataValue>,
    ) -> Result<DataValue> {
        let mut progress = self.start(name, inputs)?;
        loop {
            match progress {
                Progress::Returned(value) => return Ok(value),
                Progress::Waiting(wake) => {
                    let reply = wait(&mut self.state, &wake)?;
                    progress = self.resume(&wake, reply)?;
                }
            }
        }
    }

    pub fn close(&mut self) -> Result<()> {
        self.idle()?;
        self.phase = Phase::Closed;
        Ok(())
    }

    fn idle(&self) -> Result<()> {
        match self.phase {
            Phase::Idle => Ok(()),
            Phase::Waiting { .. } => Err("instance is waiting for a host call".into()),
            Phase::Closed => Err("instance is closed".into()),
            Phase::Failed => Err("instance failed".into()),
        }
    }

    fn advance(&mut self, mut control: Control, output: Abi) -> Result<Progress> {
        // A primitive failure or malformed synchronous reply invalidates
        // this stack. Ordinary I/O failures are data in the host protocol.
        self.phase = Phase::Failed;
        loop {
            match self.vm.drive(control)? {
                Boundary::Returned(value) => {
                    let result = DataValue::from_vm(&value, &output)?;
                    // Pure connection creates no Ref and the ABI cannot
                    // carry one out. Cells live for exactly one export,
                    // including all its suspensions and cleanup steps.
                    self.vm.heap.clear();
                    self.phase = Phase::Idle;
                    return Ok(Progress::Returned(result));
                }
                Boundary::Request(name, args) => {
                    let (signature, operation) = name
                        .strip_prefix(&self.program.prefix)
                        .and_then(|op| self.program.bindings.operations.get(op))
                        .ok_or_else(|| format!("unbound platform operation '{name}'"))?;
                    if args.len() != signature.inputs.len() {
                        return Err(format!("wrong arity for '{name}'"));
                    }
                    let inputs = args
                        .iter()
                        .zip(&signature.inputs)
                        .map(|(arg, ty)| DataValue::from_vm(arg, ty))
                        .collect::<Result<_>>()?;
                    let wake = Wake(Arc::new(()));
                    let reply = signature.result.clone();
                    match operation(&mut self.state, inputs, wake.clone())? {
                        Poll::Pending => {
                            self.phase = Phase::Waiting {
                                wake: wake.clone(),
                                reply,
                                output,
                            };
                            return Ok(Progress::Waiting(wake));
                        }
                        Poll::Ready(value) if value.abi() == reply => {
                            control = Return(value.into_vm())
                        }
                        Poll::Ready(_) => {
                            return Err(format!("invalid reply for '{name}', expected {reply:?}"));
                        }
                    }
                }
            }
        }
    }
}
