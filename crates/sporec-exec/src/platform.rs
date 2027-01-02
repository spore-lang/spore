//! Typed, in-process host bindings. Only an explicitly linked platform
//! can dispatch a request.
mod resources;
pub use num_bigint::BigInt;
pub use resources::{Closing, Handle, Lease, Resources, StaleHandle};
use spore_rt::Result;
use sporec_typeck::platform::CheckedImage;
pub use sporec_typeck::platform::{Abi, Signature};
use std::{collections::BTreeMap, sync::Arc, task::Poll};

/// The ABI carries data, never VM references or a host's environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataValue {
    Unit,
    Bool(bool),
    Int(BigInt),
    Float(u64),
    Str(String),
    Strings(Vec<String>),
    Bytes(Vec<u8>),
    Handle(Handle),
    Some(Box<DataValue>),
    None(Abi),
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
            Self::Float(_) => Abi::Float,
            Self::Str(_) => Abi::Str,
            Self::Strings(_) => Abi::Strings,
            Self::Bytes(_) => Abi::Bytes,
            Self::Handle(_) => Abi::Handle,
            Self::Some(v) => Abi::Option(Box::new(v.abi())),
            Self::None(ty) => Abi::Option(Box::new(ty.clone())),
            Self::HandleOk(v) => Abi::HandleResult(Box::new(v.abi())),
            Self::StaleHandle(ty) => Abi::HandleResult(Box::new(ty.clone())),
        }
    }
}

/// Fresh before calling the host. A host may enqueue its event immediately,
/// return Pending and later deliver the event on the instance's thread.
/// This wake identifies a VM call, independently of a task.Driver ticket.
#[derive(Clone, Debug)]
pub struct Wake(Arc<()>);

impl Wake {
    pub fn id(&self) -> u64 {
        Arc::as_ptr(&self.0) as usize as u64
    }
}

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

type OperationClosure<S> = Box<dyn Fn(&mut S, Vec<DataValue>, Wake) -> Result<Poll<DataValue>>>;

enum Handler<S> {
    FnPtr(Operation<S>),
    Closure(OperationClosure<S>),
}

impl<S> Handler<S> {
    fn call(&self, state: &mut S, inputs: Vec<DataValue>, wake: Wake) -> Result<Poll<DataValue>> {
        match self {
            Self::FnPtr(f) => f(state, inputs, wake),
            Self::Closure(f) => f(state, inputs, wake),
        }
    }
}

/// An operation always has an implementation. Duplicate registrations
/// fail even when they would have the same signature.
pub struct Bindings<S> {
    operations: BTreeMap<String, (Signature, Handler<S>)>,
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
        insert_once(
            &mut self.operations,
            name,
            (signature, Handler::FnPtr(implementation)),
        )
    }

    pub fn operation_closure<F>(
        &mut self,
        name: &str,
        signature: Signature,
        implementation: F,
    ) -> Result<()>
    where
        F: Fn(&mut S, Vec<DataValue>, Wake) -> Result<Poll<DataValue>> + 'static,
    {
        insert_once(
            &mut self.operations,
            name,
            (signature, Handler::Closure(Box::new(implementation))),
        )
    }

    pub fn export(&mut self, name: &str, signature: Signature) -> Result<()> {
        insert_once(&mut self.exports, name, signature)
    }

    pub fn signature(&self, name: &str) -> Option<&Signature> {
        self.operations.get(name).map(|(sig, _)| sig)
    }

    pub fn export_signature(&self, name: &str) -> Option<&Signature> {
        self.exports.get(name)
    }

    /// Exactly the two signature tables compared by `validate`, not the
    /// process-local function pointers of their implementations.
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

    /// Each pending operation keeps its own wake, even across instances.
    pub fn request(&self, state: &mut S, name: &str, inputs: Vec<DataValue>) -> Result<Progress> {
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
        match operation.call(state, inputs, wake.clone())? {
            Poll::Pending => Ok(Progress::Waiting(wake)),
            Poll::Ready(value) if value.abi() == signature.result => Ok(Progress::Returned(value)),
            Poll::Ready(_) => Err(format!("invalid reply for '{name}'")),
        }
    }

    pub fn call(
        &self,
        state: &mut S,
        name: &str,
        inputs: Vec<DataValue>,
        wait: impl FnOnce(&mut S, &Wake) -> Result<DataValue>,
    ) -> Result<DataValue> {
        match self.request(state, name, inputs)? {
            Progress::Returned(value) => Ok(value),
            Progress::Waiting(wake) => {
                let reply = wait(state, &wake)?;
                if reply.abi() != self.operations[name].0.result {
                    return Err(format!("invalid reply for '{name}'"));
                }
                Ok(reply)
            }
        }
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

#[test]
fn pending_calls_keep_distinct_wakes_and_require_the_declared_reply_type() {
    let mut bindings = Bindings::<Vec<Wake>>::new();
    bindings
        .operation("read", Signature::runtime([], Abi::Int), |seen, _, wake| {
            seen.push(wake);
            Ok(Poll::Pending)
        })
        .unwrap();
    let mut seen = vec![];
    assert!(
        bindings
            .request(&mut seen, "read", vec![DataValue::Unit])
            .is_err()
    );
    assert!(seen.is_empty());
    let Progress::Waiting(first) = bindings.request(&mut seen, "read", vec![]).unwrap() else {
        panic!("expected a pending read")
    };
    assert_eq!(seen.as_slice(), std::slice::from_ref(&first));
    let result = bindings.call(&mut seen, "read", vec![], |seen, wake| {
        assert_eq!(seen.last(), Some(wake));
        assert_ne!(wake, &first);
        Ok(DataValue::Bool(false))
    });
    assert_eq!(result, Err("invalid reply for 'read'".into()));
}

#[test]
fn operation_closures_capture_state_and_validate_signatures() {
    let mut bindings = Bindings::<i64>::new();
    let offset = 10_i64;
    bindings
        .operation_closure(
            "add",
            Signature::runtime([Abi::Int], Abi::Int),
            move |state, args, _| {
                let [DataValue::Int(n)] = args.as_slice() else {
                    return Err("expected Int".into());
                };
                let delta = i64::try_from(n).map_err(|_| "overflow".to_owned())?;
                *state += delta + offset;
                Ok(Poll::Ready(DataValue::Int((*state).into())))
            },
        )
        .unwrap();
    assert!(
        bindings
            .operation_closure("add", Signature::runtime([], Abi::Unit), |_, _, _| Ok(
                Poll::Pending
            ))
            .is_err()
    );
    let mut acc = 2;
    assert_eq!(
        bindings.request(&mut acc, "add", vec![DataValue::Int(5.into())]),
        Ok(Progress::Returned(DataValue::Int(17.into())))
    );
    assert_eq!(acc, 17);
    assert!(
        bindings
            .request(&mut acc, "add", vec![DataValue::Bool(true)])
            .is_err()
    );
}
