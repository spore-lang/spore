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
fn byte_buffer_calls_accept_compact_host_bytes_and_preserve_earlier_snapshots()
-> spore_rt::Result<()> {
    let mut runtime = Runtime::default();
    let mut call = |name: &str, args| {
        let op = spore_rt::aot::primitive(&format!("builtin.ByteBuffer.{name}")).unwrap();
        runtime.call(Value::primitive(op), args)
    };
    let failed = call("new", vec![Value::int(-1)])?;
    assert_eq!(failed.tag(), Some("builtin.Option.None"));
    let b = call("new", vec![Value::int(4)])?.required("value")?;
    assert_eq!(b.render()?, "<byte buffer>");
    assert_eq!(call("length", vec![b.clone()])?.integer()?, &4.into());
    let compact = Value::bytes(vec![0, 128, 255]);
    let negative = call("write", vec![b.clone(), Value::int(-1), compact.clone()])?;
    assert_eq!(negative.render()?, "false");
    let written = call("write", vec![b.clone(), Value::int(1), compact.clone()])?;
    assert_eq!(written.render()?, "true");
    let all = vec![b.clone(), Value::int(0), Value::int(4)];
    let first = call("snapshot", all.clone())?.required("value")?;
    assert!(first.render()?.starts_with("List[Byte].Item"));
    assert!(first.render()?.contains("List[Byte].Empty"));
    let prefix = Value::record(
        "builtin.List.Item",
        "List[Byte].Item",
        vec![("value", compact.required("value")?), ("rest", compact)],
    );
    let rejected = call("write", vec![b.clone(), Value::int(1), prefix])?;
    assert_eq!(rejected.render()?, "false");
    assert_eq!(
        call("snapshot", all.clone())?
            .required("value")?
            .raw_bytes()?,
        [0, 0, 128, 255]
    );
    let changed = call(
        "write_u32_le",
        vec![
            b,
            Value::int(0),
            Value::machine_int_val(spore_rt::machine_int::MachineInt::U32(0x04030201)),
        ],
    )?;
    assert_eq!(changed.render()?, "true");
    assert_eq!(
        call("snapshot", all)?.required("value")?.raw_bytes()?,
        [1, 2, 3, 4]
    );
    assert_eq!(first.raw_bytes()?, [0, 0, 128, 255]);
    assert!(call("length", vec![Value::int(4)]).is_err());
    Ok(())
}

#[test]
fn ref_cells_reclaim_immediately_while_runtime_stays_alive() -> spore_rt::Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct DropProbe(Arc<AtomicUsize>);
    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let dropped = Arc::new(AtomicUsize::new(0));
    let mut runtime = Runtime::default();
    let new = Value::primitive(spore_rt::aot::primitive("builtin.Ref.new").unwrap());
    let get = Value::primitive(spore_rt::aot::primitive("builtin.Ref.get").unwrap());
    let set = Value::primitive(spore_rt::aot::primitive("builtin.Ref.set").unwrap());

    let cell = runtime.call(new, vec![Value::handle(DropProbe(dropped.clone()))])?;
    assert_eq!(dropped.load(Ordering::Relaxed), 0);

    let first_alias = runtime.call(get.clone(), vec![cell.clone()])?;
    runtime.call(
        set.clone(),
        vec![cell.clone(), Value::handle(DropProbe(dropped.clone()))],
    )?;
    assert_eq!(dropped.load(Ordering::Relaxed), 0);
    drop(first_alias);
    assert_eq!(dropped.load(Ordering::Relaxed), 1);

    runtime.call(set, vec![cell.clone(), Value::int(99)])?;
    assert_eq!(dropped.load(Ordering::Relaxed), 2);
    assert_eq!(runtime.call(get, vec![cell.clone()])?.render()?, "99");

    drop(cell);
    assert_eq!(dropped.load(Ordering::Relaxed), 2);
    drop(runtime);
    Ok(())
}

#[test]
fn ref_cells_drop_deep_values_iteratively() -> spore_rt::Result<()> {
    let mut rest = Value::int(1);
    for _ in 0..50_000 {
        rest = Value::record("Cons", "Cons", vec![("tail", rest)]);
    }
    let cell = Value::reference(rest);
    cell.set_ref(Value::int(0))?;
    drop(cell);
    Ok(())
}

#[test]
fn scc_ring_reclaims_deterministically_on_external_drop_and_renders_cycles() -> spore_rt::Result<()>
{
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct DropProbe(Arc<AtomicUsize>);
    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let dropped = Arc::new(AtomicUsize::new(0));
    let mut vm = Runtime::default();
    vm.rec_begin(2);
    let slot_a = vm.rec_slot(0)?;
    let slot_b = vm.rec_slot(1)?;
    let node_a = Value::record(
        "Node",
        "Node",
        vec![
            ("value", Value::int(1)),
            ("probe", Value::handle(DropProbe(dropped.clone()))),
            ("next", slot_b),
        ],
    );
    let node_b = Value::record(
        "Node",
        "Node",
        vec![("value", Value::int(2)), ("next", slot_a)],
    );
    vm.rec_bind(0, node_a)?;
    vm.rec_bind(1, node_b)?;
    let sealed = vm.rec_seal()?;
    let root = sealed[0].clone();
    drop(sealed);
    assert_eq!(dropped.load(Ordering::Relaxed), 0);
    assert_eq!(
        root.render()?,
        "Node { value: 1, probe: <host handle>, next: Node { value: 2, next: <cycle> } }"
    );
    let pair = Value::record(
        "#tuple",
        "#tuple",
        vec![("0", root.clone()), ("1", root.clone())],
    );
    assert_eq!(
        pair.render()?,
        "(Node { value: 1, probe: <host handle>, next: Node { value: 2, next: <cycle> } }, <shared>)"
    );
    drop(pair);
    assert_eq!(dropped.load(Ordering::Relaxed), 0);
    drop(root);
    assert_eq!(dropped.load(Ordering::Relaxed), 1);
    Ok(())
}

#[test]
fn scc_closure_node_mutual_cycle_calls_and_reclaims_cleanly() -> spore_rt::Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct DropProbe(Arc<AtomicUsize>);
    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let dropped = Arc::new(AtomicUsize::new(0));
    let mut vm = Runtime::default();
    vm.rec_begin(2);
    let s_get = vm.rec_slot(0)?;
    let s_node = vm.rec_slot(1)?;
    let get = Value::closure(
        |_, env, _| Ok(Next::Done(env[0].required("value")?)),
        vec![s_node.clone(), Value::handle(DropProbe(dropped.clone()))],
    );
    let node = Value::record(
        "CallbackNode",
        "CallbackNode",
        vec![("value", Value::int(42)), ("get", s_get), ("next", s_node)],
    );
    vm.rec_bind(0, get)?;
    vm.rec_bind(1, node)?;
    let sealed = vm.rec_seal()?;
    let root = sealed[1].clone();
    drop(sealed);
    assert_eq!(vm.call(root.required("get")?, vec![])?.render()?, "42");
    assert_eq!(dropped.load(Ordering::Relaxed), 0);
    drop(root);
    assert_eq!(dropped.load(Ordering::Relaxed), 1);
    Ok(())
}

#[test]
fn acyclic_wrapper_over_chained_scc_groups_reclaims_both_blocks() -> spore_rt::Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct DropProbe(Arc<AtomicUsize>);
    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let dropped = Arc::new(AtomicUsize::new(0));
    let mut vm = Runtime::default();

    vm.rec_begin(1);
    let sb = vm.rec_slot(0)?;
    vm.rec_bind(
        0,
        Value::record(
            "Node",
            "Node",
            vec![
                ("probe", Value::handle(DropProbe(dropped.clone()))),
                ("next", sb),
            ],
        ),
    )?;
    let b = vm.rec_seal()?.into_iter().next().unwrap();

    vm.rec_begin(1);
    let sa = vm.rec_slot(0)?;
    vm.rec_bind(
        0,
        Value::record(
            "Node",
            "Node",
            vec![
                ("probe", Value::handle(DropProbe(dropped.clone()))),
                ("down", b),
                ("next", sa),
            ],
        ),
    )?;
    let a = vm.rec_seal()?.into_iter().next().unwrap();

    let wrapper = Value::record(
        "Outer",
        "Outer",
        vec![
            ("probe", Value::handle(DropProbe(dropped.clone()))),
            ("entry", a),
        ],
    );
    assert_eq!(dropped.load(Ordering::Relaxed), 0);
    drop(wrapper);
    assert_eq!(dropped.load(Ordering::Relaxed), 3);
    Ok(())
}
