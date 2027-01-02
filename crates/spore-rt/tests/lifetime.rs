use spore_rt::{Next, Runtime, Value};

#[test]
fn native_constants_follow_the_program_when_reusing_a_runtime() {
    use spore_rt::aot::{Api::*, Data, Entry, Function, Program, SERVICES, Script};
    use std::sync::LazyLock;

    fn data(n: &str, op: &str) -> Data {
        Data {
            entry: Entry::Script(Script::Value),
            strings: vec![n.into(), op.into()],
            keys: vec![],
            view: Default::default(),
            functions: vec![Function {
                offset: 0,
                slots: 3,
            }],
            byte_arrays: vec![],
        }
    }
    static ADD: LazyLock<Data> = LazyLock::new(|| data("18446744073709551616", "builtin.Int.add"));
    static MUL: LazyLock<Data> = LazyLock::new(|| data("9", "builtin.Int.multiply"));

    let mut vm = Runtime::default();
    for (data, expected) in [(&*ADD, "36893488147419103232"), (&*MUL, "81")] {
        let program = Program {
            data,
            invoke: |_, frame| {
                for (op, x, y) in [
                    (Int, 0, 0),
                    (IsInt, 0, 0),
                    (Primitive, 1, 1),
                    (Push, 0, 0),
                    (Push, 0, 0),
                    (Call, 2, 1),
                    (Return, 2, 0),
                ] {
                    assert_eq!(SERVICES[op as usize](frame, x, y, 0), 1);
                }
            },
            request: |_, _, _| unreachable!(),
        };
        assert_eq!(program.start(&mut vm).unwrap().render().unwrap(), expected);
    }
}

#[test]
fn host_buffers_share_the_spore_byte_list_interface() {
    let chunk = Value::bytes(vec![0, 128, 255]);
    let tail = chunk.required("rest").unwrap();
    let bytes = Value::record(
        "builtin.List.Item",
        "List[os.Byte].Item",
        vec![
            ("value", chunk.required("value").unwrap()),
            ("rest", tail.clone()),
        ],
    );
    assert_eq!(bytes.raw_bytes().unwrap(), [0, 128, 255]);
    assert_eq!(tail.raw_bytes().unwrap(), [128, 255]);
    let step = Value::closure(
        |_, _, a| {
            let head = a[0].machine_int()?.to_bigint();
            let remaining = a[1].raw_bytes()?.len();
            let suffix = a[2].integer()?;
            Ok(Next::Done(Value::int(head + remaining + 10 * suffix)))
        },
        vec![],
    );
    let sum = Runtime::default().fold(Value::int(0), step, chunk).unwrap();
    assert_eq!(sum.render().unwrap(), "26792");

    let fold = Value::primitive(spore_rt::aot::primitive("builtin.List.fold_left").unwrap());
    let step = Value::closure(
        |_, env, args| {
            let byte = args[1].machine_int()?.to_bigint();
            Ok(Next::Done(Value::int(
                args[0].integer()? * env[0].integer()? + byte,
            )))
        },
        vec![Value::int(256)],
    );
    for (list, expected) in [
        (Value::bytes(vec![]), 1),
        (tail.clone(), 0x180ff),
        (bytes, 0x10080ff),
    ] {
        let result = Runtime::default()
            .call(fold.clone(), vec![step.clone(), Value::int(1), list])
            .unwrap();
        assert_eq!(result.integer().unwrap(), &expected.into());
    }
    assert_eq!(tail.raw_bytes().unwrap(), [128, 255]);
}

#[test]
fn compact_naturals_can_be_observed_even_when_unary_output_is_too_large() {
    let large = Value::natural(u128::MAX.into());
    let previous = large.required("previous").unwrap();
    assert_eq!(previous.nat().unwrap(), &(u128::MAX - 1).into());
    assert!(large.render().is_err());
    assert!(Value::natural(0.into()).field("previous").is_none());
}

#[test]
fn deep_shared_graphs_and_tail_calls_do_not_recurse_on_the_thread_stack() {
    let mut rest = Value::int(42);
    for _ in 0..50_000 {
        rest = Value::record("Cons", "Cons", vec![("tail", rest)]);
    }
    let keep = rest.clone();
    let mut f = Value::closure(|_, _, _| Ok(Next::Done(Value::int(7))), vec![]);
    for _ in 0..50_000 {
        f = Value::closure(|_, env, _| Ok(Next::Tail(env[0].clone(), vec![])), vec![f]);
    }
    let graph = Value::record("Root", "Root", vec![("left", rest), ("right", f.clone())]);
    let value = Runtime::default().call(f, vec![]).unwrap();
    assert_eq!(value.render().unwrap(), "7");
    drop(graph);
    assert_eq!(keep.required("tail").unwrap().tag(), Some("Cons"));
    // Releasing the first edge makes the second edge unique. Its deep
    // subtree must still be released iteratively.
    drop(Value::record(
        "Pair",
        "Pair",
        vec![("left", keep.clone()), ("right", keep)],
    ));
}

#[test]
fn byte_array_calls_accept_compact_host_bytes_and_preserve_cow_isolation() -> spore_rt::Result<()> {
    let mut runtime = Runtime::default();
    let mut call = |name: &str, args| {
        let op = spore_rt::aot::primitive(&format!("builtin.ByteArray.{name}")).unwrap();
        runtime.call(Value::primitive(op), args)
    };
    let failed = call("new", vec![Value::int(-1)])?;
    assert_eq!(failed.tag(), Some("builtin.Option.None"));
    let b = call("new", vec![Value::int(4)])?.required("value")?;
    assert_eq!(b.render()?, "<byte array>");
    assert_eq!(call("length", vec![b.clone()])?.integer()?, &4.into());
    let compact = Value::bytes(vec![0, 128, 255]);
    let source = call("from_list", vec![compact.clone()])?;
    let negative = call("write", vec![b.clone(), Value::int(-1), source.clone()])?;
    assert_eq!(negative.tag(), Some("builtin.Option.None"));
    let b = call("write", vec![b, Value::int(1), source])?.required("value")?;
    let all = vec![b.clone(), Value::int(0), Value::int(4)];
    let first = call("slice", all.clone())?.required("value")?;
    let first = call("to_list", vec![first])?;
    assert!(first.render()?.starts_with("List[Byte].Item"));
    assert!(first.render()?.contains("List[Byte].Empty"));
    let prefix = Value::record(
        "builtin.List.Item",
        "List[Byte].Item",
        vec![("value", compact.required("value")?), ("rest", compact)],
    );
    let prefix = call("from_list", vec![prefix])?;
    let rejected = call("write", vec![b.clone(), Value::int(1), prefix])?;
    assert_eq!(rejected.tag(), Some("builtin.Option.None"));
    assert_eq!(
        call("slice", all.clone())?
            .required("value")?
            .byte_array()?
            .as_slice(),
        [0, 0, 128, 255]
    );
    let b = call("set", vec![b, Value::int(0), Value::byte(1)])?.required("value")?;
    assert_eq!(
        call("slice", vec![b.clone(), Value::int(0), Value::int(4)])?
            .required("value")?
            .byte_array()?
            .as_slice(),
        [1, 0, 128, 255]
    );
    assert_eq!(first.raw_bytes()?, [0, 0, 128, 255]);
    assert_eq!(
        call("get", vec![b.clone(), Value::int(2)])?
            .required("value")?
            .machine_int()?,
        spore_rt::machine_int::MachineInt::U8(128)
    );
    let pushed = call("push", vec![b.clone(), Value::byte(9)])?;
    let combined = call("append", vec![b.clone(), pushed])?;
    assert_eq!(
        call("length", vec![combined.clone()])?.integer()?,
        &9.into()
    );
    assert_eq!(
        call("to_list", vec![combined.clone()])?.raw_bytes()?,
        [1, 0, 128, 255, 1, 0, 128, 255, 9]
    );
    let list = call("to_list", vec![b])?;
    let from_list = call("from_list", vec![list])?;
    assert!(
        call(
            "same",
            vec![
                from_list,
                Value::byte_array_val(spore_rt::buffer::ByteArray::from(vec![1, 0, 128, 255]))
            ]
        )?
        .is_bool(true)
    );
    assert!(
        call(
            "same",
            vec![
                combined,
                Value::byte_array_val(spore_rt::buffer::ByteArray::from(vec![1]))
            ]
        )?
        .is_bool(false)
    );
    assert!(call("length", vec![Value::int(4)]).is_err());
    Ok(())
}
