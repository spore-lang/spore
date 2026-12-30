//! Arbitrary-precision canonical rational numbers.
use crate::Result;
use num_bigint::{BigInt, BigUint, Sign};
use num_integer::Integer;
use std::{cmp::Ordering, fmt};

/// Reduced fraction with a strictly positive denominator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rational {
    num: BigInt,
    den: BigUint,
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

impl Rational {
    pub fn numerator(&self) -> &BigInt {
        &self.num
    }

    pub fn denominator(&self) -> &BigUint {
        &self.den
    }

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
        Some(Self::reduced(signed, den.into_parts().1))
    }

    pub fn from_parts(num: BigInt, den: BigUint) -> Option<Self> {
        (den.bits() != 0).then(|| Self::reduced(num, den))
    }

    fn reduced(num: BigInt, den: BigUint) -> Self {
        if num.sign() == Sign::NoSign {
            return Self::zero();
        }
        let g = num.magnitude().gcd(&den);
        if g.bits() == 1 {
            return Self { num, den };
        }
        let (sign, mag) = num.into_parts();
        Self {
            num: BigInt::from_biguint(sign, mag / &g),
            den: den / g,
        }
    }

    pub fn add(&self, other: &Self) -> Self {
        let a = &self.num * BigInt::from(other.den.clone());
        let b = &other.num * BigInt::from(self.den.clone());
        Self::reduced(a + b, &self.den * &other.den)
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
        Self::reduced(&self.num * &other.num, &self.den * &other.den)
    }

    pub fn divide(&self, other: &Self) -> Option<Self> {
        if !other.is_nonzero() {
            return None;
        }
        let num = &self.num * BigInt::from_biguint(other.num.sign(), other.den.clone());
        Some(Self::reduced(num, &self.den * other.num.magnitude()))
    }

    pub fn is_nonzero(&self) -> bool {
        self.num.sign() != Sign::NoSign
    }

    pub fn floor(&self) -> BigInt {
        self.num.div_floor(&BigInt::from(self.den.clone()))
    }

    pub fn ceil(&self) -> BigInt {
        self.num.div_ceil(&BigInt::from(self.den.clone()))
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
        ("floor", [RatArg::Rat(r)]) => Ok(RatOut::Int(r.floor())),
        ("ceil", [RatArg::Rat(r)]) => Ok(RatOut::Int(r.ceil())),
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
