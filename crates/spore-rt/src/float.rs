//! One operation table for checked floating-point calls in both runtimes.
//! Values retain the exact representation. Only numerical results canonicalize NaNs.
use super::{Node, Result, Value};
use num_bigint::{BigInt, Sign};
use num_traits::ToPrimitive;
use std::{fmt, rc::Rc};

#[derive(Clone, Copy)]
pub enum Float {
    F32(u32),
    F64(u64),
}

impl Float {
    pub fn representation(self) -> (&'static str, u64) {
        match self {
            Self::F32(bits) => ("builtin.F32.from_bits", u64::from(bits)),
            Self::F64(bits) => ("builtin.F64.from_bits", bits),
        }
    }
}

impl fmt::Display for Float {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, bits) = self.representation();
        write!(f, "{}({bits})", name.trim_start_matches("builtin."))
    }
}

/// Adapt the interpreter and native value representations at the operation boundary.
pub trait FloatValue: Sized {
    fn float(&self) -> Result<Float>;
    fn int_input(&self) -> Result<BigInt>;
    fn from_float(x: Float) -> Self;
    fn from_word(bits: u64) -> Self;
    fn from_bool(x: bool) -> Self;
}

impl FloatValue for Value {
    fn float(&self) -> Result<Float> {
        match &*self.0 {
            Node::Float(x) => Ok(*x),
            _ => Err("not a float".into()),
        }
    }
    fn int_input(&self) -> Result<BigInt> {
        self.integer().cloned()
    }
    fn from_float(x: Float) -> Self {
        Self(Rc::new(Node::Float(x)))
    }
    fn from_word(bits: u64) -> Self {
        Self::int(bits)
    }
    fn from_bool(x: bool) -> Self {
        Self::boolean(x)
    }
}

fn low_word(n: &BigInt) -> u64 {
    let low = n.iter_u64_digits().next().unwrap_or(0);
    if n.sign() == Sign::Minus {
        low.wrapping_neg()
    } else {
        low
    }
}

pub type Operation<V> = fn(&[V]) -> Result<V>;

pub fn primitive<V: FloatValue>(name: &str) -> Option<Operation<V>> {
    macro_rules! operations {
        ($op:expr, $variant:ident($ty:ident, $word:ident), $convert:ident, $nan:literal,
         $cross:literal => $other:ident($other_ty:ident)) => {{
            fn bits<T: FloatValue>(x: &T) -> Result<$word> {
                match x.float()? {
                    Float::$variant(bits) => Ok(bits),
                    _ => Err(concat!("expected ", stringify!($variant)).into()),
                }
            }
            fn load<T: FloatValue>(x: &T) -> Result<$ty> {
                bits(x).map($ty::from_bits)
            }
            fn store<T: FloatValue>(x: $ty) -> Result<T> {
                let bits = if x.is_nan() { $nan } else { x.to_bits() };
                Ok(T::from_float(Float::$variant(bits)))
            }
            match $op {
                "from_bits" => |a| {
                    Ok(V::from_float(Float::$variant(
                        low_word(&a[0].int_input()?) as $word
                    )))
                },
                "bits" => |a| Ok(V::from_word(bits(&a[0])? as u64)),
                // num-bigint preserves discarded low bits via round-to-odd.
                // Going through f64 here could round an integer twice for F32.
                "from_int" => |a| store(a[0].int_input()?.$convert().ok_or("invalid integer")?),
                $cross => |a| match a[0].float()? {
                    Float::$other(bits) => store($other_ty::from_bits(bits) as $ty),
                    _ => Err(concat!("expected ", stringify!($other)).into()),
                },
                "add" => |a| store(load(&a[0])? + load(&a[1])?),
                "subtract" => |a| store(load(&a[0])? - load(&a[1])?),
                "multiply" => |a| store(load(&a[0])? * load(&a[1])?),
                "divide" => |a| store(load(&a[0])? / load(&a[1])?),
                "sqrt" => |a| store(load(&a[0])?.sqrt()),
                "negate" => |a| {
                    let bits = bits(&a[0])? ^ (1 << ($word::BITS - 1));
                    Ok(V::from_float(Float::$variant(bits)))
                },
                "next_up" => |a| store(load(&a[0])?.next_up()),
                "next_down" => |a| store(load(&a[0])?.next_down()),
                "same" => |a| Ok(V::from_bool(load(&a[0])? == load(&a[1])?)),
                "lt" => |a| Ok(V::from_bool(load(&a[0])? < load(&a[1])?)),
                "le" => |a| Ok(V::from_bool(load(&a[0])? <= load(&a[1])?)),
                "is_finite" => |a| Ok(V::from_bool(load(&a[0])?.is_finite())),
                _ => return None,
            }
        }};
    }
    Some(match name.rsplit_once('.')? {
        ("builtin.F32", op) => operations!(
            op, F32(f32, u32), to_f32, 0x7fc0_0000, "from_f64" => F64(f64)
        ),
        ("builtin.F64", op) => operations!(
            op, F64(f64, u64), to_f64, 0x7ff8_0000_0000_0000, "from_f32" => F32(f32)
        ),
        _ => return None,
    })
}
