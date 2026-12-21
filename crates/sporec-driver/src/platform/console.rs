//! The console contract is shared by compiled and interpreted projects.
use super::{Abi, Bindings, DataValue, Signature};
use std::{
    io::{self, Write},
    task::Poll,
};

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
        "stdout_write",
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
