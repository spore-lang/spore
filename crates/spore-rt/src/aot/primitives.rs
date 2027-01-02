use crate::{
    Code, Next, Value as V,
    buffer::{ByteArray, ByteList},
    machine_int::MachineInt,
};

macro_rules! rat_ops {
    ($name:expr; $($m:literal),* $(,)?) => {
        match $name {
            $(
                concat!("builtin.Rat.", $m) => Some((|_, _, a: Vec<V>| Ok(Next::Done(V::rat_primitive($m, &a)?))) as Code),
            )*
            _ => None,
        }
    };
}

macro_rules! scalar_ops {
    ($name:expr; $($m:literal),* $(,)?) => {
        match $name {
            $(
                concat!("builtin.Scalar.", $m) => Some((|_, _, a: Vec<V>| Ok(Next::Done(V::scalar_primitive($m, &a)?))) as Code),
            )*
            _ => None,
        }
    };
}

macro_rules! float_ops {
    ($name:expr, $f64:expr, $prefix:literal; $($m:literal),* $(,)?) => {
        match $name {
            $(
                concat!($prefix, ".", $m) => Some((|_, _, a: Vec<V>| Ok(Next::Done(V::float_primitive($f64, $m, &a)?))) as Code),
            )*
            _ => None,
        }
    };
}

macro_rules! machine_ops {
    ($name:expr, $ty:literal; $($m:literal),* $(,)?) => {
        match $name {
            $(
                concat!($ty, ".", $m) => Some((|_, _, a: Vec<V>| Ok(Next::Done(V::machine_primitive($ty, $m, &a)?))) as Code),
            )*
            _ => None,
        }
    };
}

fn machine_int_primitive(name: &str) -> Option<Code> {
    macro_rules! unsigned {
        ($ty:literal; $($extra:literal),*) => {
            machine_ops!(
                name, $ty;
                "to_int", "from_int_sat", "from_int_wrap", "try_from_int",
                "from_signed_bits", "to_signed_bits",
                "add_sat", "add_wrap", "add_checked",
                "subtract_sat", "subtract_wrap", "subtract_checked",
                "multiply_sat", "multiply_wrap", "multiply_checked",
                "divide", "remainder",
                "bit_and", "bit_or", "bit_xor", "bit_not",
                "shl", "shr", "rotate_left", "rotate_right",
                "count_ones", "leading_zeros", "trailing_zeros",
                "same", "le",
                $($extra),*
            )
        };
    }
    macro_rules! signed {
        ($ty:literal; $($extra:literal),*) => {
            machine_ops!(
                name, $ty;
                "to_int", "from_int_sat", "from_int_wrap", "try_from_int",
                "from_unsigned_bits", "to_unsigned_bits",
                "add_sat", "add_wrap", "add_checked",
                "subtract_sat", "subtract_wrap", "subtract_checked",
                "multiply_sat", "multiply_wrap", "multiply_checked",
                "negate_sat", "negate_wrap", "negate_checked",
                "divide_sat", "divide_wrap", "divide_checked", "remainder",
                "bit_and", "bit_or", "bit_xor", "bit_not",
                "shl", "shr", "rotate_left", "rotate_right",
                "count_ones", "leading_zeros", "trailing_zeros",
                "same", "le",
                $($extra),*
            )
        };
    }
    for found in [
        unsigned!("numeric.U8";),
        unsigned!("numeric.U16"; "from_u8", "to_le_bytes", "to_be_bytes", "from_le_bytes", "from_be_bytes"),
        unsigned!("numeric.U32"; "from_u8", "from_u16", "to_le_bytes", "to_be_bytes", "from_le_bytes", "from_be_bytes"),
        unsigned!("numeric.U64"; "from_u8", "from_u16", "from_u32", "to_le_bytes", "to_be_bytes", "from_le_bytes", "from_be_bytes"),
        signed!("numeric.I8";),
        signed!("numeric.I16"; "from_i8", "from_u8"),
        signed!("numeric.I32"; "from_i8", "from_i16", "from_u8", "from_u16"),
        signed!("numeric.I64"; "from_i8", "from_i16", "from_i32", "from_u8", "from_u16", "from_u32"),
    ] {
        if found.is_some() {
            return found;
        }
    }
    None
}

pub fn primitive(name: &str) -> Option<Code> {
    macro_rules! op {
        ($vm:ident, $a:ident, $value:expr) => {
            (|$vm, _, $a: Vec<V>| Ok(Next::Done($value))) as Code
        };
    }
    if let Some((_, code)) = crate::buffer::wire::resolve(name) {
        return Some(code);
    }
    Some(match name {
        "builtin.Ref.new" => op!(vm, a, vm.allocate(a[0].clone())),
        "builtin.Ref.get" => op!(vm, a, vm.cell(&a[0])?.clone()),
        "builtin.Ref.set" => op!(vm, a, {
            *vm.cell(&a[0])? = a[1].clone();
            V::unit()
        }),
        "builtin.ByteArray.new" => op!(
            _vm,
            a,
            V::option(
                ByteArray::new(a[0].integer()?)?.map(V::byte_array_val),
                "ByteArray"
            )
        ),
        "builtin.ByteArray.from_list" => {
            op!(_vm, a, V::byte_array_val(a[0].to_byte_array()?))
        }
        "builtin.ByteArray.length" => op!(_vm, a, V::int(a[0].byte_array()?.len())),
        "builtin.ByteArray.get" => op!(
            _vm,
            a,
            V::option(a[0].byte_array()?.get(a[1].integer()?).map(V::byte), "Byte")
        ),
        "builtin.ByteArray.set" => op!(_vm, a, {
            let mut args = a.into_iter();
            let b = args.next().ok_or("missing byte array")?;
            let off = args.next().ok_or("missing offset")?;
            let val = args.next().ok_or("missing byte")?;
            let MachineInt::U8(byte) = val.machine_int()? else {
                return Err("expected Byte".into());
            };
            let arr = b.into_byte_array()?;
            V::option(
                arr.set(off.integer()?, byte)?.map(V::byte_array_val),
                "ByteArray",
            )
        }),
        "builtin.ByteArray.write" => op!(_vm, a, {
            let mut args = a.into_iter();
            let b = args.next().ok_or("missing byte array")?;
            let off = args.next().ok_or("missing offset")?;
            let src = args.next().ok_or("missing source bytes")?;
            let arr = b.into_byte_array()?;
            let updated = arr.write(off.integer()?, src.into_byte_array()?)?;
            V::option(updated.map(V::byte_array_val), "ByteArray")
        }),
        "builtin.ByteArray.slice" => op!(_vm, a, {
            let sliced = a[0]
                .byte_array()?
                .slice(a[1].integer()?, a[2].integer()?)
                .map(V::byte_array_val);
            V::option(sliced, "ByteArray")
        }),
        "builtin.ByteArray.compact" => op!(
            _vm,
            a,
            V::byte_array_val(
                a.into_iter()
                    .next()
                    .ok_or("missing byte array")?
                    .into_byte_array()?
                    .compact()?
            )
        ),
        "builtin.ByteArray.to_list" => op!(_vm, a, V::byte_list(a[0].byte_array()?.clone())),
        "builtin.ByteArray.push" => op!(_vm, a, {
            let mut args = a.into_iter();
            let b = args.next().ok_or("missing byte array")?;
            let val = args.next().ok_or("missing byte")?;
            let MachineInt::U8(byte) = val.machine_int()? else {
                return Err("expected Byte".into());
            };
            V::byte_array_val(b.into_byte_array()?.push(byte)?)
        }),
        "builtin.ByteArray.append" => op!(_vm, a, {
            let mut args = a.into_iter();
            let left = args
                .next()
                .ok_or("missing left byte array")?
                .into_byte_array()?;
            let right = args
                .next()
                .ok_or("missing right byte array")?
                .into_byte_array()?;
            V::byte_array_val(left.append(right)?)
        }),
        "builtin.ByteArray.same" => {
            op!(_vm, a, V::boolean(a[0].byte_array()? == a[1].byte_array()?))
        }
        "task.run" => op!(vm, a, vm.run_task(a[0].clone(), a[1].clone())?),
        "builtin.Str.same" => op!(_vm, a, V::boolean(a[0].as_str()? == a[1].as_str()?)),
        "builtin.Str.scalars" => op!(_vm, a, a[0].scalars()?),
        "builtin.Str.from_scalars" => op!(_vm, a, a[0].from_scalars()?),
        "builtin.Array.index" => op!(_vm, a, a[0].array_index()?),
        "builtin.List.length" => op!(_vm, a, V::int(a[0].list_length()?)),
        "builtin.List.fold_left" => op!(vm, a, vm.fold_left(&a[0], a[1].clone(), a[2].clone())?),
        "builtin.List.induct" => op!(vm, a, vm.fold(a[1].clone(), a[2].clone(), a[3].clone())?),
        "builtin.Id.refl" => op!(_vm, _a, V::unit()),
        "builtin.Id.induct" | "builtin.Path.induct" => op!(_vm, a, a[1].clone()),
        "builtin.Path.transport" => op!(_vm, a, a[2].clone()),
        "builtin.Path.transport_refl" | "builtin.Path.induct_refl" => {
            op!(
                _vm,
                a,
                V::closure(
                    |_, env, _| Ok(Next::Done(env[0].clone())),
                    vec![a[1].clone()]
                )
            )
        }
        "builtin.Nat.induct" => op!(vm, a, vm.fold_nat(a[1].clone(), &a[2], a[3].nat()?)?),
        "builtin.Nat.plus" => op!(_vm, a, V::natural(a[0].nat()? + a[1].nat()?)),
        "builtin.Nat.multiply" => op!(_vm, a, V::natural(a[0].nat()? * a[1].nat()?)),
        "builtin.Nat.same" => op!(_vm, a, V::boolean(a[0].nat()? == a[1].nat()?)),
        "builtin.Nat.le" => op!(_vm, a, V::boolean(a[0].nat()? <= a[1].nat()?)),
        "builtin.Nat.ge" => op!(_vm, a, V::boolean(a[0].nat()? >= a[1].nat()?)),
        "builtin.Nat.lt" => op!(_vm, a, V::boolean(a[0].nat()? < a[1].nat()?)),
        "builtin.Nat.gt" => op!(_vm, a, V::boolean(a[0].nat()? > a[1].nat()?)),
        "builtin.Int.of_nat" => op!(_vm, a, V::int(a[0].nat()?.clone())),
        "builtin.Int.neg_succ" => op!(_vm, a, V::int(-a[0].nat()? - 1)),
        "builtin.Int.induct" => op!(vm, a, vm.split_int(&a[1], &a[2], a[3].integer()?)?),
        "builtin.Int.negate" => op!(_vm, a, V::int(-a[0].integer()?)),
        "builtin.Int.is_nonzero" => op!(_vm, a, V::boolean(a[0].integer()?.bits() != 0)),
        _ => {
            for found in [
                rat_ops!(
                    name;
                    "of_int", "of_pair", "numerator", "denominator", "add", "negate",
                    "subtract", "multiply", "le", "same", "divide", "floor", "ceil", "trunc"
                ),
                scalar_ops!(
                    name;
                    "to_int", "to_u32", "try_from_int", "try_from_u32", "same", "le"
                ),
                float_ops!(
                    name, false, "numeric.F32";
                    "from_bits", "bits", "from_int", "from_rat", "from_rat_down", "from_rat_up",
                    "to_rat", "to_int_trunc", "from_f64", "add", "subtract", "multiply", "divide",
                    "sqrt", "negate", "abs", "copysign", "min_num", "max_num", "next_up",
                    "next_down", "same", "lt", "le", "is_finite", "is_nan", "is_infinite"
                ),
                float_ops!(
                    name, true, "numeric.F64";
                    "from_bits", "bits", "from_int", "from_rat", "from_rat_down", "from_rat_up",
                    "to_rat", "to_int_trunc", "from_f32", "add", "subtract", "multiply", "divide",
                    "sqrt", "negate", "abs", "copysign", "min_num", "max_num", "next_up",
                    "next_down", "same", "lt", "le", "is_finite", "is_nan", "is_infinite"
                ),
                machine_int_primitive(name),
                super::binary_int(name).map(|(_, code)| code),
            ] {
                if found.is_some() {
                    return found;
                }
            }
            return None;
        }
    })
}
