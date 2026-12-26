use spore_rt::{Result, Runtime, Value, aot::primitive};

fn call(name: &str, args: Vec<Value>) -> Result<Value> {
    let op = primitive(name).expect("registered floating-point primitive");
    Runtime::default().call(Value::primitive(op), args)
}

#[test]
fn runtime_calls_preserve_payloads_across_rendering_and_classification() -> Result<()> {
    for (width, payload) in [("F32", 0x7f80_0001u64), ("F64", 0xfff0_0000_0000_0042)] {
        let op = |key: &str, args| call(&format!("builtin.{width}.{key}"), args);
        let value = op("from_bits", vec![Value::int(payload)])?;
        assert_eq!(value.render()?, format!("{width}.from_bits({payload})"));
        let finite = op("is_finite", vec![value.clone()])?;
        assert_eq!(finite.render()?, "false");
        let bits = op("bits", vec![value])?;
        assert_eq!(bits.integer()?, &payload.into());
    }
    Ok(())
}

#[test]
fn runtime_calls_reject_mismatched_values_and_widths() -> Result<()> {
    let narrow = call("builtin.F32.from_int", vec![Value::int(1)])?;
    let wide = call("builtin.F64.from_int", vec![Value::int(2)])?;
    assert!(call("builtin.F32.add", vec![narrow.clone(), wide.clone()]).is_err());
    assert!(call("builtin.F32.from_f64", vec![narrow]).is_err());
    assert!(call("builtin.F64.from_f32", vec![wide]).is_err());
    assert!(call("builtin.F32.bits", vec![Value::int(7)]).is_err());
    assert!(call("builtin.F64.from_bits", vec![Value::boolean(true)]).is_err());
    assert!(primitive("builtin.F32.unregistered").is_none());
    Ok(())
}
