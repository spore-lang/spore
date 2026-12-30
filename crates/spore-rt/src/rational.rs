//! Arbitrary-precision canonical rational numbers shared by runtimes.
use crate::{Node, Result, Value};
use num_bigint::{BigInt, BigUint, Sign};
use std::{cmp::Ordering, fmt, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rational {
    pub num: BigInt,
    pub den: BigUint,
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.num * BigInt::from(other.den.clone()))
            .cmp(&(&other.num * BigInt::from(self.den.clone())))
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == BigUint::from(1u8) {
            write!(f, "{}.0", self.num)
        } else {
            write!(f, "Rat({}/{})", self.num, self.den)
        }
    }
}

fn gcd_uint(mut a: BigUint, mut b: BigUint) -> BigUint {
    while b.bits() > 0 {
        let r = a % &b;
        a = b;
        b = r;
    }
    a
}

impl Rational {
    pub fn zero() -> Self {
        Self {
            num: BigInt::from(0),
            den: BigUint::from(1u8),
        }
    }

    pub fn from_bigint(n: BigInt) -> Self {
        Self {
            num: n,
            den: BigUint::from(1u8),
        }
    }

    pub fn from_pair(num: BigInt, den: BigInt) -> Option<Self> {
        if den.sign() == Sign::NoSign {
            return None;
        }
        let signed = if den.sign() == Sign::Minus { -num } else { num };
        Some(Self::from_parts(signed, den.into_parts().1))
    }

    pub fn from_parts(num: BigInt, den: BigUint) -> Self {
        if num.sign() == Sign::NoSign {
            return Self::zero();
        }
        let (sign, mag) = num.into_parts();
        let g = gcd_uint(mag.clone(), den.clone());
        Self {
            num: BigInt::from_biguint(sign, mag / &g),
            den: den / g,
        }
    }

    pub fn add(&self, other: &Self) -> Self {
        let a = &self.num * BigInt::from(other.den.clone());
        let b = &other.num * BigInt::from(self.den.clone());
        Self::from_parts(a + b, &self.den * &other.den)
    }

    pub fn subtract(&self, other: &Self) -> Self {
        self.add(&other.negate())
    }

    pub fn negate(&self) -> Self {
        Self {
            num: -self.num.clone(),
            den: self.den.clone(),
        }
    }

    pub fn multiply(&self, other: &Self) -> Self {
        Self::from_parts(&self.num * &other.num, &self.den * &other.den)
    }

    pub fn divide(&self, other: &Self) -> Option<Self> {
        let (sign, mag) = other.num.clone().into_parts();
        if sign == Sign::NoSign {
            return None;
        }
        let num = &self.num * BigInt::from(other.den.clone());
        let num = if sign == Sign::Minus { -num } else { num };
        Some(Self::from_parts(num, &self.den * mag))
    }

    pub fn floor(&self) -> Result<BigInt> {
        Ok(super::divide(&self.num, &BigInt::from(self.den.clone()))?.0)
    }

    pub fn ceil(&self) -> Result<BigInt> {
        Ok(-self.negate().floor()?)
    }

    pub fn trunc(&self) -> BigInt {
        &self.num / BigInt::from(self.den.clone())
    }
}

pub enum RatOut {
    Rat(Rational),
    Int(BigInt),
    Bool(bool),
}

pub fn eval_op(method: &str, args: &[RatArg<'_>]) -> Result<RatOut> {
    match (method, args) {
        ("of_int", [RatArg::Int(n)]) => Ok(RatOut::Rat(Rational::from_bigint((*n).clone()))),
        ("of_pair", [RatArg::Int(n), RatArg::Int(d)]) => {
            Rational::from_pair((*n).clone(), (*d).clone())
                .map(RatOut::Rat)
                .ok_or_else(|| "division by zero".into())
        }
        ("numerator", [RatArg::Rat(r)]) => Ok(RatOut::Int(r.num.clone())),
        ("denominator", [RatArg::Rat(r)]) => Ok(RatOut::Int(BigInt::from(r.den.clone()))),
        ("negate", [RatArg::Rat(r)]) => Ok(RatOut::Rat(r.negate())),
        ("floor", [RatArg::Rat(r)]) => Ok(RatOut::Int(r.floor()?)),
        ("ceil", [RatArg::Rat(r)]) => Ok(RatOut::Int(r.ceil()?)),
        ("trunc", [RatArg::Rat(r)]) => Ok(RatOut::Int(r.trunc())),
        ("add", [RatArg::Rat(x), RatArg::Rat(y)]) => Ok(RatOut::Rat(x.add(y))),
        ("subtract", [RatArg::Rat(x), RatArg::Rat(y)]) => Ok(RatOut::Rat(x.subtract(y))),
        ("multiply", [RatArg::Rat(x), RatArg::Rat(y)]) => Ok(RatOut::Rat(x.multiply(y))),
        ("divide", [RatArg::Rat(x), RatArg::Rat(y)]) => x
            .divide(y)
            .map(RatOut::Rat)
            .ok_or_else(|| "division by zero".into()),
        ("le", [RatArg::Rat(x), RatArg::Rat(y)]) => Ok(RatOut::Bool(x <= y)),
        ("same", [RatArg::Rat(x), RatArg::Rat(y)]) => Ok(RatOut::Bool(x == y)),
        _ => Err(format!("unknown rational primitive 'builtin.Rat.{method}'")),
    }
}

pub enum RatArg<'a> {
    Rat(&'a Rational),
    Int(&'a BigInt),
}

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

    pub(crate) fn scalar_primitive(method: &str, args: &[Self]) -> Result<Self> {
        use super::machine_int::MachineInt;
        let out = match (method, args) {
            ("to_int" | "to_u32", [a]) => {
                eval_scalar(method, &[ScalarArg::Scalar(a.scalar_char()?)])?
            }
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
