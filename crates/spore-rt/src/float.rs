//! IEEE 754 binary32 / binary64 representation, exact rational conversions,
//! and bit-exact operations matching D-float.
use crate::machine_int::MachineInt;
use crate::rational::Rational;
use crate::{Node, Result, Value};
use num_bigint::{BigInt, BigUint, Sign};
pub use spore_numeric::float::{FloatBits, RoundMode, round_ratio_to_float};
use std::rc::Rc;

pub const F32_QNAN: u32 = 0x7fc0_0000;
pub const F64_QNAN: u64 = 0x7ff8_0000_0000_0000;

fn is_nan_f32(b: u32) -> bool {
    (b & 0x7fff_ffff) > 0x7f80_0000
}
fn is_inf_f32(b: u32) -> bool {
    (b & 0x7fff_ffff) == 0x7f80_0000
}
fn is_finite_f32(b: u32) -> bool {
    (b & 0x7f80_0000) != 0x7f80_0000
}

fn is_nan_f64(b: u64) -> bool {
    (b & 0x7fff_ffff_ffff_ffff) > 0x7ff0_0000_0000_0000
}
fn is_inf_f64(b: u64) -> bool {
    (b & 0x7fff_ffff_ffff_ffff) == 0x7ff0_0000_0000_0000
}
fn is_finite_f64(b: u64) -> bool {
    (b & 0x7ff0_0000_0000_0000) != 0x7ff0_0000_0000_0000
}

fn canon_f32(x: f32) -> u32 {
    if x.is_nan() { F32_QNAN } else { x.to_bits() }
}
fn canon_f64(x: f64) -> u64 {
    if x.is_nan() { F64_QNAN } else { x.to_bits() }
}

fn min_num_f32(a: u32, b: u32) -> u32 {
    match (is_nan_f32(a), is_nan_f32(b)) {
        (true, true) => F32_QNAN,
        (true, false) => b,
        (false, true) => a,
        (false, false) => {
            let fa = f32::from_bits(a);
            let fb = f32::from_bits(b);
            if fa < fb {
                a
            } else if fb < fa {
                b
            } else if (a & 0x8000_0000) != 0 {
                a
            } else {
                b
            }
        }
    }
}

fn max_num_f32(a: u32, b: u32) -> u32 {
    match (is_nan_f32(a), is_nan_f32(b)) {
        (true, true) => F32_QNAN,
        (true, false) => b,
        (false, true) => a,
        (false, false) => {
            let fa = f32::from_bits(a);
            let fb = f32::from_bits(b);
            if fa > fb {
                a
            } else if fb > fa {
                b
            } else if (a & 0x8000_0000) == 0 {
                a
            } else {
                b
            }
        }
    }
}

fn min_num_f64(a: u64, b: u64) -> u64 {
    match (is_nan_f64(a), is_nan_f64(b)) {
        (true, true) => F64_QNAN,
        (true, false) => b,
        (false, true) => a,
        (false, false) => {
            let fa = f64::from_bits(a);
            let fb = f64::from_bits(b);
            if fa < fb {
                a
            } else if fb < fa {
                b
            } else if (a & 0x8000_0000_0000_0000) != 0 {
                a
            } else {
                b
            }
        }
    }
}

fn max_num_f64(a: u64, b: u64) -> u64 {
    match (is_nan_f64(a), is_nan_f64(b)) {
        (true, true) => F64_QNAN,
        (true, false) => b,
        (false, true) => a,
        (false, false) => {
            let fa = f64::from_bits(a);
            let fb = f64::from_bits(b);
            if fa > fb {
                a
            } else if fb > fa {
                b
            } else if (a & 0x8000_0000_0000_0000) == 0 {
                a
            } else {
                b
            }
        }
    }
}

fn next_up_f32(b: u32) -> u32 {
    if is_nan_f32(b) {
        return F32_QNAN;
    }
    if b == 0x7f80_0000 {
        return b;
    }
    if (b & 0x7fff_ffff) == 0 {
        return 0x0000_0001;
    }
    if (b & 0x8000_0000) == 0 { b + 1 } else { b - 1 }
}

fn next_down_f32(b: u32) -> u32 {
    if is_nan_f32(b) {
        F32_QNAN
    } else {
        next_up_f32(b ^ 0x8000_0000) ^ 0x8000_0000
    }
}

fn next_up_f64(b: u64) -> u64 {
    if is_nan_f64(b) {
        return F64_QNAN;
    }
    if b == 0x7ff0_0000_0000_0000 {
        return b;
    }
    if (b & 0x7fff_ffff_ffff_ffff) == 0 {
        return 0x0000_0000_0000_0001;
    }
    if (b & 0x8000_0000_0000_0000) == 0 {
        b + 1
    } else {
        b - 1
    }
}

fn next_down_f64(b: u64) -> u64 {
    if is_nan_f64(b) {
        F64_QNAN
    } else {
        next_up_f64(b ^ 0x8000_0000_0000_0000) ^ 0x8000_0000_0000_0000
    }
}

fn round_signed(n: &BigInt, den: &BigUint, p: u32, e_bits: u32, mode: RoundMode) -> u64 {
    round_ratio_to_float(n.sign() == Sign::Minus, n.magnitude(), den, p, e_bits, mode)
}

pub fn f32_from_rat(r: &Rational, mode: RoundMode) -> u32 {
    round_signed(r.numerator(), r.denominator(), 24, 8, mode) as u32
}

pub fn f64_from_rat(r: &Rational, mode: RoundMode) -> u64 {
    round_signed(r.numerator(), r.denominator(), 53, 11, mode)
}

pub fn f32_from_int(n: &BigInt) -> u32 {
    round_signed(n, &BigUint::from(1u8), 24, 8, RoundMode::NearestEven) as u32
}

pub fn f64_from_int(n: &BigInt) -> u64 {
    round_signed(n, &BigUint::from(1u8), 53, 11, RoundMode::NearestEven)
}

fn bits_to_rat(neg: bool, exp: u32, frac: u64, p: u32, bias: i32) -> Option<Rational> {
    if exp == ((bias as u32) * 2 + 1) {
        return None;
    }
    if exp == 0 && frac == 0 {
        return Some(Rational::zero());
    }
    let (mut sig, mut exp2) = if exp == 0 {
        (frac, 1 - bias - (p as i32 - 1))
    } else {
        (
            (1u64 << (p - 1)) | frac,
            (exp as i32) - bias - (p as i32 - 1),
        )
    };
    while sig & 1 == 0 && exp2 < 0 {
        sig >>= 1;
        exp2 += 1;
    }
    let (num, den) = if exp2 >= 0 {
        (BigUint::from(sig) << (exp2 as u32), BigUint::from(1u8))
    } else {
        (BigUint::from(sig), BigUint::from(1u8) << ((-exp2) as u32))
    };
    let num = if neg {
        -BigInt::from(num)
    } else {
        BigInt::from(num)
    };
    Rational::from_parts(num, den)
}

pub fn f32_to_rat(b: u32) -> Option<Rational> {
    bits_to_rat(
        (b & 0x8000_0000) != 0,
        (b >> 23) & 0xff,
        u64::from(b & 0x007f_ffff),
        24,
        127,
    )
}

pub fn f64_to_rat(b: u64) -> Option<Rational> {
    bits_to_rat(
        (b & 0x8000_0000_0000_0000) != 0,
        ((b >> 52) & 0x7ff) as u32,
        b & 0x000f_ffff_ffff_ffff,
        53,
        1023,
    )
}

pub enum FloatArg<'a> {
    Float(FloatBits),
    Int(&'a BigInt),
    Rat(&'a Rational),
    Bits32(u32),
    Bits64(u64),
}

pub enum FloatOut {
    Float(FloatBits),
    Bits32(u32),
    Bits64(u64),
    Bool(bool),
    OptRat(Option<Rational>),
    OptInt(Option<BigInt>),
}

pub fn eval_f32(method: &str, args: &[FloatArg<'_>]) -> Result<FloatOut> {
    Ok(match (method, args) {
        ("from_bits", [FloatArg::Bits32(b)]) => FloatOut::Float(FloatBits::F32(*b)),
        ("bits", [FloatArg::Float(FloatBits::F32(b))]) => FloatOut::Bits32(*b),
        ("from_int", [FloatArg::Int(n)]) => FloatOut::Float(FloatBits::F32(f32_from_int(n))),
        ("from_rat", [FloatArg::Rat(r)]) => {
            FloatOut::Float(FloatBits::F32(f32_from_rat(r, RoundMode::NearestEven)))
        }
        ("from_rat_down", [FloatArg::Rat(r)]) => {
            FloatOut::Float(FloatBits::F32(f32_from_rat(r, RoundMode::Down)))
        }
        ("from_rat_up", [FloatArg::Rat(r)]) => {
            FloatOut::Float(FloatBits::F32(f32_from_rat(r, RoundMode::Up)))
        }
        ("to_rat", [FloatArg::Float(FloatBits::F32(b))]) => FloatOut::OptRat(f32_to_rat(*b)),
        ("to_int_trunc", [FloatArg::Float(FloatBits::F32(b))]) => {
            FloatOut::OptInt(f32_to_rat(*b).map(|r| r.trunc()))
        }
        ("from_f64", [FloatArg::Float(FloatBits::F64(b))]) => {
            FloatOut::Float(FloatBits::F32(if is_nan_f64(*b) {
                F32_QNAN
            } else {
                (f64::from_bits(*b) as f32).to_bits()
            }))
        }
        ("negate", [FloatArg::Float(FloatBits::F32(b))]) => {
            FloatOut::Float(FloatBits::F32(*b ^ 0x8000_0000))
        }
        ("abs", [FloatArg::Float(FloatBits::F32(b))]) => {
            FloatOut::Float(FloatBits::F32(*b & 0x7fff_ffff))
        }
        ("sqrt", [FloatArg::Float(FloatBits::F32(b))]) => {
            FloatOut::Float(FloatBits::F32(canon_f32(f32::from_bits(*b).sqrt())))
        }
        ("next_up", [FloatArg::Float(FloatBits::F32(b))]) => {
            FloatOut::Float(FloatBits::F32(next_up_f32(*b)))
        }
        ("next_down", [FloatArg::Float(FloatBits::F32(b))]) => {
            FloatOut::Float(FloatBits::F32(next_down_f32(*b)))
        }
        ("is_finite", [FloatArg::Float(FloatBits::F32(b))]) => FloatOut::Bool(is_finite_f32(*b)),
        ("is_nan", [FloatArg::Float(FloatBits::F32(b))]) => FloatOut::Bool(is_nan_f32(*b)),
        ("is_infinite", [FloatArg::Float(FloatBits::F32(b))]) => FloatOut::Bool(is_inf_f32(*b)),
        (
            "add" | "subtract" | "multiply" | "divide" | "copysign" | "min_num" | "max_num"
            | "same" | "lt" | "le",
            [
                FloatArg::Float(FloatBits::F32(a)),
                FloatArg::Float(FloatBits::F32(b)),
            ],
        ) => {
            let fa = f32::from_bits(*a);
            let fb = f32::from_bits(*b);
            match method {
                "add" => FloatOut::Float(FloatBits::F32(canon_f32(fa + fb))),
                "subtract" => FloatOut::Float(FloatBits::F32(canon_f32(fa - fb))),
                "multiply" => FloatOut::Float(FloatBits::F32(canon_f32(fa * fb))),
                "divide" => FloatOut::Float(FloatBits::F32(canon_f32(fa / fb))),
                "copysign" => {
                    FloatOut::Float(FloatBits::F32((*a & 0x7fff_ffff) | (*b & 0x8000_0000)))
                }
                "min_num" => FloatOut::Float(FloatBits::F32(min_num_f32(*a, *b))),
                "max_num" => FloatOut::Float(FloatBits::F32(max_num_f32(*a, *b))),
                "same" => FloatOut::Bool(!is_nan_f32(*a) && !is_nan_f32(*b) && fa == fb),
                "lt" => FloatOut::Bool(!is_nan_f32(*a) && !is_nan_f32(*b) && fa < fb),
                "le" => FloatOut::Bool(!is_nan_f32(*a) && !is_nan_f32(*b) && fa <= fb),
                _ => unreachable!(),
            }
        }
        _ => return Err(format!("unknown float primitive 'numeric.F32.{method}'")),
    })
}

pub fn eval_f64(method: &str, args: &[FloatArg<'_>]) -> Result<FloatOut> {
    Ok(match (method, args) {
        ("from_bits", [FloatArg::Bits64(b)]) => FloatOut::Float(FloatBits::F64(*b)),
        ("bits", [FloatArg::Float(FloatBits::F64(b))]) => FloatOut::Bits64(*b),
        ("from_int", [FloatArg::Int(n)]) => FloatOut::Float(FloatBits::F64(f64_from_int(n))),
        ("from_rat", [FloatArg::Rat(r)]) => {
            FloatOut::Float(FloatBits::F64(f64_from_rat(r, RoundMode::NearestEven)))
        }
        ("from_rat_down", [FloatArg::Rat(r)]) => {
            FloatOut::Float(FloatBits::F64(f64_from_rat(r, RoundMode::Down)))
        }
        ("from_rat_up", [FloatArg::Rat(r)]) => {
            FloatOut::Float(FloatBits::F64(f64_from_rat(r, RoundMode::Up)))
        }
        ("to_rat", [FloatArg::Float(FloatBits::F64(b))]) => FloatOut::OptRat(f64_to_rat(*b)),
        ("to_int_trunc", [FloatArg::Float(FloatBits::F64(b))]) => {
            FloatOut::OptInt(f64_to_rat(*b).map(|r| r.trunc()))
        }
        ("from_f32", [FloatArg::Float(FloatBits::F32(b))]) => {
            FloatOut::Float(FloatBits::F64(if is_nan_f32(*b) {
                F64_QNAN
            } else {
                (f32::from_bits(*b) as f64).to_bits()
            }))
        }
        ("negate", [FloatArg::Float(FloatBits::F64(b))]) => {
            FloatOut::Float(FloatBits::F64(*b ^ 0x8000_0000_0000_0000))
        }
        ("abs", [FloatArg::Float(FloatBits::F64(b))]) => {
            FloatOut::Float(FloatBits::F64(*b & 0x7fff_ffff_ffff_ffff))
        }
        ("sqrt", [FloatArg::Float(FloatBits::F64(b))]) => {
            FloatOut::Float(FloatBits::F64(canon_f64(f64::from_bits(*b).sqrt())))
        }
        ("next_up", [FloatArg::Float(FloatBits::F64(b))]) => {
            FloatOut::Float(FloatBits::F64(next_up_f64(*b)))
        }
        ("next_down", [FloatArg::Float(FloatBits::F64(b))]) => {
            FloatOut::Float(FloatBits::F64(next_down_f64(*b)))
        }
        ("is_finite", [FloatArg::Float(FloatBits::F64(b))]) => FloatOut::Bool(is_finite_f64(*b)),
        ("is_nan", [FloatArg::Float(FloatBits::F64(b))]) => FloatOut::Bool(is_nan_f64(*b)),
        ("is_infinite", [FloatArg::Float(FloatBits::F64(b))]) => FloatOut::Bool(is_inf_f64(*b)),
        (
            "add" | "subtract" | "multiply" | "divide" | "copysign" | "min_num" | "max_num"
            | "same" | "lt" | "le",
            [
                FloatArg::Float(FloatBits::F64(a)),
                FloatArg::Float(FloatBits::F64(b)),
            ],
        ) => {
            let fa = f64::from_bits(*a);
            let fb = f64::from_bits(*b);
            match method {
                "add" => FloatOut::Float(FloatBits::F64(canon_f64(fa + fb))),
                "subtract" => FloatOut::Float(FloatBits::F64(canon_f64(fa - fb))),
                "multiply" => FloatOut::Float(FloatBits::F64(canon_f64(fa * fb))),
                "divide" => FloatOut::Float(FloatBits::F64(canon_f64(fa / fb))),
                "copysign" => FloatOut::Float(FloatBits::F64(
                    (*a & 0x7fff_ffff_ffff_ffff) | (*b & 0x8000_0000_0000_0000),
                )),
                "min_num" => FloatOut::Float(FloatBits::F64(min_num_f64(*a, *b))),
                "max_num" => FloatOut::Float(FloatBits::F64(max_num_f64(*a, *b))),
                "same" => FloatOut::Bool(!is_nan_f64(*a) && !is_nan_f64(*b) && fa == fb),
                "lt" => FloatOut::Bool(!is_nan_f64(*a) && !is_nan_f64(*b) && fa < fb),
                "le" => FloatOut::Bool(!is_nan_f64(*a) && !is_nan_f64(*b) && fa <= fb),
                _ => unreachable!(),
            }
        }
        _ => return Err(format!("unknown float primitive 'numeric.F64.{method}'")),
    })
}

impl Value {
    pub fn float_val(f: FloatBits) -> Self {
        Self(Rc::new(Node::Float(f)))
    }

    pub fn float_bits(&self) -> Result<FloatBits> {
        match &*self.0 {
            Node::Float(f) => Ok(*f),
            Node::Record {
                tag: "builtin.Refined",
                fields,
                ..
            } => fields
                .iter()
                .find(|(k, _)| *k == "value")
                .ok_or("missing refined input")?
                .1
                .float_bits(),
            _ => Err("not a float".into()),
        }
    }

    pub(crate) fn float_primitive(f64_mode: bool, method: &str, args: &[Self]) -> Result<Self> {
        let out = match (f64_mode, method, args) {
            (false, "from_bits", [a]) => {
                let MachineInt::U32(b) = a.machine_int()? else {
                    return Err("expected U32".into());
                };
                eval_f32(method, &[FloatArg::Bits32(b)])?
            }
            (true, "from_bits", [a]) => {
                let MachineInt::U64(b) = a.machine_int()? else {
                    return Err("expected U64".into());
                };
                eval_f64(method, &[FloatArg::Bits64(b)])?
            }
            (is_f64, "from_int", [a]) => {
                let i = a.integer()?;
                if is_f64 {
                    eval_f64(method, &[FloatArg::Int(i)])?
                } else {
                    eval_f32(method, &[FloatArg::Int(i)])?
                }
            }
            (is_f64, "from_rat" | "from_rat_down" | "from_rat_up", [a]) => {
                let r = a.rational()?;
                if is_f64 {
                    eval_f64(method, &[FloatArg::Rat(r)])?
                } else {
                    eval_f32(method, &[FloatArg::Rat(r)])?
                }
            }
            (false, m, [a]) => eval_f32(m, &[FloatArg::Float(a.float_bits()?)])?,
            (true, m, [a]) => eval_f64(m, &[FloatArg::Float(a.float_bits()?)])?,
            (false, m, [a, b]) => eval_f32(
                m,
                &[
                    FloatArg::Float(a.float_bits()?),
                    FloatArg::Float(b.float_bits()?),
                ],
            )?,
            (true, m, [a, b]) => eval_f64(
                m,
                &[
                    FloatArg::Float(a.float_bits()?),
                    FloatArg::Float(b.float_bits()?),
                ],
            )?,
            _ => return Err(format!("bad arguments for float primitive '{method}'")),
        };
        Ok(match out {
            FloatOut::Float(f) => Self::float_val(f),
            FloatOut::Bits32(b) => Self::machine_int_val(MachineInt::U32(b)),
            FloatOut::Bits64(b) => Self::machine_int_val(MachineInt::U64(b)),
            FloatOut::Bool(b) => Self::boolean(b),
            FloatOut::OptRat(r) => Self::option(r.map(Self::rational_val), "Rat"),
            FloatOut::OptInt(n) => Self::option(n.map(Self::int), "Int"),
        })
    }
}
