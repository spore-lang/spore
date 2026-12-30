//! Machine integer operations on evaluated runtime values.
use crate::{Node, Result, Value};
pub use spore_numeric::machine_int::{MachineArg, MachineInt, MachineOut, Width, eval_op};
use std::rc::Rc;

impl Value {
    pub fn machine_int_val(m: MachineInt) -> Self {
        Self(Rc::new(Node::MachineInt(m)))
    }

    pub fn machine_int(&self) -> Result<MachineInt> {
        match &*self.0 {
            Node::MachineInt(m) => Ok(*m),
            Node::Record {
                tag: "builtin.Refined",
                fields,
                ..
            } => fields
                .iter()
                .find(|(k, _)| *k == "value")
                .ok_or("missing refined input")?
                .1
                .machine_int(),
            _ => Err("not a machine integer".into()),
        }
    }

    pub(crate) fn machine_primitive(ty_name: &str, method: &str, args: &[Self]) -> Result<Self> {
        let out = match (method, args) {
            ("from_int_sat" | "from_int_wrap" | "try_from_int", [a]) => {
                eval_op(ty_name, method, &[MachineArg::Int(a.integer()?)])?
            }
            ("from_le_bytes" | "from_be_bytes", [a]) => {
                let bytes = a.raw_bytes()?;
                eval_op(ty_name, method, &[MachineArg::Bytes(&bytes)])?
            }
            (m, [a]) => eval_op(ty_name, m, &[MachineArg::Val(a.machine_int()?)])?,
            (m, [a, b]) => eval_op(
                ty_name,
                m,
                &[
                    MachineArg::Val(a.machine_int()?),
                    MachineArg::Val(b.machine_int()?),
                ],
            )?,
            _ => return Err(format!("bad arguments for {ty_name}.{method}")),
        };
        Ok(match out {
            MachineOut::Int(n) => Self::int(n),
            MachineOut::Bool(b) => Self::boolean(b),
            MachineOut::Val(m) => Self::machine_int_val(m),
            MachineOut::Opt(opt) => Self::option(opt.map(Self::machine_int_val), ty_name),
            MachineOut::Bytes(bytes) => Self::list(
                "List[numeric.U8].Empty",
                "List[numeric.U8].Item",
                bytes.into_iter().map(Self::byte),
            ),
        })
    }
}
