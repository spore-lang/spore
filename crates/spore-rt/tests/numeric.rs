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
fn native_buffer_views_keep_wire_bits_and_snapshot_isolation() {
    let buf = some(call("builtin.ByteBuffer.new", vec![V::int(8)]));
    let buffer = |op: &str, args: &[V]| {
        let mut values = vec![buf.clone(), V::int(0)];
        values.extend_from_slice(args);
        call(&format!("builtin.ByteBuffer.{op}"), values)
    };
    let snap = || some(buffer("snapshot", &[V::int(8)]));
    assert!(buffer("write_u8", &[V::byte(255)]).is_bool(true));
    let initial = snap();
    assert_eq!(some(buffer("read_u8", &[])).machine_int().unwrap(), U8(255));
    for (kind, bits) in [
        ("u16", U16(0xabcd)),
        ("u32", U32(0x0102_0304)),
        ("u64", U64(0x0102_0304_0506_0708)),
        ("f32", U32(0x7f80_0042)),
        ("f64", U64(0x8000_0000_0000_0000)),
    ] {
        let raw = V::machine_int_val(bits);
        let float = kind.starts_with('f');
        let ty = format!("numeric.{}", kind.to_uppercase());
        let value = if float {
            call(&format!("{ty}.from_bits"), vec![raw.clone()])
        } else {
            raw.clone()
        };
        for order in ["le", "be"] {
            let bytes = call(
                &format!("{}.to_{order}_bytes", bits.ty_name()),
                vec![raw.clone()],
            );
            assert!(
                buffer(
                    &format!("write_{kind}_{order}"),
                    std::slice::from_ref(&value)
                )
                .is_bool(true)
            );
            assert!(
                snap()
                    .raw_bytes()
                    .unwrap()
                    .starts_with(&bytes.raw_bytes().unwrap())
            );
            let read = some(buffer(&format!("read_{kind}_{order}"), &[]));
            let word = if float {
                call(&format!("{ty}.bits"), vec![read])
            } else {
                read
            };
            assert_eq!(word.machine_int().unwrap(), bits);
            let unpacked = some(call(
                &format!("{}.from_{order}_bytes", bits.ty_name()),
                vec![bytes],
            ));
            assert_eq!(unpacked.machine_int().unwrap(), bits);
        }
    }
    assert_eq!(initial.raw_bytes().unwrap(), [255, 0, 0, 0, 0, 0, 0, 0]);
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
fn a_mistyped_host_write_never_mutates_the_buffer() {
    let buf = some(call("builtin.ByteBuffer.new", vec![V::int(8)]));
    let zero = V::int(0);
    let one = V::byte(1);
    let single = call("numeric.F32.from_int", vec![V::int(1)]);
    let double = call("numeric.F64.from_f32", vec![single.clone()]);
    for (ty, wrong) in [
        ("u16", one.clone()),
        ("u32", one.clone()),
        ("u64", one),
        ("f32", double),
        ("f64", single),
    ] {
        for order in ["le", "be"] {
            let op = format!("builtin.ByteBuffer.write_{ty}_{order}");
            let rejected = invoke(&op, vec![buf.clone(), zero.clone(), wrong.clone()]);
            assert!(rejected.is_err(), "{op}");
        }
    }
    let wrong = V::machine_int_val(U16(0x101));
    assert!(
        invoke(
            "builtin.ByteBuffer.write_u8",
            vec![buf.clone(), zero.clone(), wrong]
        )
        .is_err()
    );
    for offset in [V::int(-1), V::int(u64::MAX), V::int(u128::MAX)] {
        let write = |value| {
            invoke(
                "builtin.ByteBuffer.write_u8",
                vec![buf.clone(), offset.clone(), value],
            )
        };
        assert!(write(V::byte(7)).unwrap().is_bool(false));
        assert!(write(V::int(7)).is_err());
    }
    let bytes = some(call(
        "builtin.ByteBuffer.snapshot",
        vec![buf, zero, V::int(8)],
    ));
    assert_eq!(bytes.raw_bytes().unwrap(), [0; 8]);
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
    assert_eq!(
        call("builtin.Scalar.to_int", vec![s.clone()])
            .integer()
            .unwrap(),
        &0x10ffff.into()
    );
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
