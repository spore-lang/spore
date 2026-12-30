//! Pure arbitrary-precision rationals, fixed-width machine integers, Unicode
//! scalars, IEEE binary rounding for literals, and numeric literal parsing.
use num_bigint::{BigInt, BigUint, Sign};
use sporec_parser::Span;
use std::cmp::Ordering;
use std::fmt;

/// Exact rational number in canonical reduced form (`den > 0`, `gcd(|num|, den) == 1`).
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

    pub fn is_nonzero(&self) -> bool {
        self.num.sign() != Sign::NoSign
    }

    pub fn floor(&self) -> BigInt {
        super::normalize::divide(&self.num, &BigInt::from(self.den.clone()))
            .unwrap()
            .0
    }

    pub fn ceil(&self) -> BigInt {
        -self.negate().floor()
    }

    pub fn trunc(&self) -> BigInt {
        &self.num / BigInt::from(self.den.clone())
    }
}

/// Fixed-width machine integer values carried in Core terms and patterns.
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
pub enum Width {
    U8,
    U16,
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
}

impl Width {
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
        let low = low_u64(n);
        match self {
            Self::U8 => MachineInt::U8(low as u8),
            Self::U16 => MachineInt::U16(low as u16),
            Self::U32 => MachineInt::U32(low as u32),
            Self::U64 => MachineInt::U64(low),
            Self::I8 => MachineInt::I8(low as u8 as i8),
            Self::I16 => MachineInt::I16(low as u16 as i16),
            Self::I32 => MachineInt::I32(low as u32 as i32),
            Self::I64 => MachineInt::I64(low as i64),
        }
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

fn low_u64(n: &BigInt) -> u64 {
    let low = n.iter_u64_digits().next().unwrap_or(0);
    if n.sign() == Sign::Minus {
        low.wrapping_neg()
    } else {
        low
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

/// Bit-exact representation of IEEE 754 binary32 / binary64 literals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FloatBits {
    F32(u32),
    F64(u64),
}

impl FloatBits {
    pub fn ty_name(self) -> &'static str {
        match self {
            Self::F32(_) => "numeric.F32",
            Self::F64(_) => "numeric.F64",
        }
    }
}

impl fmt::Display for FloatBits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::F32(bits) => write!(f, "numeric.F32.from_bits({bits}u32)"),
            Self::F64(bits) => write!(f, "numeric.F64.from_bits({bits}u64)"),
        }
    }
}

#[derive(Clone, Copy)]
enum RoundMode {
    NearestEven,
}

fn cmp_pow2(a: &BigUint, b: &BigUint, exp: i64) -> Ordering {
    if exp >= 0 {
        a.cmp(&(b << (exp as usize)))
    } else {
        (a << ((-exp) as usize)).cmp(b)
    }
}

fn round_ratio_to_float(
    neg: bool,
    mag_num: &BigUint,
    den: &BigUint,
    p: u32,
    e_bits: u32,
    mode: RoundMode,
) -> u64 {
    let sign_bit = u64::from(neg) << (e_bits + p - 1);
    if mag_num.bits() == 0 {
        return sign_bit;
    }
    let bias = i64::from((1u32 << (e_bits - 1)) - 1);
    let max_exp = bias;
    let min_normal_exp = 1 - bias;
    let min_sub_exp = min_normal_exp - i64::from(p - 1);
    let mut k = (mag_num.bits() as i64) - (den.bits() as i64);
    while cmp_pow2(mag_num, den, k) == Ordering::Less {
        k -= 1;
    }
    while cmp_pow2(mag_num, den, k + 1) != Ordering::Less {
        k += 1;
    }
    let inf_bits = sign_bit | (((1u64 << e_bits) - 1) << (p - 1));
    if k > max_exp + 1 {
        return inf_bits;
    }
    if k < min_sub_exp - 1 {
        return sign_bit;
    }
    let e_sig = k.max(min_normal_exp) - i64::from(p - 1);
    let (s_num, s_den) = if e_sig <= 0 {
        (mag_num << ((-e_sig) as usize), den.clone())
    } else {
        (mag_num.clone(), den << (e_sig as usize))
    };
    let q_big = &s_num / &s_den;
    let rem = &s_num % &s_den;
    let mut q = u64::try_from(&q_big).unwrap_or(u64::MAX);
    match mode {
        RoundMode::NearestEven => {
            let twice: BigUint = &rem << 1u32;
            let inc = match twice.cmp(&s_den) {
                Ordering::Greater => true,
                Ordering::Equal => q & 1 == 1,
                Ordering::Less => false,
            };
            if inc {
                q += 1;
            }
        }
    }
    if k < min_normal_exp {
        // Subnormal or carries into minimum normal.
        sign_bit | q
    } else {
        let mut unbiased_exp = k;
        if q >= (1u64 << p) {
            q >>= 1;
            unbiased_exp += 1;
        }
        let exp_field = unbiased_exp + bias;
        if exp_field >= (1i64 << e_bits) - 1 {
            inf_bits
        } else {
            let frac = q & ((1u64 << (p - 1)) - 1);
            sign_bit | ((exp_field as u64) << (p - 1)) | frac
        }
    }
}

pub enum ParsedLiteral {
    Int(BigInt),
    Rat(Rational),
    MachineInt(MachineInt),
    Float(FloatBits),
}

pub fn has_machine_literal_suffix(raw: &str) -> bool {
    split_literal(raw)
        .map(|parts| parts.suffix)
        .is_some_and(|s| {
            matches!(
                s,
                "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64" | "f32" | "f64"
            )
        })
}

struct LiteralParts<'a> {
    radix: u32,
    int_digits: &'a str,
    frac_digits: Option<&'a str>,
    exp_digits: Option<(bool, &'a str)>,
    suffix: &'a str,
}

fn split_literal(raw: &str) -> Option<LiteralParts<'_>> {
    let (radix, body) = if let Some(rest) = raw.strip_prefix("0x") {
        (16, rest)
    } else if let Some(rest) = raw.strip_prefix("0o") {
        (8, rest)
    } else if let Some(rest) = raw.strip_prefix("0b") {
        (2, rest)
    } else {
        (10, raw)
    };
    let int_end = body
        .find(|c: char| !(c == '_' || c.is_digit(radix)))
        .unwrap_or(body.len());
    let int_digits = &body[..int_end];
    if !int_digits.bytes().any(|b| b != b'_') {
        return None;
    }
    let mut rest = &body[int_end..];
    let mut frac_digits = None;
    if radix == 10
        && let Some(after_dot) = rest.strip_prefix('.')
    {
        let frac_end = after_dot
            .find(|c: char| !(c == '_' || c.is_ascii_digit()))
            .unwrap_or(after_dot.len());
        frac_digits = Some(&after_dot[..frac_end]);
        rest = &after_dot[frac_end..];
    }
    let mut exp_digits = None;
    if radix == 10 && (rest.starts_with('e') || rest.starts_with('E')) {
        let after_e = &rest[1..];
        let (exp_neg, after_sign) = if let Some(s) = after_e.strip_prefix('-') {
            (true, s)
        } else if let Some(s) = after_e.strip_prefix('+') {
            (false, s)
        } else {
            (false, after_e)
        };
        if after_sign.starts_with(|c: char| c.is_ascii_digit()) {
            let exp_end = after_sign
                .find(|c: char| !(c == '_' || c.is_ascii_digit()))
                .unwrap_or(after_sign.len());
            exp_digits = Some((exp_neg, &after_sign[..exp_end]));
            rest = &after_sign[exp_end..];
        }
    }
    Some(LiteralParts {
        radix,
        int_digits,
        frac_digits,
        exp_digits,
        suffix: rest,
    })
}

fn decimal_ratio(parts: &LiteralParts<'_>) -> Option<(BigUint, i64, i64)> {
    let mut combined = parts.int_digits.replace('_', "");
    let mut frac_len = 0i64;
    if let Some(frac) = parts.frac_digits {
        let clean = frac.replace('_', "");
        frac_len = clean.len() as i64;
        combined.push_str(&clean);
    }
    let exp_val = match parts.exp_digits {
        Some((neg, raw_exp)) => {
            let e = raw_exp.replace('_', "").parse::<i64>().ok()?;
            if neg { -e } else { e }
        }
        None => 0,
    };
    let trimmed = combined.trim_end_matches('0');
    let zeros_trimmed = (combined.len() - trimmed.len()) as i64;
    let sig_str = trimmed.trim_start_matches('0');
    let sig_digits = sig_str.len() as i64;
    let mantissa = if sig_str.is_empty() {
        BigUint::from(0u8)
    } else {
        BigUint::parse_bytes(sig_str.as_bytes(), 10)?
    };
    let e10 = exp_val.checked_sub(frac_len)?.checked_add(zeros_trimmed)?;
    Some((mantissa, e10, sig_digits))
}

fn pow10(n: u32) -> BigUint {
    BigUint::from(10u8).pow(n)
}

pub fn parse_number_literal(raw: &str, negated: bool, span: Span) -> super::Result<ParsedLiteral> {
    let err = |msg: &str| super::error(span, "unsupported_literal", msg);
    let parts = split_literal(raw).ok_or_else(|| err("invalid numeric literal"))?;
    let has_fraction_or_exp = parts.frac_digits.is_some() || parts.exp_digits.is_some();
    match parts.suffix {
        "" if !has_fraction_or_exp => {
            let digits = parts.int_digits.replace('_', "");
            let mag = BigUint::parse_bytes(digits.as_bytes(), parts.radix)
                .ok_or_else(|| err("invalid integer literal"))?;
            let val = BigInt::from(mag);
            Ok(ParsedLiteral::Int(if negated { -val } else { val }))
        }
        "" => {
            let (mantissa, e10, _) =
                decimal_ratio(&parts).ok_or_else(|| err("invalid rational literal"))?;
            if mantissa.bits() == 0 {
                return Ok(ParsedLiteral::Rat(Rational::zero()));
            }
            let rat = if e10 >= 0 {
                let p = u32::try_from(e10).map_err(|_| err("exponent too large"))?;
                if p > 10_000 {
                    return Err(err("rational literal exponent out of range"));
                }
                let mag = mantissa * pow10(p);
                let num = BigInt::from(mag);
                Rational::from_bigint(if negated { -num } else { num })
            } else {
                let p = u32::try_from(-e10).map_err(|_| err("exponent too large"))?;
                if p > 10_000 {
                    return Err(err("rational literal exponent out of range"));
                }
                let num = BigInt::from(mantissa);
                Rational::from_parts(if negated { -num } else { num }, pow10(p))
            };
            Ok(ParsedLiteral::Rat(rat))
        }
        "f32" | "f64" => {
            if parts.radix != 10 {
                return Err(err("radix prefix is invalid on a float literal"));
            }
            let (mantissa, e10, sig_digits) =
                decimal_ratio(&parts).ok_or_else(|| err("invalid float literal"))?;
            let (p, e_bits) = if parts.suffix == "f32" {
                (24, 8)
            } else {
                (53, 11)
            };
            let bits = if mantissa.bits() == 0 {
                u64::from(negated) << (e_bits + p - 1)
            } else if e10.saturating_add(sig_digits).saturating_sub(1) > 310 {
                (u64::from(negated) << (e_bits + p - 1)) | (((1u64 << e_bits) - 1) << (p - 1))
            } else if e10.saturating_add(sig_digits) < -330 {
                u64::from(negated) << (e_bits + p - 1)
            } else {
                let (num, den) = if e10 >= 0 {
                    (mantissa * pow10(e10 as u32), BigUint::from(1u8))
                } else {
                    (mantissa, pow10((-e10) as u32))
                };
                round_ratio_to_float(negated, &num, &den, p, e_bits, RoundMode::NearestEven)
            };
            Ok(ParsedLiteral::Float(if parts.suffix == "f32" {
                FloatBits::F32(bits as u32)
            } else {
                FloatBits::F64(bits)
            }))
        }
        suffix => {
            let width = match suffix {
                "u8" => Width::U8,
                "u16" => Width::U16,
                "u32" => Width::U32,
                "u64" => Width::U64,
                "i8" => Width::I8,
                "i16" => Width::I16,
                "i32" => Width::I32,
                "i64" => Width::I64,
                _ => return Err(err(&format!("unknown numeric literal suffix '{suffix}'"))),
            };
            if has_fraction_or_exp {
                return Err(err(
                    "integer literal suffix does not accept fractions or exponents",
                ));
            }
            if negated && matches!(width, Width::U8 | Width::U16 | Width::U32 | Width::U64) {
                return Err(err("unsigned integer literal cannot be negative"));
            }
            let digits = parts.int_digits.replace('_', "");
            let mag = BigUint::parse_bytes(digits.as_bytes(), parts.radix)
                .ok_or_else(|| err("invalid integer literal"))?;
            let val = BigInt::from(mag);
            let val = if negated { -val } else { val };
            let m = width
                .try_from_int(&val)
                .ok_or_else(|| err(&format!("literal out of range for {suffix}")))?;
            Ok(ParsedLiteral::MachineInt(m))
        }
    }
}

pub fn static_machine_constant(name: &str) -> Option<MachineInt> {
    let (ty_name, field) = name.rsplit_once('.')?;
    let width = Width::from_type_name(ty_name)?;
    match field {
        "min" => Some(width.min()),
        "max" => Some(width.max()),
        _ => None,
    }
}

fn unwrap_refined(term: &super::T, eval: &mut dyn FnMut(&super::T) -> super::T) -> super::T {
    let v = eval(term);
    if let super::core::Form::Record(ty, fs) = &*v
        && ty.is("builtin.Refined")
        && let Some((_, inner)) = fs.iter().find(|(k, _)| k == "value")
    {
        return unwrap_refined(inner, eval);
    }
    v
}

/// Evaluates pure closed `builtin.Rat.*` operations in static/definitional reduction.
pub fn rational_primitive(
    op_name: &str,
    args: &[super::T],
    eval: &mut dyn FnMut(&super::T) -> super::T,
) -> Option<super::T> {
    use super::core::Form::{Bool, Integer, Rational as R};
    let method = op_name.strip_prefix("builtin.Rat.")?;
    match (method, args) {
        ("of_int", [a]) => {
            if let Integer(n) = &*eval(a) {
                return Some(R(Rational::from_bigint(n.clone())).into());
            }
        }
        ("of_pair", [a, b]) => {
            if let (Integer(n), Integer(d)) = (&*eval(a), &*unwrap_refined(b, eval))
                && let Some(r) = Rational::from_pair(n.clone(), d.clone())
            {
                return Some(R(r).into());
            }
        }
        ("numerator", [a]) => {
            if let R(r) = &*eval(a) {
                return Some(Integer(r.num.clone()).into());
            }
        }
        ("denominator", [a]) => {
            if let R(r) = &*eval(a) {
                return Some(Integer(BigInt::from(r.den.clone())).into());
            }
        }
        ("negate", [a]) => {
            if let R(r) = &*eval(a) {
                return Some(R(r.negate()).into());
            }
        }
        ("floor", [a]) => {
            if let R(r) = &*eval(a) {
                return Some(Integer(r.floor()).into());
            }
        }
        ("ceil", [a]) => {
            if let R(r) = &*eval(a) {
                return Some(Integer(r.ceil()).into());
            }
        }
        ("trunc", [a]) => {
            if let R(r) = &*eval(a) {
                return Some(Integer(r.trunc()).into());
            }
        }
        ("add" | "subtract" | "multiply" | "le" | "same", [a, b]) => {
            if let (R(x), R(y)) = (&*eval(a), &*eval(b)) {
                return Some(
                    match method {
                        "add" => R(x.add(y)),
                        "subtract" => R(x.subtract(y)),
                        "multiply" => R(x.multiply(y)),
                        "le" => Bool(x <= y),
                        "same" => Bool(x == y),
                        _ => unreachable!(),
                    }
                    .into(),
                );
            }
        }
        ("is_nonzero", [a]) => {
            if let R(r) = &*unwrap_refined(a, eval) {
                return Some(Bool(r.is_nonzero()).into());
            }
        }
        ("divide", [a, b]) => {
            if let (R(x), R(y)) = (&*eval(a), &*unwrap_refined(b, eval))
                && let Some(q) = x.divide(y)
            {
                return Some(R(q).into());
            }
        }
        _ => {}
    }
    None
}

/// Evaluates pure closed `builtin.Scalar.*` operations in static/definitional reduction.
pub fn scalar_primitive(
    op_name: &str,
    args: &[super::T],
    eval: &mut dyn FnMut(&super::T) -> super::T,
) -> Option<super::T> {
    use super::core::Form::{Bool, Integer, MachineInt as M, Nominal, Record, Scalar as S};
    let method = op_name.strip_prefix("builtin.Scalar.")?;
    let opt = |val: Option<char>| -> super::T {
        let variant = if val.is_some() { "Some" } else { "None" };
        let ty = super::T::from(Nominal(
            format!("builtin.Option.{variant}"),
            vec![super::T::builtin("Scalar")],
        ));
        let fields = val.map_or_else(Vec::new, |c| vec![("value".into(), S(c).into())]);
        Record(ty, fields).into()
    };
    match (method, args) {
        ("to_int", [a]) => {
            if let S(c) = &*eval(a) {
                return Some(Integer(BigInt::from(u32::from(*c))).into());
            }
        }
        ("to_u32", [a]) => {
            if let S(c) = &*eval(a) {
                return Some(M(MachineInt::U32(u32::from(*c))).into());
            }
        }
        ("try_from_int", [a]) => {
            if let Integer(n) = &*eval(a) {
                return Some(opt(u32::try_from(n).ok().and_then(char::from_u32)));
            }
        }
        ("try_from_u32", [a]) => {
            if let M(MachineInt::U32(n)) = &*eval(a) {
                return Some(opt(char::from_u32(*n)));
            }
        }
        ("same", [a, b]) => {
            if let (S(x), S(y)) = (&*eval(a), &*eval(b)) {
                return Some(Bool(x == y).into());
            }
        }
        ("le", [a, b]) => {
            if let (S(x), S(y)) = (&*eval(a), &*eval(b)) {
                return Some(Bool(x <= y).into());
            }
        }
        _ => {}
    }
    None
}

/// Evaluates pure closed `numeric.*` operations in static/definitional reduction.
pub fn machine_primitive(
    op_name: &str,
    args: &[super::T],
    eval: &mut dyn FnMut(&super::T) -> super::T,
) -> Option<super::T> {
    use super::core::Form::{Bool, Integer, MachineInt as M, Nominal, Record};
    let (ty_name, method) = op_name.rsplit_once('.')?;
    let width = Width::from_type_name(ty_name)?;
    let opt = |val: Option<MachineInt>| -> super::T {
        let variant = if val.is_some() { "Some" } else { "None" };
        let ty = super::T::from(Nominal(
            format!("builtin.Option.{variant}"),
            vec![super::T::named(width.type_name())],
        ));
        let fields = val.map_or_else(Vec::new, |m| vec![("value".into(), M(m).into())]);
        Record(ty, fields).into()
    };
    if let [a] = args {
        if method == "is_nonzero" {
            if let M(m) = &*unwrap_refined(a, eval) {
                return Some(Bool(m.is_nonzero()).into());
            }
            return None;
        }
        let va = eval(a);
        match (method, &*va) {
            ("to_int", M(m)) => return Some(Integer(m.to_bigint()).into()),
            ("from_int_sat", Integer(n)) => return Some(M(width.from_int_sat(n)).into()),
            ("from_int_wrap", Integer(n)) => return Some(M(width.from_int_wrap(n)).into()),
            ("try_from_int", Integer(n)) => return Some(opt(width.try_from_int(n))),
            ("from_u8", M(MachineInt::U8(v))) => {
                return Some(M(width.try_from_int(&BigInt::from(*v))?).into());
            }
            ("from_u16", M(MachineInt::U16(v))) => {
                return Some(M(width.try_from_int(&BigInt::from(*v))?).into());
            }
            ("from_u32", M(MachineInt::U32(v))) => {
                return Some(M(width.try_from_int(&BigInt::from(*v))?).into());
            }
            ("from_i8", M(MachineInt::I8(v))) => {
                return Some(M(width.try_from_int(&BigInt::from(*v))?).into());
            }
            ("from_i16", M(MachineInt::I16(v))) => {
                return Some(M(width.try_from_int(&BigInt::from(*v))?).into());
            }
            ("from_i32", M(MachineInt::I32(v))) => {
                return Some(M(width.try_from_int(&BigInt::from(*v))?).into());
            }
            ("from_signed_bits", M(m)) => {
                return Some(M(width.from_int_wrap(&BigInt::from(m.bits_u64()))).into());
            }
            ("to_signed_bits", M(m)) => {
                let target = match width {
                    Width::U8 => Width::I8,
                    Width::U16 => Width::I16,
                    Width::U32 => Width::I32,
                    Width::U64 => Width::I64,
                    _ => return None,
                };
                return Some(M(target.from_int_wrap(&BigInt::from(m.bits_u64()))).into());
            }
            ("from_unsigned_bits", M(m)) => {
                return Some(M(width.from_int_wrap(&BigInt::from(m.bits_u64()))).into());
            }
            ("to_unsigned_bits", M(m)) => {
                let target = match width {
                    Width::I8 => Width::U8,
                    Width::I16 => Width::U16,
                    Width::I32 => Width::U32,
                    Width::I64 => Width::U64,
                    _ => return None,
                };
                return Some(M(target.from_int_wrap(&BigInt::from(m.bits_u64()))).into());
            }
            ("negate_sat", M(m)) => return Some(M(width.from_int_sat(&(-m.to_bigint()))).into()),
            ("negate_wrap", M(m)) => return Some(M(width.from_int_wrap(&(-m.to_bigint()))).into()),
            ("negate_checked", M(m)) => return Some(opt(width.try_from_int(&(-m.to_bigint())))),
            ("bit_not", M(m)) => {
                return Some(
                    M(match m {
                        MachineInt::U8(v) => MachineInt::U8(!v),
                        MachineInt::U16(v) => MachineInt::U16(!v),
                        MachineInt::U32(v) => MachineInt::U32(!v),
                        MachineInt::U64(v) => MachineInt::U64(!v),
                        MachineInt::I8(v) => MachineInt::I8(!v),
                        MachineInt::I16(v) => MachineInt::I16(!v),
                        MachineInt::I32(v) => MachineInt::I32(!v),
                        MachineInt::I64(v) => MachineInt::I64(!v),
                    })
                    .into(),
                );
            }
            ("count_ones", M(m)) => {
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
                return Some(M(MachineInt::U8(c as u8)).into());
            }
            ("leading_zeros", M(m)) => {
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
                return Some(M(MachineInt::U8(c as u8)).into());
            }
            ("trailing_zeros", M(m)) => {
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
                return Some(M(MachineInt::U8(c as u8)).into());
            }
            ("to_le_bytes" | "to_be_bytes", M(m)) => {
                let be = method == "to_be_bytes";
                let bytes: Vec<u8> = match (m, be) {
                    (MachineInt::U16(v), false) => v.to_le_bytes().to_vec(),
                    (MachineInt::U16(v), true) => v.to_be_bytes().to_vec(),
                    (MachineInt::U32(v), false) => v.to_le_bytes().to_vec(),
                    (MachineInt::U32(v), true) => v.to_be_bytes().to_vec(),
                    (MachineInt::U64(v), false) => v.to_le_bytes().to_vec(),
                    (MachineInt::U64(v), true) => v.to_be_bytes().to_vec(),
                    _ => return None,
                };
                let elem = super::T::named("numeric.U8");
                let empty =
                    super::T::from(Nominal("builtin.List.Empty".into(), vec![elem.clone()]));
                let mut list = super::T::from(Record(empty, vec![]));
                for b in bytes.into_iter().rev() {
                    let item =
                        super::T::from(Nominal("builtin.List.Item".into(), vec![elem.clone()]));
                    list = Record(
                        item,
                        vec![
                            ("value".into(), M(MachineInt::U8(b)).into()),
                            ("rest".into(), list),
                        ],
                    )
                    .into();
                }
                return Some(list);
            }
            ("from_le_bytes" | "from_be_bytes", _) => {
                let mut cur = va;
                let mut bytes = Vec::new();
                loop {
                    match &*cur {
                        Record(tag, fs) if tag.is("builtin.List.Item") => {
                            let head = eval(&fs.iter().find(|(k, _)| k == "value")?.1);
                            let M(MachineInt::U8(b)) = &*head else {
                                return None;
                            };
                            bytes.push(*b);
                            cur = eval(&fs.iter().find(|(k, _)| k == "rest")?.1);
                        }
                        Record(tag, _) if tag.is("builtin.List.Empty") => break,
                        _ => return None,
                    }
                }
                let be = method == "from_be_bytes";
                let decoded = match (width, bytes.as_slice(), be) {
                    (Width::U16, [a, b], false) => {
                        Some(MachineInt::U16(u16::from_le_bytes([*a, *b])))
                    }
                    (Width::U16, [a, b], true) => {
                        Some(MachineInt::U16(u16::from_be_bytes([*a, *b])))
                    }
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
                    _ => return None,
                };
                return Some(opt(decoded));
            }
            _ => {}
        }
    }
    if let [a, b] = args {
        let va = eval(a);
        let vb = if matches!(
            method,
            "divide" | "divide_sat" | "divide_wrap" | "remainder"
        ) {
            unwrap_refined(b, eval)
        } else {
            eval(b)
        };
        let (M(x), M(y)) = (&*va, &*vb) else {
            return None;
        };
        let ix = x.to_bigint();
        let iy = y.to_bigint();
        match method {
            "add_sat" => return Some(M(width.from_int_sat(&(ix + iy))).into()),
            "add_wrap" => return Some(M(width.from_int_wrap(&(ix + iy))).into()),
            "add_checked" => return Some(opt(width.try_from_int(&(ix + iy)))),
            "subtract_sat" => return Some(M(width.from_int_sat(&(ix - iy))).into()),
            "subtract_wrap" => return Some(M(width.from_int_wrap(&(ix - iy))).into()),
            "subtract_checked" => return Some(opt(width.try_from_int(&(ix - iy)))),
            "multiply_sat" => return Some(M(width.from_int_sat(&(ix * iy))).into()),
            "multiply_wrap" => return Some(M(width.from_int_wrap(&(ix * iy))).into()),
            "multiply_checked" => return Some(opt(width.try_from_int(&(ix * iy)))),
            "same" => return Some(Bool(ix == iy).into()),
            "le" => return Some(Bool(ix <= iy).into()),
            "divide" if y.is_nonzero() => return Some(M(width.from_int_sat(&(ix / iy))).into()),
            "divide_sat" if y.is_nonzero() => {
                return Some(M(width.from_int_sat(&(ix / iy))).into());
            }
            "divide_wrap" if y.is_nonzero() => {
                return Some(M(width.from_int_wrap(&(ix / iy))).into());
            }
            "divide_checked" => {
                let res = if y.is_nonzero() {
                    width.try_from_int(&(ix / iy))
                } else {
                    None
                };
                return Some(opt(res));
            }
            "remainder" if y.is_nonzero() => {
                let rem = if ix == width.min().to_bigint() && iy == BigInt::from(-1) {
                    BigInt::from(0)
                } else {
                    ix % iy
                };
                return Some(M(width.from_int_wrap(&rem)).into());
            }
            "bit_and" => {
                return Some(
                    M(match (x, y) {
                        (MachineInt::U8(a), MachineInt::U8(b)) => MachineInt::U8(a & b),
                        (MachineInt::U16(a), MachineInt::U16(b)) => MachineInt::U16(a & b),
                        (MachineInt::U32(a), MachineInt::U32(b)) => MachineInt::U32(a & b),
                        (MachineInt::U64(a), MachineInt::U64(b)) => MachineInt::U64(a & b),
                        (MachineInt::I8(a), MachineInt::I8(b)) => MachineInt::I8(a & b),
                        (MachineInt::I16(a), MachineInt::I16(b)) => MachineInt::I16(a & b),
                        (MachineInt::I32(a), MachineInt::I32(b)) => MachineInt::I32(a & b),
                        (MachineInt::I64(a), MachineInt::I64(b)) => MachineInt::I64(a & b),
                        _ => return None,
                    })
                    .into(),
                );
            }
            "bit_or" => {
                return Some(
                    M(match (x, y) {
                        (MachineInt::U8(a), MachineInt::U8(b)) => MachineInt::U8(a | b),
                        (MachineInt::U16(a), MachineInt::U16(b)) => MachineInt::U16(a | b),
                        (MachineInt::U32(a), MachineInt::U32(b)) => MachineInt::U32(a | b),
                        (MachineInt::U64(a), MachineInt::U64(b)) => MachineInt::U64(a | b),
                        (MachineInt::I8(a), MachineInt::I8(b)) => MachineInt::I8(a | b),
                        (MachineInt::I16(a), MachineInt::I16(b)) => MachineInt::I16(a | b),
                        (MachineInt::I32(a), MachineInt::I32(b)) => MachineInt::I32(a | b),
                        (MachineInt::I64(a), MachineInt::I64(b)) => MachineInt::I64(a | b),
                        _ => return None,
                    })
                    .into(),
                );
            }
            "bit_xor" => {
                return Some(
                    M(match (x, y) {
                        (MachineInt::U8(a), MachineInt::U8(b)) => MachineInt::U8(a ^ b),
                        (MachineInt::U16(a), MachineInt::U16(b)) => MachineInt::U16(a ^ b),
                        (MachineInt::U32(a), MachineInt::U32(b)) => MachineInt::U32(a ^ b),
                        (MachineInt::U64(a), MachineInt::U64(b)) => MachineInt::U64(a ^ b),
                        (MachineInt::I8(a), MachineInt::I8(b)) => MachineInt::I8(a ^ b),
                        (MachineInt::I16(a), MachineInt::I16(b)) => MachineInt::I16(a ^ b),
                        (MachineInt::I32(a), MachineInt::I32(b)) => MachineInt::I32(a ^ b),
                        (MachineInt::I64(a), MachineInt::I64(b)) => MachineInt::I64(a ^ b),
                        _ => return None,
                    })
                    .into(),
                );
            }
            "shl" => {
                let MachineInt::U8(k) = *y else { return None };
                let s = u32::from(k);
                return Some(
                    M(match x {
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
                    })
                    .into(),
                );
            }
            "shr" => {
                let MachineInt::U8(k) = *y else { return None };
                let s = u32::from(k);
                return Some(
                    M(match x {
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
                    })
                    .into(),
                );
            }
            "rotate_left" => {
                let MachineInt::U8(k) = *y else { return None };
                let s = u32::from(k);
                return Some(
                    M(match x {
                        MachineInt::U8(a) => MachineInt::U8(a.rotate_left(s)),
                        MachineInt::U16(a) => MachineInt::U16(a.rotate_left(s)),
                        MachineInt::U32(a) => MachineInt::U32(a.rotate_left(s)),
                        MachineInt::U64(a) => MachineInt::U64(a.rotate_left(s)),
                        MachineInt::I8(a) => MachineInt::I8(a.rotate_left(s)),
                        MachineInt::I16(a) => MachineInt::I16(a.rotate_left(s)),
                        MachineInt::I32(a) => MachineInt::I32(a.rotate_left(s)),
                        MachineInt::I64(a) => MachineInt::I64(a.rotate_left(s)),
                    })
                    .into(),
                );
            }
            "rotate_right" => {
                let MachineInt::U8(k) = *y else { return None };
                let s = u32::from(k);
                return Some(
                    M(match x {
                        MachineInt::U8(a) => MachineInt::U8(a.rotate_right(s)),
                        MachineInt::U16(a) => MachineInt::U16(a.rotate_right(s)),
                        MachineInt::U32(a) => MachineInt::U32(a.rotate_right(s)),
                        MachineInt::U64(a) => MachineInt::U64(a.rotate_right(s)),
                        MachineInt::I8(a) => MachineInt::I8(a.rotate_right(s)),
                        MachineInt::I16(a) => MachineInt::I16(a.rotate_right(s)),
                        MachineInt::I32(a) => MachineInt::I32(a.rotate_right(s)),
                        MachineInt::I64(a) => MachineInt::I64(a.rotate_right(s)),
                    })
                    .into(),
                );
            }
            _ => {}
        }
    }
    None
}
