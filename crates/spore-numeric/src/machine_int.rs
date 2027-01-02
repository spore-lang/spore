//! Fixed-width machine integer values and total arithmetic/bitwise operations.
use crate::Result;
use num_bigint::{BigInt, Sign};
use std::fmt;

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
        self.try_from_int(n).unwrap_or_else(|| {
            if n.sign() == Sign::Minus {
                self.min()
            } else {
                self.max()
            }
        })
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
        self.try_from_i128(i128::try_from(n).ok()?)
    }

    pub fn try_from_i128(self, n: i128) -> Option<MachineInt> {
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

    pub fn ty_name(self) -> &'static str {
        self.width().type_name()
    }

    pub fn to_bigint(self) -> BigInt {
        self.to_i128().into()
    }

    /// Lossless for every supported signed and unsigned width.
    pub fn to_i128(self) -> i128 {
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
        ("from_u8", [MachineArg::Val(m @ MachineInt::U8(_))])
        | ("from_u16", [MachineArg::Val(m @ MachineInt::U16(_))])
        | ("from_u32", [MachineArg::Val(m @ MachineInt::U32(_))])
        | ("from_i8", [MachineArg::Val(m @ MachineInt::I8(_))])
        | ("from_i16", [MachineArg::Val(m @ MachineInt::I16(_))])
        | ("from_i32", [MachineArg::Val(m @ MachineInt::I32(_))]) => {
            let v = width.try_from_i128(m.to_i128()).ok_or("out of range")?;
            return Ok(MachineOut::Val(v));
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
            return binary("subtract_sat", width.from_bits(0), *m);
        }
        ("negate_wrap", [MachineArg::Val(m)]) => {
            return binary("subtract_wrap", width.from_bits(0), *m);
        }
        ("negate_checked", [MachineArg::Val(m)]) => {
            return binary("subtract_checked", width.from_bits(0), *m);
        }
        ("bit_not", [MachineArg::Val(m)]) => {
            return Ok(MachineOut::Val(m.width().from_bits(!m.bits_u64())));
        }
        ("count_ones", [MachineArg::Val(m)]) => {
            let c = m.bits_u64().count_ones();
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

        (
            "shl" | "shr" | "rotate_left" | "rotate_right",
            [MachineArg::Val(x), MachineArg::Val(y)],
        ) => {
            let MachineInt::U8(k) = *y else {
                return Err("shift must be U8".into());
            };
            return Ok(MachineOut::Val(shift(method, *x, k)));
        }
        (_, [MachineArg::Val(x), MachineArg::Val(y)]) if x.width() == width => {
            return binary(method, *x, *y);
        }
        _ => {}
    }
    Err(format!(
        "unknown machine integer primitive '{ty_name}.{method}'"
    ))
}

// Keep the operand type for the operation. In particular, signed right shifts
// extend the sign even for counts at or above the width.
fn shift(method: &str, x: MachineInt, count: u8) -> MachineInt {
    use MachineInt::*;
    let n = u32::from(count);
    macro_rules! apply {
        ($kind:ident, $v:ident) => {
            $kind(match method {
                "shl" => $v.checked_shl(n).unwrap_or(0),
                "shr" => $v
                    .checked_shr(n)
                    .unwrap_or(if i128::from($v) < 0 { !0 } else { 0 }),
                "rotate_left" => $v.rotate_left(n),
                "rotate_right" => $v.rotate_right(n),
                _ => unreachable!(),
            })
        };
    }
    match x {
        U8(a) => apply!(U8, a),
        U16(a) => apply!(U16, a),
        U32(a) => apply!(U32, a),
        U64(a) => apply!(U64, a),
        I8(a) => apply!(I8, a),
        I16(a) => apply!(I16, a),
        I32(a) => apply!(I32, a),
        I64(a) => apply!(I64, a),
    }
}

// Each primitive uses the matching Rust overflow mode. Integer division here
// truncates toward zero, including when a negative dividend has a remainder.
fn binary(method: &str, x: MachineInt, y: MachineInt) -> Result<MachineOut> {
    use MachineInt::*;
    macro_rules! apply {
        ($kind:ident, $a:ident, $b:ident) => {{
            let value = |v| MachineOut::Val($kind(v));
            let checked = |v: Option<_>| MachineOut::Opt(v.map($kind));
            match method {
                "add_sat" => value($a.saturating_add($b)),
                "add_wrap" => value($a.wrapping_add($b)),
                "add_checked" => checked($a.checked_add($b)),
                "subtract_sat" => value($a.saturating_sub($b)),
                "subtract_wrap" => value($a.wrapping_sub($b)),
                "subtract_checked" => checked($a.checked_sub($b)),
                "multiply_sat" => value($a.saturating_mul($b)),
                "multiply_wrap" => value($a.wrapping_mul($b)),
                "multiply_checked" => checked($a.checked_mul($b)),
                "divide_checked" => checked($a.checked_div($b)),
                "divide" | "divide_sat" | "divide_wrap" | "remainder" if $b == 0 => {
                    return Err("division by zero".into());
                }
                "divide" | "divide_sat" => value($a.saturating_div($b)),
                "divide_wrap" => value($a.wrapping_div($b)),
                "remainder" => value($a.wrapping_rem($b)),
                "bit_and" => value($a & $b),
                "bit_or" => value($a | $b),
                "bit_xor" => value($a ^ $b),
                "same" => MachineOut::Bool($a == $b),
                "le" => MachineOut::Bool($a <= $b),
                _ => {
                    return Err(format!(
                        "unknown machine integer primitive '{}.{method}'",
                        x.ty_name()
                    ));
                }
            }
        }};
    }
    Ok(match (x, y) {
        (U8(a), U8(b)) => apply!(U8, a, b),
        (U16(a), U16(b)) => apply!(U16, a, b),
        (U32(a), U32(b)) => apply!(U32, a, b),
        (U64(a), U64(b)) => apply!(U64, a, b),
        (I8(a), I8(b)) => apply!(I8, a, b),
        (I16(a), I16(b)) => apply!(I16, a, b),
        (I32(a), I32(b)) => apply!(I32, a, b),
        (I64(a), I64(b)) => apply!(I64, a, b),
        _ => return Err("mismatched machine int widths".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::{MachineArg, MachineInt, MachineInt::*, MachineOut::*, Width, eval_op};

    #[test]
    fn signed_minimum_divided_by_minus_one_respects_the_overflow_mode() {
        for width in [Width::I8, Width::I16, Width::I32, Width::I64] {
            let op = |name, rhs| {
                eval_op(
                    width.type_name(),
                    name,
                    &[MachineArg::Val(width.min()), MachineArg::Val(rhs)],
                )
            };
            let minus_one = width.from_bits(u64::MAX);
            let zero = width.from_bits(0);
            assert!(matches!(op("divide_sat", minus_one), Ok(Val(v)) if v == width.max()));
            assert!(matches!(op("divide_wrap", minus_one), Ok(Val(v)) if v == width.min()));
            assert!(matches!(op("divide_checked", minus_one), Ok(Opt(None))));
            assert!(matches!(op("remainder", minus_one), Ok(Val(v)) if v == zero));
            assert!(matches!(op("divide_checked", zero), Ok(Opt(None))));
            assert!(op("divide_wrap", zero).is_err());
            assert!(op("remainder", zero).is_err());
        }
    }

    #[test]
    fn large_shifts_extend_the_sign_and_rotations_wrap_the_count() {
        let op = |x: MachineInt, name, n| {
            eval_op(
                x.ty_name(),
                name,
                &[MachineArg::Val(x), MachineArg::Val(U8(n))],
            )
        };
        assert!(matches!(op(I8(-128), "shr", 8), Ok(Val(I8(-1)))));
        assert!(matches!(op(U8(128), "shr", 8), Ok(Val(U8(0)))));
        assert!(matches!(op(I64(-2), "shr", 255), Ok(Val(I64(-1)))));
        assert!(matches!(op(I16(-2), "shl", 16), Ok(Val(I16(0)))));
        assert!(matches!(op(I8(-128), "rotate_left", 9), Ok(Val(I8(1)))));
    }

    #[test]
    fn a_shift_count_is_not_a_second_operand_for_arithmetic() {
        let args = [MachineArg::Val(U32(4)), MachineArg::Val(U8(1))];
        assert!(matches!(
            eval_op("numeric.U32", "shl", &args),
            Ok(Val(U32(8)))
        ));
        assert!(eval_op("numeric.U32", "add_sat", &args).is_err());
    }
}
