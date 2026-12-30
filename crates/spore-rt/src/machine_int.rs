//! Fixed-width machine integer values and total arithmetic/bitwise operations.
use crate::{Node, Result, Value};
use num_bigint::{BigInt, Sign};
use std::{fmt, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MachineInt {
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
}

impl fmt::Display for MachineInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::U8(v) => write!(f, "{v}u8"),
            Self::U16(v) => write!(f, "{v}u16"),
            Self::U32(v) => write!(f, "{v}u32"),
            Self::U64(v) => write!(f, "{v}u64"),
            Self::I8(v) => write!(f, "{v}i8"),
            Self::I16(v) => write!(f, "{v}i16"),
            Self::I32(v) => write!(f, "{v}i32"),
            Self::I64(v) => write!(f, "{v}i64"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Width {
    U8 = 0,
    U16 = 1,
    U32 = 2,
    U64 = 3,
    I8 = 4,
    I16 = 5,
    I32 = 6,
    I64 = 7,
}

impl Width {
    pub fn from_tag(tag: u32) -> Option<Self> {
        Some(match tag {
            0 => Self::U8,
            1 => Self::U16,
            2 => Self::U32,
            3 => Self::U64,
            4 => Self::I8,
            5 => Self::I16,
            6 => Self::I32,
            7 => Self::I64,
            _ => return None,
        })
    }

    pub fn from_type_name(name: &str) -> Option<Self> {
        Some(match name {
            "numeric.U8" => Self::U8,
            "numeric.U16" => Self::U16,
            "numeric.U32" => Self::U32,
            "numeric.U64" => Self::U64,
            "numeric.I8" => Self::I8,
            "numeric.I16" => Self::I16,
            "numeric.I32" => Self::I32,
            "numeric.I64" => Self::I64,
            _ => return None,
        })
    }

    pub fn type_name(self) -> &'static str {
        match self {
            Self::U8 => "numeric.U8",
            Self::U16 => "numeric.U16",
            Self::U32 => "numeric.U32",
            Self::U64 => "numeric.U64",
            Self::I8 => "numeric.I8",
            Self::I16 => "numeric.I16",
            Self::I32 => "numeric.I32",
            Self::I64 => "numeric.I64",
        }
    }

    pub fn from_bits(self, bits: u64) -> MachineInt {
        match self {
            Self::U8 => MachineInt::U8(bits as u8),
            Self::U16 => MachineInt::U16(bits as u16),
            Self::U32 => MachineInt::U32(bits as u32),
            Self::U64 => MachineInt::U64(bits),
            Self::I8 => MachineInt::I8(bits as u8 as i8),
            Self::I16 => MachineInt::I16(bits as u16 as i16),
            Self::I32 => MachineInt::I32(bits as u32 as i32),
            Self::I64 => MachineInt::I64(bits as i64),
        }
    }

    pub fn min(self) -> MachineInt {
        match self {
            Self::U8 => MachineInt::U8(u8::MIN),
            Self::U16 => MachineInt::U16(u16::MIN),
            Self::U32 => MachineInt::U32(u32::MIN),
            Self::U64 => MachineInt::U64(u64::MIN),
            Self::I8 => MachineInt::I8(i8::MIN),
            Self::I16 => MachineInt::I16(i16::MIN),
            Self::I32 => MachineInt::I32(i32::MIN),
            Self::I64 => MachineInt::I64(i64::MIN),
        }
    }

    pub fn max(self) -> MachineInt {
        match self {
            Self::U8 => MachineInt::U8(u8::MAX),
            Self::U16 => MachineInt::U16(u16::MAX),
            Self::U32 => MachineInt::U32(u32::MAX),
            Self::U64 => MachineInt::U64(u64::MAX),
            Self::I8 => MachineInt::I8(i8::MAX),
            Self::I16 => MachineInt::I16(i16::MAX),
            Self::I32 => MachineInt::I32(i32::MAX),
            Self::I64 => MachineInt::I64(i64::MAX),
        }
    }

    pub fn from_int_sat(self, n: &BigInt) -> MachineInt {
        match self {
            Self::U8 => MachineInt::U8(clamp_i128(n, 0, u8::MAX as i128) as u8),
            Self::U16 => MachineInt::U16(clamp_i128(n, 0, u16::MAX as i128) as u16),
            Self::U32 => MachineInt::U32(clamp_i128(n, 0, u32::MAX as i128) as u32),
            Self::U64 => {
                if n.sign() == Sign::Minus {
                    MachineInt::U64(0)
                } else {
                    MachineInt::U64(u64::try_from(n).unwrap_or(u64::MAX))
                }
            }
            Self::I8 => MachineInt::I8(clamp_i128(n, i8::MIN as i128, i8::MAX as i128) as i8),
            Self::I16 => MachineInt::I16(clamp_i128(n, i16::MIN as i128, i16::MAX as i128) as i16),
            Self::I32 => MachineInt::I32(clamp_i128(n, i32::MIN as i128, i32::MAX as i128) as i32),
            Self::I64 => {
                let min = BigInt::from(i64::MIN);
                let max = BigInt::from(i64::MAX);
                if n < &min {
                    MachineInt::I64(i64::MIN)
                } else if n > &max {
                    MachineInt::I64(i64::MAX)
                } else {
                    MachineInt::I64(i64::try_from(n).unwrap())
                }
            }
        }
    }

    pub fn from_int_wrap(self, n: &BigInt) -> MachineInt {
        let low = n.iter_u64_digits().next().unwrap_or(0);
        let low = if n.sign() == Sign::Minus {
            low.wrapping_neg()
        } else {
            low
        };
        self.from_bits(low)
    }

    pub fn try_from_int(self, n: &BigInt) -> Option<MachineInt> {
        Some(match self {
            Self::U8 => MachineInt::U8(u8::try_from(n).ok()?),
            Self::U16 => MachineInt::U16(u16::try_from(n).ok()?),
            Self::U32 => MachineInt::U32(u32::try_from(n).ok()?),
            Self::U64 => MachineInt::U64(u64::try_from(n).ok()?),
            Self::I8 => MachineInt::I8(i8::try_from(n).ok()?),
            Self::I16 => MachineInt::I16(i16::try_from(n).ok()?),
            Self::I32 => MachineInt::I32(i32::try_from(n).ok()?),
            Self::I64 => MachineInt::I64(i64::try_from(n).ok()?),
        })
    }
}

fn clamp_i128(n: &BigInt, lo: i128, hi: i128) -> i128 {
    match i128::try_from(n) {
        Ok(v) => v.clamp(lo, hi),
        Err(_) => {
            if n.sign() == Sign::Minus {
                lo
            } else {
                hi
            }
        }
    }
}

impl MachineInt {
    pub fn width(self) -> Width {
        match self {
            Self::U8(_) => Width::U8,
            Self::U16(_) => Width::U16,
            Self::U32(_) => Width::U32,
            Self::U64(_) => Width::U64,
            Self::I8(_) => Width::I8,
            Self::I16(_) => Width::I16,
            Self::I32(_) => Width::I32,
            Self::I64(_) => Width::I64,
        }
    }

    pub fn to_bigint(self) -> BigInt {
        match self {
            Self::U8(v) => v.into(),
            Self::U16(v) => v.into(),
            Self::U32(v) => v.into(),
            Self::U64(v) => v.into(),
            Self::I8(v) => v.into(),
            Self::I16(v) => v.into(),
            Self::I32(v) => v.into(),
            Self::I64(v) => v.into(),
        }
    }

    pub fn bits_u64(self) -> u64 {
        match self {
            Self::U8(v) => v as u64,
            Self::U16(v) => v as u64,
            Self::U32(v) => v as u64,
            Self::U64(v) => v,
            Self::I8(v) => v as u8 as u64,
            Self::I16(v) => v as u16 as u64,
            Self::I32(v) => v as u32 as u64,
            Self::I64(v) => v as u64,
        }
    }

    pub fn is_nonzero(self) -> bool {
        self.bits_u64() != 0
    }
}

pub enum MachineArg<'a> {
    Int(&'a BigInt),
    Val(MachineInt),
    Bytes(&'a [u8]),
}

pub enum MachineOut {
    Int(BigInt),
    Bool(bool),
    Val(MachineInt),
    Opt(Option<MachineInt>),
    Bytes(Vec<u8>),
}

pub fn eval_op(ty_name: &str, method: &str, args: &[MachineArg<'_>]) -> Result<MachineOut> {
    let width = Width::from_type_name(ty_name)
        .ok_or_else(|| format!("unknown numeric type '{ty_name}'"))?;
    match (method, args) {
        ("to_int", [MachineArg::Val(m)]) => return Ok(MachineOut::Int(m.to_bigint())),
        ("from_int_sat", [MachineArg::Int(n)]) => {
            return Ok(MachineOut::Val(width.from_int_sat(n)));
        }
        ("from_int_wrap", [MachineArg::Int(n)]) => {
            return Ok(MachineOut::Val(width.from_int_wrap(n)));
        }
        ("try_from_int", [MachineArg::Int(n)]) => {
            return Ok(MachineOut::Opt(width.try_from_int(n)));
        }
        ("from_u8", [MachineArg::Val(MachineInt::U8(v))]) => {
            return Ok(MachineOut::Val(
                width
                    .try_from_int(&BigInt::from(*v))
                    .ok_or("out of range")?,
            ));
        }
        ("from_u16", [MachineArg::Val(MachineInt::U16(v))]) => {
            return Ok(MachineOut::Val(
                width
                    .try_from_int(&BigInt::from(*v))
                    .ok_or("out of range")?,
            ));
        }
        ("from_u32", [MachineArg::Val(MachineInt::U32(v))]) => {
            return Ok(MachineOut::Val(
                width
                    .try_from_int(&BigInt::from(*v))
                    .ok_or("out of range")?,
            ));
        }
        ("from_i8", [MachineArg::Val(MachineInt::I8(v))]) => {
            return Ok(MachineOut::Val(
                width
                    .try_from_int(&BigInt::from(*v))
                    .ok_or("out of range")?,
            ));
        }
        ("from_i16", [MachineArg::Val(MachineInt::I16(v))]) => {
            return Ok(MachineOut::Val(
                width
                    .try_from_int(&BigInt::from(*v))
                    .ok_or("out of range")?,
            ));
        }
        ("from_i32", [MachineArg::Val(MachineInt::I32(v))]) => {
            return Ok(MachineOut::Val(
                width
                    .try_from_int(&BigInt::from(*v))
                    .ok_or("out of range")?,
            ));
        }
        ("from_signed_bits" | "from_unsigned_bits", [MachineArg::Val(m)]) => {
            return Ok(MachineOut::Val(width.from_bits(m.bits_u64())));
        }
        ("to_signed_bits", [MachineArg::Val(m)]) => {
            let target = match width {
                Width::U8 => Width::I8,
                Width::U16 => Width::I16,
                Width::U32 => Width::I32,
                Width::U64 => Width::I64,
                _ => return Err("not unsigned".into()),
            };
            return Ok(MachineOut::Val(target.from_bits(m.bits_u64())));
        }
        ("to_unsigned_bits", [MachineArg::Val(m)]) => {
            let target = match width {
                Width::I8 => Width::U8,
                Width::I16 => Width::U16,
                Width::I32 => Width::U32,
                Width::I64 => Width::U64,
                _ => return Err("not signed".into()),
            };
            return Ok(MachineOut::Val(target.from_bits(m.bits_u64())));
        }
        ("negate_sat", [MachineArg::Val(m)]) => {
            return Ok(MachineOut::Val(width.from_int_sat(&(-m.to_bigint()))));
        }
        ("negate_wrap", [MachineArg::Val(m)]) => {
            return Ok(MachineOut::Val(width.from_int_wrap(&(-m.to_bigint()))));
        }
        ("negate_checked", [MachineArg::Val(m)]) => {
            return Ok(MachineOut::Opt(width.try_from_int(&(-m.to_bigint()))));
        }
        ("bit_not", [MachineArg::Val(m)]) => {
            return Ok(MachineOut::Val(match m {
                MachineInt::U8(v) => MachineInt::U8(!v),
                MachineInt::U16(v) => MachineInt::U16(!v),
                MachineInt::U32(v) => MachineInt::U32(!v),
                MachineInt::U64(v) => MachineInt::U64(!v),
                MachineInt::I8(v) => MachineInt::I8(!v),
                MachineInt::I16(v) => MachineInt::I16(!v),
                MachineInt::I32(v) => MachineInt::I32(!v),
                MachineInt::I64(v) => MachineInt::I64(!v),
            }));
        }
        ("count_ones", [MachineArg::Val(m)]) => {
            let c = match m {
                MachineInt::U8(v) => v.count_ones(),
                MachineInt::U16(v) => v.count_ones(),
                MachineInt::U32(v) => v.count_ones(),
                MachineInt::U64(v) => v.count_ones(),
                MachineInt::I8(v) => v.count_ones(),
                MachineInt::I16(v) => v.count_ones(),
                MachineInt::I32(v) => v.count_ones(),
                MachineInt::I64(v) => v.count_ones(),
            };
            return Ok(MachineOut::Val(MachineInt::U8(c as u8)));
        }
        ("leading_zeros", [MachineArg::Val(m)]) => {
            let c = match m {
                MachineInt::U8(v) => v.leading_zeros(),
                MachineInt::U16(v) => v.leading_zeros(),
                MachineInt::U32(v) => v.leading_zeros(),
                MachineInt::U64(v) => v.leading_zeros(),
                MachineInt::I8(v) => v.leading_zeros(),
                MachineInt::I16(v) => v.leading_zeros(),
                MachineInt::I32(v) => v.leading_zeros(),
                MachineInt::I64(v) => v.leading_zeros(),
            };
            return Ok(MachineOut::Val(MachineInt::U8(c as u8)));
        }
        ("trailing_zeros", [MachineArg::Val(m)]) => {
            let c = match m {
                MachineInt::U8(v) => v.trailing_zeros(),
                MachineInt::U16(v) => v.trailing_zeros(),
                MachineInt::U32(v) => v.trailing_zeros(),
                MachineInt::U64(v) => v.trailing_zeros(),
                MachineInt::I8(v) => v.trailing_zeros(),
                MachineInt::I16(v) => v.trailing_zeros(),
                MachineInt::I32(v) => v.trailing_zeros(),
                MachineInt::I64(v) => v.trailing_zeros(),
            };
            return Ok(MachineOut::Val(MachineInt::U8(c as u8)));
        }
        ("to_le_bytes" | "to_be_bytes", [MachineArg::Val(m)]) => {
            let be = method == "to_be_bytes";
            let bytes = match (m, be) {
                (MachineInt::U16(v), false) => v.to_le_bytes().to_vec(),
                (MachineInt::U16(v), true) => v.to_be_bytes().to_vec(),
                (MachineInt::U32(v), false) => v.to_le_bytes().to_vec(),
                (MachineInt::U32(v), true) => v.to_be_bytes().to_vec(),
                (MachineInt::U64(v), false) => v.to_le_bytes().to_vec(),
                (MachineInt::U64(v), true) => v.to_be_bytes().to_vec(),
                _ => return Err("unsupported endianness operation".into()),
            };
            return Ok(MachineOut::Bytes(bytes));
        }
        ("from_le_bytes" | "from_be_bytes", [MachineArg::Bytes(bytes)]) => {
            let be = method == "from_be_bytes";
            let decoded = match (width, *bytes, be) {
                (Width::U16, [a, b], false) => Some(MachineInt::U16(u16::from_le_bytes([*a, *b]))),
                (Width::U16, [a, b], true) => Some(MachineInt::U16(u16::from_be_bytes([*a, *b]))),
                (Width::U32, [a, b, c, d], false) => {
                    Some(MachineInt::U32(u32::from_le_bytes([*a, *b, *c, *d])))
                }
                (Width::U32, [a, b, c, d], true) => {
                    Some(MachineInt::U32(u32::from_be_bytes([*a, *b, *c, *d])))
                }
                (Width::U64, [a, b, c, d, e, f, g, h], false) => {
                    Some(MachineInt::U64(u64::from_le_bytes([
                        *a, *b, *c, *d, *e, *f, *g, *h,
                    ])))
                }
                (Width::U64, [a, b, c, d, e, f, g, h], true) => {
                    Some(MachineInt::U64(u64::from_be_bytes([
                        *a, *b, *c, *d, *e, *f, *g, *h,
                    ])))
                }
                (Width::U16 | Width::U32 | Width::U64, _, _) => None,
                _ => return Err("unsupported endianness operation".into()),
            };
            return Ok(MachineOut::Opt(decoded));
        }
        (_, [MachineArg::Val(x), MachineArg::Val(y)]) => {
            let ix = x.to_bigint();
            let iy = y.to_bigint();
            match method {
                "add_sat" => return Ok(MachineOut::Val(width.from_int_sat(&(ix + iy)))),
                "add_wrap" => return Ok(MachineOut::Val(width.from_int_wrap(&(ix + iy)))),
                "add_checked" => return Ok(MachineOut::Opt(width.try_from_int(&(ix + iy)))),
                "subtract_sat" => return Ok(MachineOut::Val(width.from_int_sat(&(ix - iy)))),
                "subtract_wrap" => return Ok(MachineOut::Val(width.from_int_wrap(&(ix - iy)))),
                "subtract_checked" => return Ok(MachineOut::Opt(width.try_from_int(&(ix - iy)))),
                "multiply_sat" => return Ok(MachineOut::Val(width.from_int_sat(&(ix * iy)))),
                "multiply_wrap" => return Ok(MachineOut::Val(width.from_int_wrap(&(ix * iy)))),
                "multiply_checked" => return Ok(MachineOut::Opt(width.try_from_int(&(ix * iy)))),
                "same" => return Ok(MachineOut::Bool(ix == iy)),
                "le" => return Ok(MachineOut::Bool(ix <= iy)),
                "divide" | "divide_sat" => {
                    if !y.is_nonzero() {
                        return Err("division by zero".into());
                    }
                    return Ok(MachineOut::Val(width.from_int_sat(&(ix / iy))));
                }
                "divide_wrap" => {
                    if !y.is_nonzero() {
                        return Err("division by zero".into());
                    }
                    return Ok(MachineOut::Val(width.from_int_wrap(&(ix / iy))));
                }
                "divide_checked" => {
                    let res = if y.is_nonzero() {
                        width.try_from_int(&(ix / iy))
                    } else {
                        None
                    };
                    return Ok(MachineOut::Opt(res));
                }
                "remainder" => {
                    if !y.is_nonzero() {
                        return Err("division by zero".into());
                    }
                    let rem = if ix == width.min().to_bigint() && iy == BigInt::from(-1) {
                        BigInt::from(0)
                    } else {
                        ix % iy
                    };
                    return Ok(MachineOut::Val(width.from_int_wrap(&rem)));
                }
                "bit_and" => {
                    return Ok(MachineOut::Val(match (x, y) {
                        (MachineInt::U8(a), MachineInt::U8(b)) => MachineInt::U8(a & b),
                        (MachineInt::U16(a), MachineInt::U16(b)) => MachineInt::U16(a & b),
                        (MachineInt::U32(a), MachineInt::U32(b)) => MachineInt::U32(a & b),
                        (MachineInt::U64(a), MachineInt::U64(b)) => MachineInt::U64(a & b),
                        (MachineInt::I8(a), MachineInt::I8(b)) => MachineInt::I8(a & b),
                        (MachineInt::I16(a), MachineInt::I16(b)) => MachineInt::I16(a & b),
                        (MachineInt::I32(a), MachineInt::I32(b)) => MachineInt::I32(a & b),
                        (MachineInt::I64(a), MachineInt::I64(b)) => MachineInt::I64(a & b),
                        _ => return Err("mismatched machine int widths".into()),
                    }));
                }
                "bit_or" => {
                    return Ok(MachineOut::Val(match (x, y) {
                        (MachineInt::U8(a), MachineInt::U8(b)) => MachineInt::U8(a | b),
                        (MachineInt::U16(a), MachineInt::U16(b)) => MachineInt::U16(a | b),
                        (MachineInt::U32(a), MachineInt::U32(b)) => MachineInt::U32(a | b),
                        (MachineInt::U64(a), MachineInt::U64(b)) => MachineInt::U64(a | b),
                        (MachineInt::I8(a), MachineInt::I8(b)) => MachineInt::I8(a | b),
                        (MachineInt::I16(a), MachineInt::I16(b)) => MachineInt::I16(a | b),
                        (MachineInt::I32(a), MachineInt::I32(b)) => MachineInt::I32(a | b),
                        (MachineInt::I64(a), MachineInt::I64(b)) => MachineInt::I64(a | b),
                        _ => return Err("mismatched machine int widths".into()),
                    }));
                }
                "bit_xor" => {
                    return Ok(MachineOut::Val(match (x, y) {
                        (MachineInt::U8(a), MachineInt::U8(b)) => MachineInt::U8(a ^ b),
                        (MachineInt::U16(a), MachineInt::U16(b)) => MachineInt::U16(a ^ b),
                        (MachineInt::U32(a), MachineInt::U32(b)) => MachineInt::U32(a ^ b),
                        (MachineInt::U64(a), MachineInt::U64(b)) => MachineInt::U64(a ^ b),
                        (MachineInt::I8(a), MachineInt::I8(b)) => MachineInt::I8(a ^ b),
                        (MachineInt::I16(a), MachineInt::I16(b)) => MachineInt::I16(a ^ b),
                        (MachineInt::I32(a), MachineInt::I32(b)) => MachineInt::I32(a ^ b),
                        (MachineInt::I64(a), MachineInt::I64(b)) => MachineInt::I64(a ^ b),
                        _ => return Err("mismatched machine int widths".into()),
                    }));
                }
                "shl" => {
                    let MachineInt::U8(k) = *y else {
                        return Err("shift must be U8".into());
                    };
                    let s = u32::from(k);
                    return Ok(MachineOut::Val(match x {
                        MachineInt::U8(a) => MachineInt::U8(a.checked_shl(s).unwrap_or(0)),
                        MachineInt::U16(a) => MachineInt::U16(a.checked_shl(s).unwrap_or(0)),
                        MachineInt::U32(a) => MachineInt::U32(a.checked_shl(s).unwrap_or(0)),
                        MachineInt::U64(a) => MachineInt::U64(a.checked_shl(s).unwrap_or(0)),
                        MachineInt::I8(a) => {
                            MachineInt::I8((*a as u8).checked_shl(s).unwrap_or(0) as i8)
                        }
                        MachineInt::I16(a) => {
                            MachineInt::I16((*a as u16).checked_shl(s).unwrap_or(0) as i16)
                        }
                        MachineInt::I32(a) => {
                            MachineInt::I32((*a as u32).checked_shl(s).unwrap_or(0) as i32)
                        }
                        MachineInt::I64(a) => {
                            MachineInt::I64((*a as u64).checked_shl(s).unwrap_or(0) as i64)
                        }
                    }));
                }
                "shr" => {
                    let MachineInt::U8(k) = *y else {
                        return Err("shift must be U8".into());
                    };
                    let s = u32::from(k);
                    return Ok(MachineOut::Val(match x {
                        MachineInt::U8(a) => MachineInt::U8(a.checked_shr(s).unwrap_or(0)),
                        MachineInt::U16(a) => MachineInt::U16(a.checked_shr(s).unwrap_or(0)),
                        MachineInt::U32(a) => MachineInt::U32(a.checked_shr(s).unwrap_or(0)),
                        MachineInt::U64(a) => MachineInt::U64(a.checked_shr(s).unwrap_or(0)),
                        MachineInt::I8(a) => {
                            MachineInt::I8(a.checked_shr(s).unwrap_or(if *a < 0 { -1 } else { 0 }))
                        }
                        MachineInt::I16(a) => {
                            MachineInt::I16(a.checked_shr(s).unwrap_or(if *a < 0 { -1 } else { 0 }))
                        }
                        MachineInt::I32(a) => {
                            MachineInt::I32(a.checked_shr(s).unwrap_or(if *a < 0 { -1 } else { 0 }))
                        }
                        MachineInt::I64(a) => {
                            MachineInt::I64(a.checked_shr(s).unwrap_or(if *a < 0 { -1 } else { 0 }))
                        }
                    }));
                }
                "rotate_left" => {
                    let MachineInt::U8(k) = *y else {
                        return Err("shift must be U8".into());
                    };
                    let s = u32::from(k);
                    return Ok(MachineOut::Val(match x {
                        MachineInt::U8(a) => MachineInt::U8(a.rotate_left(s)),
                        MachineInt::U16(a) => MachineInt::U16(a.rotate_left(s)),
                        MachineInt::U32(a) => MachineInt::U32(a.rotate_left(s)),
                        MachineInt::U64(a) => MachineInt::U64(a.rotate_left(s)),
                        MachineInt::I8(a) => MachineInt::I8(a.rotate_left(s)),
                        MachineInt::I16(a) => MachineInt::I16(a.rotate_left(s)),
                        MachineInt::I32(a) => MachineInt::I32(a.rotate_left(s)),
                        MachineInt::I64(a) => MachineInt::I64(a.rotate_left(s)),
                    }));
                }
                "rotate_right" => {
                    let MachineInt::U8(k) = *y else {
                        return Err("shift must be U8".into());
                    };
                    let s = u32::from(k);
                    return Ok(MachineOut::Val(match x {
                        MachineInt::U8(a) => MachineInt::U8(a.rotate_right(s)),
                        MachineInt::U16(a) => MachineInt::U16(a.rotate_right(s)),
                        MachineInt::U32(a) => MachineInt::U32(a.rotate_right(s)),
                        MachineInt::U64(a) => MachineInt::U64(a.rotate_right(s)),
                        MachineInt::I8(a) => MachineInt::I8(a.rotate_right(s)),
                        MachineInt::I16(a) => MachineInt::I16(a.rotate_right(s)),
                        MachineInt::I32(a) => MachineInt::I32(a.rotate_right(s)),
                        MachineInt::I64(a) => MachineInt::I64(a.rotate_right(s)),
                    }));
                }
                _ => {}
            }
        }
        _ => {}
    }
    Err(format!(
        "unknown machine integer primitive '{ty_name}.{method}'"
    ))
}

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
