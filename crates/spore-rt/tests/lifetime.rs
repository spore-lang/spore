use spore_rt::{Next, Runtime, Value};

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
    let value = Runtime.call(f, vec![]).unwrap();
    assert_eq!(value.render(), "7");
    drop(graph);
    assert_eq!(keep.required("tail").unwrap().tag(), Some("Cons"));
}
