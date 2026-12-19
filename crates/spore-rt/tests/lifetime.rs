use spore_rt::{Next, Runtime, Value};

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
            let head = a[0].integer()?;
            let remaining = a[1].raw_bytes()?.len();
            let suffix = a[2].integer()?;
            Ok(Next::Done(Value::int(head + remaining + 10 * suffix)))
        },
        vec![],
    );
    let sum = Runtime::default().fold(Value::int(0), step, chunk).unwrap();
    assert_eq!(sum.render(), "26792");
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
    assert_eq!(value.render(), "7");
    drop(graph);
    assert_eq!(keep.required("tail").unwrap().tag(), Some("Cons"));
}
