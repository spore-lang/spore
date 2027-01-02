//! Native primitives are addressed by resolved names. Exercise the same
//! calling convention as generated code, including boxed options and bytes.
use spore_rt::{Runtime, Value as V, aot::primitive, machine_int::MachineInt::*};

fn invoke(name: &str, args: Vec<V>) -> Result<V, String> {
    let code = primitive(name).unwrap_or_else(|| panic!("missing {name}"));
    Runtime::default().call(V::primitive(code), args)
}

fn call(name: &str, args: Vec<V>) -> V {
    invoke(name, args).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn some(value: V) -> V {
    value.required("value").unwrap()
}

#[test]
fn native_byte_array_ops_preserve_bits_and_value_isolation() {
    let mut arr = some(call("builtin.ByteArray.new", vec![V::int(8)]));
    arr = some(call(
        "builtin.ByteArray.set",
        vec![arr, V::int(0), V::byte(255)],
    ));
    let initial = some(call(
        "builtin.ByteArray.slice",
        vec![arr.clone(), V::int(0), V::int(8)],
    ));
    assert_eq!(
        some(call("builtin.ByteArray.get", vec![arr.clone(), V::int(0)]))
            .machine_int()
            .unwrap(),
        U8(255)
    );
    for (width_ty, bits) in [
        ("numeric.U16", U16(0xabcd)),
        ("numeric.U32", U32(0x0102_0304)),
        ("numeric.U64", U64(0x0102_0304_0506_0708)),
    ] {
        let raw = V::machine_int_val(bits);
        for order in ["le", "be"] {
            let bytes = call(&format!("{width_ty}.to_{order}_bytes"), vec![raw.clone()]);
            let expected = bytes.raw_bytes().unwrap();
            let written = some(call(
                "builtin.ByteArray.write",
                vec![
                    arr.clone(),
                    V::int(0),
                    call("builtin.ByteArray.from_list", vec![bytes]),
                ],
            ));
            let slice = some(call(
                "builtin.ByteArray.slice",
                vec![written.clone(), V::int(0), V::int(expected.len() as i64)],
            ));
            assert_eq!(slice.byte_array().unwrap().as_slice(), expected);
            let slice = call("builtin.ByteArray.to_list", vec![slice]);
            let unpacked = some(call(&format!("{width_ty}.from_{order}_bytes"), vec![slice]));
            assert_eq!(unpacked.machine_int().unwrap(), bits);
            arr = written;
        }
    }
    assert_eq!(
        initial.byte_array().unwrap().as_slice(),
        [255, 0, 0, 0, 0, 0, 0, 0]
    );
}

#[test]
fn float_calls_preserve_payloads_across_rendering_and_classification() {
    for (width, payload) in [(32, U32(0x7f80_0001)), (64, U64(0xfff0_0000_0000_0042))] {
        let op = |key: &str, arg| call(&format!("numeric.F{width}.{key}"), vec![arg]);
        let value = op("from_bits", V::machine_int_val(payload));
        assert_eq!(
            value.render().unwrap(),
            format!("numeric.F{width}.from_bits({payload})")
        );
        assert!(op("is_finite", value.clone()).is_bool(false));
        assert_eq!(op("bits", value).machine_int().unwrap(), payload);
    }
}

#[test]
fn float_calls_reject_mismatched_values_and_widths() {
    let narrow = call("numeric.F32.from_int", vec![V::int(1)]);
    let wide = call("numeric.F64.from_int", vec![V::int(2)]);
    assert!(invoke("numeric.F32.add", vec![narrow.clone(), wide.clone()]).is_err());
    assert!(invoke("numeric.F32.from_f64", vec![narrow]).is_err());
    assert!(invoke("numeric.F64.from_f32", vec![wide]).is_err());
    assert!(invoke("numeric.F32.bits", vec![V::int(7)]).is_err());
    assert!(invoke("numeric.F64.from_bits", vec![V::machine_int_val(U32(1))]).is_err());
    assert!(primitive("numeric.F32.unregistered").is_none());
}

#[test]
fn mistyped_byte_array_inputs_reject_without_mutating() {
    let arr = some(call("builtin.ByteArray.new", vec![V::int(8)]));
    let wrong_u16 = V::machine_int_val(U16(0x101));
    assert!(
        invoke(
            "builtin.ByteArray.set",
            vec![arr.clone(), V::int(0), wrong_u16.clone()],
        )
        .is_err()
    );
    assert!(
        invoke(
            "builtin.ByteArray.write",
            vec![arr.clone(), V::int(0), V::bytes(vec![1])]
        )
        .is_err()
    );
    assert!(invoke("builtin.ByteArray.push", vec![arr.clone(), wrong_u16]).is_err());
    let bytes = some(call(
        "builtin.ByteArray.slice",
        vec![arr, V::int(0), V::int(8)],
    ));
    assert_eq!(bytes.byte_array().unwrap().as_slice(), [0; 8]);
}

#[test]
fn division_uses_the_value_of_a_refined_divisor() {
    let refined = |x| V::record("builtin.Refined", "NonZero", vec![("value", x)]);
    let nine = some(call("numeric.U8.try_from_int", vec![V::int(9)]));
    let three = call("numeric.U8.from_int_wrap", vec![V::int(259)]);
    let q = call("numeric.U8.divide", vec![nine, refined(three.clone())]);
    assert!(call("numeric.U8.same", vec![q, three]).is_bool(true));

    let one = call("builtin.Rat.of_int", vec![V::int(1)]);
    let two = call("builtin.Rat.of_int", vec![V::int(2)]);
    let half = call("builtin.Rat.divide", vec![one, refined(two)]);
    assert_eq!(
        call("builtin.Rat.denominator", vec![half])
            .integer()
            .unwrap(),
        &2.into()
    );

    let missing = V::record("builtin.Refined", "NonZero", vec![]);
    assert!(missing.machine_int().is_err());
    assert!(missing.rational().is_err());
}

#[test]
fn exact_native_conversion_survives_narrowing_and_widening() {
    let half = call("builtin.Rat.of_pair", vec![V::int(-3), V::int(2)]);
    let single = call("numeric.F32.from_rat", vec![half.clone()]);
    let double = call("numeric.F64.from_f32", vec![single.clone()]);
    let narrow = call("numeric.F32.from_f64", vec![double.clone()]);
    assert!(call("numeric.F32.same", vec![single, narrow]).is_bool(true));
    let one = call("numeric.F64.from_int", vec![V::int(1)]);
    let x = call("numeric.F64.multiply", vec![double, one]);
    let truncated = some(call("numeric.F64.to_int_trunc", vec![x.clone()]));
    let exact = some(call("numeric.F64.to_rat", vec![x]));
    assert!(call("builtin.Rat.same", vec![half, exact.clone()]).is_bool(true));
    let n = call("builtin.Rat.trunc", vec![exact]);
    assert_eq!(n.integer().unwrap(), truncated.integer().unwrap());
    let r = call("builtin.Rat.of_int", vec![n]);
    assert_eq!(
        call("builtin.Rat.numerator", vec![r]).integer().unwrap(),
        &(-1).into()
    );
}

#[test]
fn native_scalars_reject_surrogates_and_keep_supplementary_code_points() {
    let scalar = |n| call("builtin.Scalar.try_from_int", vec![V::int(n)]);
    assert_eq!(scalar(0xd800).tag(), Some("builtin.Option.None"));
    let s = some(scalar(0x10ffff));
    let word = call("builtin.Scalar.to_u32", vec![s.clone()]);
    let copy = some(call("builtin.Scalar.try_from_u32", vec![word.clone()]));
    assert!(call("builtin.Scalar.same", vec![copy, s]).is_bool(true));
    let n = call("numeric.U32.to_int", vec![word.clone()]);
    assert_eq!(n.integer().unwrap(), &0x10ffff.into());
    let next = call(
        "numeric.U32.add_checked",
        vec![word, V::machine_int_val(U32(1))],
    );
    let past = some(next);
    let invalid = call("builtin.Scalar.try_from_u32", vec![past]);
    assert_eq!(invalid.tag(), Some("builtin.Option.None"));
}

#[test]
fn every_wire_codec_observes_only_the_visible_range_and_preserves_bits() {
    use spore_rt::float::FloatBits::{F32, F64};

    let base = V::byte_array_val(vec![0xa5; 20].into());
    for (ty, value, bytes) in [
        ("u16", V::machine_int_val(U16(0xabcd)), vec![0xab, 0xcd]),
        (
            "u32",
            V::machine_int_val(U32(0x89abcdef)),
            vec![0x89, 0xab, 0xcd, 0xef],
        ),
        (
            "u64",
            V::machine_int_val(U64(0x0102030405060708)),
            vec![1, 2, 3, 4, 5, 6, 7, 8],
        ),
        ("f32", V::float_val(F32(0x7f800001)), vec![0x7f, 0x80, 0, 1]),
        (
            "f64",
            V::float_val(F64(1 << 63)),
            vec![0x80, 0, 0, 0, 0, 0, 0, 0],
        ),
    ] {
        let size = bytes.len() + 2;
        let view = some(call(
            "builtin.ByteArray.slice",
            vec![base.clone(), V::int(2), V::int(size as i64)],
        ));
        for order in ["le", "be"] {
            let write = format!("bytes.write_{ty}_{order}");
            let read = format!("bytes.read_{ty}_{order}");
            let mut expected = bytes.clone();
            if order == "le" {
                expected.reverse();
            }
            expected.insert(0, 0xa5);
            expected.push(0xa5);
            let result = some(call(&write, vec![view.clone(), V::int(1), value.clone()]));
            assert_eq!(result.byte_array().unwrap().as_slice(), expected);
            let word = some(call(&read, vec![result, V::int(1)]));
            assert_eq!(word.render().unwrap(), value.render().unwrap());
            // The parent has room, the view does not.
            for off in [-1, 3, i64::MAX] {
                assert_eq!(
                    call(&read, vec![view.clone(), V::int(off)]).tag(),
                    Some("builtin.Option.None")
                );
                assert_eq!(
                    call(&write, vec![view.clone(), V::int(off), value.clone()]).tag(),
                    Some("builtin.Option.None")
                );
            }
            assert!(invoke(&write, vec![view.clone(), V::int(0), V::byte(0)]).is_err());
            assert_eq!(view.byte_array().unwrap().as_slice(), vec![0xa5; size]);
        }
    }
    assert_eq!(base.byte_array().unwrap().as_slice(), [0xa5; 20]);
    assert!(primitive("vendor.bytes.read_f32_be").is_none());
    assert!(primitive("bytes.write_u32_le_extra").is_none());
}
