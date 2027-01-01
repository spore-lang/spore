//! Literal parsing and definitional reduction for numeric Core terms.
use num_bigint::{BigInt, BigUint};
use spore_numeric::float::{RoundMode, round_ratio_to_float};
pub use spore_numeric::{
    float::FloatBits,
    machine_int::{MachineInt, Width},
    rational::Rational,
};
use sporec_parser::Span;
use std::rc::Rc;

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
            let p = u32::try_from(e10.unsigned_abs()).map_err(|_| err("exponent too large"))?;
            if p > 10_000 {
                return Err(err("rational literal exponent out of range"));
            }
            let num = BigInt::from(mantissa);
            let signed = if negated { -num } else { num };
            let rat = if e10 >= 0 {
                Rational::from_bigint(signed * BigInt::from(pow10(p)))
            } else {
                Rational::from_parts(signed, pow10(p))
                    .ok_or_else(|| err("invalid rational literal"))?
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
                    (mantissa, pow10(e10.unsigned_abs() as u32))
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

pub(super) fn static_machine_constant(name: &str) -> Option<MachineInt> {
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
    use spore_numeric::rational::{RatArg, RatOut, eval_op};

    let method = op_name.strip_prefix("builtin.Rat.")?;
    let out = match (method, args) {
        ("is_nonzero", [a]) => {
            let value = unwrap_refined(a, eval);
            let R(r) = &*value else { return None };
            return Some(Bool(r.is_nonzero()).into());
        }
        ("of_int", [a]) => {
            let value = eval(a);
            let Integer(n) = &*value else { return None };
            eval_op(method, &[RatArg::Int(n)])
        }
        ("of_pair", [a, b]) => {
            let (x, y) = (eval(a), unwrap_refined(b, eval));
            let (Integer(n), Integer(d)) = (&*x, &*y) else {
                return None;
            };
            eval_op(method, &[RatArg::Int(n), RatArg::Int(d)])
        }
        ("numerator" | "denominator" | "negate" | "floor" | "ceil" | "trunc", [a]) => {
            let value = eval(a);
            let R(r) = &*value else { return None };
            eval_op(method, &[RatArg::Rat(r)])
        }
        ("add" | "subtract" | "multiply" | "divide" | "le" | "same", [a, b]) => {
            let x = eval(a);
            let y = if method == "divide" {
                unwrap_refined(b, eval)
            } else {
                eval(b)
            };
            let (R(a), R(b)) = (&*x, &*y) else {
                return None;
            };
            eval_op(method, &[RatArg::Rat(a), RatArg::Rat(b)])
        }
        _ => return None,
    }
    .ok()?;
    Some(
        match out {
            RatOut::Bool(b) => Bool(b),
            RatOut::Int(n) => Integer(n),
            RatOut::Rat(r) => R(r),
        }
        .into(),
    )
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

fn byte_list(bytes: Vec<u8>) -> super::T {
    use super::core::Form::{MachineInt as M, Nominal, Record};
    let elem = super::T::named("numeric.U8");
    let empty = super::T::from(Nominal("builtin.List.Empty".into(), vec![elem.clone()]));
    let item = super::T::from(Nominal("builtin.List.Item".into(), vec![elem]));
    let mut list = super::T::from(Record(empty, vec![]));
    for byte in bytes.into_iter().rev() {
        list = Record(
            item.clone(),
            vec![
                ("value".into(), M(MachineInt::U8(byte)).into()),
                ("rest".into(), list),
            ],
        )
        .into();
    }
    list
}

fn closed_bytes(mut cur: super::T, eval: &mut dyn FnMut(&super::T) -> super::T) -> Option<Vec<u8>> {
    use super::core::Form::{MachineInt as M, Record};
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
            Record(tag, _) if tag.is("builtin.List.Empty") => return Some(bytes),
            _ => return None,
        }
    }
}

const MAX_STATIC_BYTE_ARRAY: usize = 1_048_576;

fn opt_record(elem_ty: super::T, val: Option<super::T>) -> super::T {
    use super::core::Form::{Nominal, Record};
    let variant = if val.is_some() { "Some" } else { "None" };
    let ty = super::T::from(Nominal(format!("builtin.Option.{variant}"), vec![elem_ty]));
    let fields = val.map_or_else(Vec::new, |v| vec![("value".into(), v)]);
    Record(ty, fields).into()
}

/// Evaluates pure closed `builtin.ByteArray.*` operations in static/definitional reduction.
pub fn byte_array_primitive(
    op_name: &str,
    args: &[super::T],
    eval: &mut dyn FnMut(&super::T) -> super::T,
) -> Option<super::T> {
    use super::core::Form::{Bool, ByteArray, Integer, MachineInt as M, Nominal};

    let method = op_name.strip_prefix("builtin.ByteArray.")?;
    let ba_ty = super::T::builtin("ByteArray");
    let u8_ty = super::T::named("numeric.U8");
    let list_u8_ty: super::T = Nominal("builtin.List".into(), vec![u8_ty.clone()]).into();
    match (method, args) {
        ("new", [n]) => {
            let Integer(len) = &*eval(n) else {
                return None;
            };
            let Ok(len) = usize::try_from(len) else {
                return Some(opt_record(ba_ty, None));
            };
            if len > MAX_STATIC_BYTE_ARRAY {
                return None;
            }
            Some(opt_record(
                ba_ty,
                Some(ByteArray(Rc::new(vec![0u8; len])).into()),
            ))
        }
        ("from_list", [xs]) => {
            let bs = closed_bytes(eval(xs), eval)?;
            if bs.len() > MAX_STATIC_BYTE_ARRAY {
                return None;
            }
            Some(ByteArray(Rc::new(bs)).into())
        }
        ("length", [b]) => {
            let ByteArray(bs) = &*eval(b) else {
                return None;
            };
            Some(Integer(bs.len().into()).into())
        }
        ("get", [b, off]) => {
            let (ByteArray(bs), Integer(o)) = (&*eval(b), &*eval(off)) else {
                return None;
            };
            let val = usize::try_from(o)
                .ok()
                .and_then(|i| bs.get(i).copied())
                .map(|v| M(MachineInt::U8(v)).into());
            Some(opt_record(u8_ty, val))
        }
        ("set", [b, off, val]) => {
            let (ByteArray(bs), Integer(o), M(MachineInt::U8(v))) =
                (&*eval(b), &*eval(off), &*eval(val))
            else {
                return None;
            };
            let out = usize::try_from(o).ok().filter(|&i| i < bs.len()).map(|i| {
                if bs[i] == *v {
                    ByteArray(Rc::clone(bs)).into()
                } else {
                    let mut copy = bs.as_ref().clone();
                    copy[i] = *v;
                    ByteArray(Rc::new(copy)).into()
                }
            });
            Some(opt_record(ba_ty, out))
        }
        ("write", [b, off, src]) => {
            let (ByteArray(bs), Integer(o)) = (&*eval(b), &*eval(off)) else {
                return None;
            };
            let bytes = closed_bytes(eval(src), eval)?;
            let out = usize::try_from(o)
                .ok()
                .filter(|&start| start <= bs.len() && bytes.len() <= bs.len() - start)
                .map(|start| {
                    if bytes.is_empty() || bs[start..start + bytes.len()] == bytes[..] {
                        ByteArray(Rc::clone(bs)).into()
                    } else {
                        let mut copy = bs.as_ref().clone();
                        copy[start..start + bytes.len()].copy_from_slice(&bytes);
                        ByteArray(Rc::new(copy)).into()
                    }
                });
            Some(opt_record(ba_ty, out))
        }
        ("slice", [b, off, len]) => {
            let (ByteArray(bs), Integer(o), Integer(n)) = (&*eval(b), &*eval(off), &*eval(len))
            else {
                return None;
            };
            let slice = (|| {
                let start = usize::try_from(o).ok()?;
                let end = start.checked_add(usize::try_from(n).ok()?)?;
                Some(byte_list(bs.get(start..end)?.to_vec()))
            })();
            Some(opt_record(list_u8_ty, slice))
        }
        ("to_list", [b]) => {
            let ByteArray(bs) = &*eval(b) else {
                return None;
            };
            Some(byte_list(bs.as_ref().clone()))
        }
        ("push", [b, val]) => {
            let (ByteArray(bs), M(MachineInt::U8(v))) = (&*eval(b), &*eval(val)) else {
                return None;
            };
            if bs.len() >= MAX_STATIC_BYTE_ARRAY {
                return None;
            }
            let mut copy = Vec::with_capacity(bs.len() + 1);
            copy.extend_from_slice(bs);
            copy.push(*v);
            Some(ByteArray(Rc::new(copy)).into())
        }
        ("append", [l, r]) => {
            let (ByteArray(a), ByteArray(b)) = (&*eval(l), &*eval(r)) else {
                return None;
            };
            if a.is_empty() {
                return Some(ByteArray(Rc::clone(b)).into());
            }
            if b.is_empty() {
                return Some(ByteArray(Rc::clone(a)).into());
            }
            let total = a
                .len()
                .checked_add(b.len())
                .filter(|&n| n <= MAX_STATIC_BYTE_ARRAY)?;
            let mut copy = Vec::with_capacity(total);
            copy.extend_from_slice(a);
            copy.extend_from_slice(b);
            Some(ByteArray(Rc::new(copy)).into())
        }
        ("same", [l, r]) => {
            let (ByteArray(a), ByteArray(b)) = (&*eval(l), &*eval(r)) else {
                return None;
            };
            Some(Bool(Rc::ptr_eq(a, b) || a == b).into())
        }
        _ => None,
    }
}

/// Evaluates pure closed `numeric.*` operations in static/definitional reduction.
pub fn machine_primitive(
    op_name: &str,
    args: &[super::T],
    eval: &mut dyn FnMut(&super::T) -> super::T,
) -> Option<super::T> {
    use super::core::Form::{Bool, Integer, MachineInt as M, Nominal, Record};
    use spore_numeric::machine_int::{MachineArg, MachineOut, eval_op};

    let (ty_name, method) = op_name.rsplit_once('.')?;
    let width = Width::from_type_name(ty_name)?;
    let out = match args {
        [a] if method == "is_nonzero" => {
            let value = unwrap_refined(a, eval);
            let M(m) = &*value else { return None };
            return Some(Bool(m.is_nonzero()).into());
        }
        [a] if matches!(method, "from_le_bytes" | "from_be_bytes") => {
            let bytes = closed_bytes(eval(a), eval)?;
            eval_op(ty_name, method, &[MachineArg::Bytes(&bytes)])
        }
        [a] => {
            let value = eval(a);
            let arg = match &*value {
                M(m) => MachineArg::Val(*m),
                Integer(n) => MachineArg::Int(n),
                _ => return None,
            };
            eval_op(ty_name, method, &[arg])
        }
        [a, b] => {
            let left = eval(a);
            let right = if matches!(
                method,
                "divide" | "divide_sat" | "divide_wrap" | "remainder"
            ) {
                unwrap_refined(b, eval)
            } else {
                eval(b)
            };
            let (M(x), M(y)) = (&*left, &*right) else {
                return None;
            };
            eval_op(ty_name, method, &[MachineArg::Val(*x), MachineArg::Val(*y)])
        }
        _ => return None,
    }
    .ok()?;
    Some(match out {
        MachineOut::Bool(b) => Bool(b).into(),
        MachineOut::Int(n) => Integer(n).into(),
        MachineOut::Val(m) => M(m).into(),
        MachineOut::Bytes(bytes) => byte_list(bytes),
        MachineOut::Opt(value) => {
            let variant = if value.is_some() { "Some" } else { "None" };
            let ty = super::T::from(Nominal(
                format!("builtin.Option.{variant}"),
                vec![super::T::named(width.type_name())],
            ));
            let fields = value.map_or_else(Vec::new, |m| vec![("value".into(), M(m).into())]);
            Record(ty, fields).into()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        T,
        core::Form::{MachineInt as M, Record},
    };

    #[test]
    fn fractional_digits_can_push_an_exponent_to_the_signed_minimum() {
        let raw = "1.1e-9223372036854775807";
        let span = Span::new(0, raw.len());
        let Err(problem) = parse_number_literal(raw, false, span) else {
            panic!("an unrepresentable power of ten must be rejected");
        };
        assert_eq!(problem.code, "unsupported_literal");
        let rounded = parse_number_literal(&format!("{raw}f64"), true, span).unwrap();
        assert!(matches!(
            rounded,
            ParsedLiteral::Float(FloatBits::F64(0x8000_0000_0000_0000))
        ));
    }

    #[test]
    fn closed_bytes_reduce_but_an_unknown_element_stays_neutral() {
        let decode = |xs| machine_primitive("numeric.U16.from_be_bytes", &[xs], &mut T::clone);
        let encoded = machine_primitive(
            "numeric.U16.to_be_bytes",
            &[M(MachineInt::U16(0xabcd)).into()],
            &mut T::clone,
        )
        .unwrap();
        assert_eq!(encoded, byte_list(vec![0xab, 0xcd]));
        let some = decode(encoded).unwrap();
        let Record(tag, fields) = &*some else {
            panic!()
        };
        assert!(tag.is("builtin.Option.Some"));
        assert_eq!(fields[0].1, M(MachineInt::U16(0xabcd)).into());
        assert!(
            matches!(&*decode(byte_list(vec![1])).unwrap(), Record(tag, _) if tag.is("builtin.Option.None"))
        );
        let xs = Record(
            T::builtin("List.Item"),
            vec![
                ("value".into(), T::named("unknown")),
                ("rest".into(), byte_list(vec![1])),
            ],
        )
        .into();
        assert!(decode(xs).is_none());
    }

    #[test]
    fn division_evaluates_the_refined_operand_in_order_and_sticks_on_zero() {
        let x = T::from(M(MachineInt::I8(-5)));
        let y = T::from(M(MachineInt::I8(2)));
        let refined = T::from(Record(
            T::builtin("Refined"),
            vec![("value".into(), y.clone())],
        ));
        let mut visits = vec![];
        let out = machine_primitive(
            "numeric.I8.divide",
            &[x.clone(), refined.clone()],
            &mut |term| {
                visits.push(term.clone());
                term.clone()
            },
        );
        assert_eq!(visits, [x.clone(), refined, y]);
        assert_eq!(out, Some(M(MachineInt::I8(-2)).into()));
        assert!(
            machine_primitive(
                "numeric.I8.divide",
                &[x, M(MachineInt::I8(0)).into()],
                &mut T::clone
            )
            .is_none()
        );
    }

    #[test]
    fn byte_array_primitives_reduce_closed_inputs_and_stay_neutral_on_open_ones() {
        use crate::core::Form::{Bool, ByteArray as BA, Integer};
        let eval = |op: &str, args: &[T]| byte_array_primitive(op, args, &mut T::clone);
        let unwrap_some = |opt: T| -> T {
            let Record(tag, fields) = &*opt else {
                panic!("expected option, got {opt}");
            };
            assert!(tag.is("builtin.Option.Some"), "expected Some, got {opt}");
            fields.iter().find(|(k, _)| k == "value").unwrap().1.clone()
        };

        let none = eval("builtin.ByteArray.new", &[Integer((-1).into()).into()]).unwrap();
        assert!(matches!(&*none, Record(tag, _) if tag.is("builtin.Option.None")));
        let huge = Integer(BigInt::from(usize::MAX) + 1).into();
        let none_huge = eval("builtin.ByteArray.new", &[huge]).unwrap();
        assert!(matches!(&*none_huge, Record(tag, _) if tag.is("builtin.Option.None")));
        assert!(
            eval(
                "builtin.ByteArray.new",
                &[Integer((MAX_STATIC_BYTE_ARRAY + 1).into()).into()]
            )
            .is_none()
        );

        let arr = unwrap_some(eval("builtin.ByteArray.new", &[Integer(4.into()).into()]).unwrap());
        let set = unwrap_some(
            eval(
                "builtin.ByteArray.set",
                &[
                    arr.clone(),
                    Integer(1.into()).into(),
                    M(MachineInt::U8(0x42)).into(),
                ],
            )
            .unwrap(),
        );
        let wrote = unwrap_some(
            eval(
                "builtin.ByteArray.write",
                &[set, Integer(2.into()).into(), byte_list(vec![0xab, 0xcd])],
            )
            .unwrap(),
        );
        let pushed = eval(
            "builtin.ByteArray.push",
            &[wrote.clone(), M(MachineInt::U8(0xff)).into()],
        )
        .unwrap();
        let appended = eval("builtin.ByteArray.append", &[pushed, arr.clone()]).unwrap();
        assert_eq!(
            eval("builtin.ByteArray.length", std::slice::from_ref(&appended)),
            Some(Integer(9.into()).into())
        );
        let sliced = unwrap_some(
            eval(
                "builtin.ByteArray.slice",
                &[wrote, Integer(1.into()).into(), Integer(3.into()).into()],
            )
            .unwrap(),
        );
        assert_eq!(sliced, byte_list(vec![0x42, 0xab, 0xcd]));
        let rebuilt = eval("builtin.ByteArray.from_list", &[sliced]).unwrap();
        let sliced2 = eval("builtin.ByteArray.to_list", std::slice::from_ref(&rebuilt)).unwrap();
        assert_eq!(sliced2, byte_list(vec![0x42, 0xab, 0xcd]));
        assert_eq!(
            eval(
                "builtin.ByteArray.same",
                &[rebuilt, T::from(BA(Rc::new(vec![0x42, 0xab, 0xcd])))]
            ),
            Some(Bool(true).into())
        );
        let oob = eval(
            "builtin.ByteArray.get",
            &[arr.clone(), Integer((-1).into()).into()],
        )
        .unwrap();
        assert!(matches!(&*oob, Record(tag, _) if tag.is("builtin.Option.None")));
        let unknown: T = Record(
            T::builtin("List.Item"),
            vec![
                ("value".into(), T::named("unknown")),
                ("rest".into(), byte_list(vec![1])),
            ],
        )
        .into();
        assert!(
            eval(
                "builtin.ByteArray.from_list",
                std::slice::from_ref(&unknown)
            )
            .is_none()
        );
        assert!(
            eval(
                "builtin.ByteArray.write",
                &[arr, Integer(0.into()).into(), unknown]
            )
            .is_none()
        );
    }
}
