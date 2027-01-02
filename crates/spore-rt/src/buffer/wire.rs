//! Fast execution of the reserved `bytes` module. The checked Spore
//! definitions remain the specification for reduction and first-class calls.
use super::ByteArray;
use crate::{Code, Next, Result, Value, float::FloatBits, machine_int::MachineInt};
use num_bigint::BigInt;

#[derive(Clone, Copy)]
enum Kind {
    U16,
    U32,
    U64,
    F32,
    F64,
}

#[derive(Clone, Copy)]
pub struct Codec {
    kind: Kind,
    big: bool,
    pub write: bool,
}

pub enum Word {
    Int(MachineInt),
    Float(FloatBits),
}

impl Codec {
    pub fn type_name(self) -> &'static str {
        match self.kind {
            Kind::U16 => "numeric.U16",
            Kind::U32 => "numeric.U32",
            Kind::U64 => "numeric.U64",
            Kind::F32 => "numeric.F32",
            Kind::F64 => "numeric.F64",
        }
    }

    pub fn floating(self) -> bool {
        matches!(self.kind, Kind::F32 | Kind::F64)
    }

    pub fn read(self, bytes: &ByteArray, offset: &BigInt) -> Option<Word> {
        let tail = bytes.as_slice().get(usize::try_from(offset).ok()?..)?;
        macro_rules! bits {
            ($ty:ty) => {{
                let raw = *tail.first_chunk()?;
                if self.big {
                    <$ty>::from_be_bytes(raw)
                } else {
                    <$ty>::from_le_bytes(raw)
                }
            }};
        }
        Some(match self.kind {
            Kind::U16 => Word::Int(MachineInt::U16(bits!(u16))),
            Kind::U32 => Word::Int(MachineInt::U32(bits!(u32))),
            Kind::U64 => Word::Int(MachineInt::U64(bits!(u64))),
            Kind::F32 => Word::Float(FloatBits::F32(bits!(u32))),
            Kind::F64 => Word::Float(FloatBits::F64(bits!(u64))),
        })
    }

    pub fn store(self, bytes: ByteArray, offset: &BigInt, word: Word) -> Result<Option<ByteArray>> {
        macro_rules! put {
            ($bits:expr) => {{
                let raw = if self.big {
                    $bits.to_be_bytes()
                } else {
                    $bits.to_le_bytes()
                };
                bytes.write_bytes(offset, &raw)
            }};
        }
        match (self.kind, word) {
            (Kind::U16, Word::Int(MachineInt::U16(x))) => put!(x),
            (Kind::U32, Word::Int(MachineInt::U32(x)))
            | (Kind::F32, Word::Float(FloatBits::F32(x))) => put!(x),
            (Kind::U64, Word::Int(MachineInt::U64(x)))
            | (Kind::F64, Word::Float(FloatBits::F64(x))) => put!(x),
            _ => Err(format!("expected {}", self.type_name())),
        }
    }

    fn native(self, args: Vec<Value>) -> Result<Next> {
        let result = if self.write {
            let [dst, off, val]: [Value; 3] =
                args.try_into().map_err(|_| "expected three arguments")?;
            let word = if self.floating() {
                Word::Float(val.float_bits()?)
            } else {
                Word::Int(val.machine_int()?)
            };
            let updated = self.store(dst.into_byte_array()?, off.integer()?, word)?;
            Value::option(updated.map(Value::byte_array_val), "ByteArray")
        } else {
            let [src, off]: [Value; 2] = args.try_into().map_err(|_| "expected two arguments")?;
            let value = self
                .read(src.byte_array()?, off.integer()?)
                .map(|word| match word {
                    Word::Int(i) => Value::machine_int_val(i),
                    Word::Float(f) => Value::float_val(f),
                });
            Value::option(value, self.type_name())
        };
        Ok(Next::Done(result))
    }
}

/// One exact list of resolved names drives demand analysis and both runtimes.
pub fn resolve(name: &str) -> Option<(Codec, Code)> {
    macro_rules! entry {
        ($kind:ident, $big:literal, $write:literal) => {{
            const OP: Codec = Codec {
                kind: Kind::$kind,
                big: $big,
                write: $write,
            };
            (OP, |_, _, args| OP.native(args))
        }};
    }
    macro_rules! table {
        ($($kind:ident => $suffix:literal),*) => {
            Some(match name.strip_prefix("bytes.")? {
                $(
                    concat!("read_", $suffix, "_le") => entry!($kind, false, false),
                    concat!("read_", $suffix, "_be") => entry!($kind, true, false),
                    concat!("write_", $suffix, "_le") => entry!($kind, false, true),
                    concat!("write_", $suffix, "_be") => entry!($kind, true, true),
                )*
                _ => return None,
            })
        };
    }
    table!(U16=>"u16", U32=>"u32", U64=>"u64", F32=>"f32", F64=>"f64")
}
