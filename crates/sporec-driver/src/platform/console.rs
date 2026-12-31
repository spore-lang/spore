//! The console contract is shared by compiled and interpreted projects.
use super::{Abi, Bindings, DataValue, Signature};
use std::{
    io::{self, Write},
    task::Poll,
};

pub const STDOUT_WRITE: &str = "stdout_write";
pub const STDOUT_CAPABILITY: &str = "stdout.write";

pub struct Console {
    pub args: Vec<String>,
}

pub fn bindings() -> Result<Bindings<Console>, String> {
    let mut bindings = Bindings::<Console>::new();
    bindings.export("run", Signature::runtime([], Abi::Int))?;
    bindings.operation(
        "argv",
        Signature::runtime([], Abi::Strings),
        |state, _, _| Ok(Poll::Ready(DataValue::Strings(state.args.clone()))),
    )?;
    bindings.operation(
        STDOUT_WRITE,
        Signature::runtime([Abi::Str], Abi::Int),
        |_, args, _| {
            let [DataValue::Str(text)] = args.as_slice() else {
                return Err("expected a string".into());
            };
            let mut out = io::stdout().lock();
            let status = match out.write_all(text.as_bytes()).and_then(|_| out.flush()) {
                Ok(()) => 0,
                Err(err) => err.raw_os_error().unwrap_or(1),
            };
            Ok(Poll::Ready(DataValue::Int(status.into())))
        },
    )?;
    Ok(bindings)
}

/// The sole effect supplied to a Spore stdout provider. A positive count
/// means exactly this prefix was accepted. Never retry after a flush error.
pub fn stdout() -> Result<Bindings<Console>, String> {
    let mut bindings = Bindings::<Console>::new();
    bindings.export("run", Signature::runtime([], Abi::Int))?;
    bindings.operation(
        "write_some",
        Signature::runtime([Abi::Bytes, Abi::Int], Abi::Int),
        |_, args, _| {
            let [DataValue::Bytes(bytes), DataValue::Int(offset)] = args.as_slice() else {
                return Err("expected bytes and offset".into());
            };
            let tail = usize::try_from(offset).ok().and_then(|i| bytes.get(i..));
            let count = match tail {
                Some(bytes) => {
                    let mut out = io::stdout().lock();
                    out.write(bytes)
                        .and_then(|n| out.flush().map(|_| n))
                        .map(Into::into)
                        .unwrap_or_else(|_| (-1).into())
                }
                None => (-1).into(),
            };
            Ok(Poll::Ready(DataValue::Int(count)))
        },
    )?;
    Ok(bindings)
}
