//! Rational and scalar operations on evaluated runtime values.
use crate::{Node, Result, Value};
use num_bigint::BigInt;
pub use spore_numeric::rational::{RatArg, RatOut, Rational, eval_op};
use std::rc::Rc;

impl Value {
    pub fn rational_val(r: Rational) -> Self {
        Self(Rc::new(Node::Rational(r)))
    }

    pub fn rational(&self) -> Result<&Rational> {
        match &*self.0 {
            Node::Rational(r) => Ok(r),
            Node::Record {
                tag: "builtin.Refined",
                fields,
                ..
            } => fields
                .iter()
                .find(|(k, _)| *k == "value")
                .ok_or("missing refined input")?
                .1
                .rational(),
            _ => Err("not a rational".into()),
        }
    }

    pub(crate) fn rat_primitive(method: &str, args: &[Self]) -> Result<Self> {
        let out = match (method, args) {
            ("of_int", [a]) => eval_op(method, &[RatArg::Int(a.integer()?)])?,
            ("of_pair", [a, b]) => eval_op(
                method,
                &[RatArg::Int(a.integer()?), RatArg::Int(b.integer()?)],
            )?,
            (m, [a]) => eval_op(m, &[RatArg::Rat(a.rational()?)])?,
            (m, [a, b]) => eval_op(m, &[RatArg::Rat(a.rational()?), RatArg::Rat(b.rational()?)])?,
            _ => return Err(format!("bad arguments for builtin.Rat.{method}")),
        };
        Ok(match out {
            RatOut::Rat(r) => Self::rational_val(r),
            RatOut::Int(n) => Self::int(n),
            RatOut::Bool(b) => Self::boolean(b),
        })
    }
}

pub fn eval_scalar(method: &str, args: &[ScalarArg]) -> Result<ScalarOut> {
    match (method, args) {
        ("to_int", [ScalarArg::Scalar(c)]) => Ok(ScalarOut::Int(BigInt::from(u32::from(*c)))),
        ("to_u32", [ScalarArg::Scalar(c)]) => Ok(ScalarOut::U32(u32::from(*c))),
        ("try_from_int", [ScalarArg::Int(n)]) => Ok(ScalarOut::Opt(
            u32::try_from(*n).ok().and_then(char::from_u32),
        )),
        ("try_from_u32", [ScalarArg::U32(n)]) => Ok(ScalarOut::Opt(char::from_u32(*n))),
        ("same", [ScalarArg::Scalar(a), ScalarArg::Scalar(b)]) => Ok(ScalarOut::Bool(a == b)),
        ("le", [ScalarArg::Scalar(a), ScalarArg::Scalar(b)]) => Ok(ScalarOut::Bool(a <= b)),
        _ => Err(format!(
            "unknown scalar primitive 'builtin.Scalar.{method}'"
        )),
    }
}

pub enum ScalarArg<'a> {
    Scalar(char),
    Int(&'a BigInt),
    U32(u32),
}

pub enum ScalarOut {
    Int(BigInt),
    U32(u32),
    Opt(Option<char>),
    Bool(bool),
}

impl Value {
    pub fn scalar_char(&self) -> Result<char> {
        match &*self.0 {
            Node::Scalar(c) => Ok(*c),
            _ => Err("not a Unicode scalar".into()),
        }
    }

    pub(super) fn scalar_to_int(&self) -> Result<Self> {
        Ok(Self::small_int(u32::from(self.scalar_char()?).into()))
    }

    pub(crate) fn scalar_primitive(method: &str, args: &[Self]) -> Result<Self> {
        use super::machine_int::MachineInt;
        let out = match (method, args) {
            ("to_int", [a]) => return a.scalar_to_int(),
            ("to_u32", [a]) => eval_scalar(method, &[ScalarArg::Scalar(a.scalar_char()?)])?,
            ("try_from_int", [a]) => eval_scalar(method, &[ScalarArg::Int(a.integer()?)])?,
            ("try_from_u32", [a]) => {
                let MachineInt::U32(n) = a.machine_int()? else {
                    return Err("expected U32".into());
                };
                eval_scalar(method, &[ScalarArg::U32(n)])?
            }
            ("same" | "le", [a, b]) => eval_scalar(
                method,
                &[
                    ScalarArg::Scalar(a.scalar_char()?),
                    ScalarArg::Scalar(b.scalar_char()?),
                ],
            )?,
            _ => return Err(format!("bad arguments for builtin.Scalar.{method}")),
        };
        Ok(match out {
            ScalarOut::Int(n) => Self::int(n),
            ScalarOut::U32(n) => Self::machine_int_val(MachineInt::U32(n)),
            ScalarOut::Opt(c) => Self::option(c.map(Self::scalar), "Scalar"),
            ScalarOut::Bool(b) => Self::boolean(b),
        })
    }
}
