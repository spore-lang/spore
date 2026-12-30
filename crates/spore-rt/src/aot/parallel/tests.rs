use super::*;
use crate::{
    Label,
    aot::{Api, Data, Entry, Frame, Function, SERVICES, Script},
};
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};

static RELEASED: AtomicUsize = AtomicUsize::new(0);

struct HeapProbe;

impl Drop for HeapProbe {
    fn drop(&mut self) {
        RELEASED.fetch_add(1, Ordering::Relaxed);
    }
}

fn link(item: impl Into<Label>, x: Value, tail: Value) -> Value {
    Value::record(
        "builtin.List.Item",
        item,
        vec![("value", x), ("rest", tail)],
    )
}

#[test]
fn packets_preserve_expanded_labels_and_compact_suffixes() {
    let empty = Value::record("builtin.List.Empty", "Chunk.Empty", vec![]);
    let x = Value::record("builtin.Refined", "Octet", vec![("value", Value::int(255))]);
    let suffix = Value::bytes(vec![9, 1, 0]).required("rest").unwrap();
    for tail in [empty, suffix] {
        let row = link("Chunk.Item", x.clone(), link("Chunk.Item", x.clone(), tail));
        let block = Block::pack(&row, &mut Budget { bytes: 2, cells: 2 }).unwrap();
        let copy = block.unpack();
        assert_eq!(copy.render(), row.render());
        assert_eq!(copy.raw_bytes(), row.raw_bytes());
        let end = copy.required("rest").unwrap().required("rest").unwrap();
        assert_eq!(
            matches!(&*end.0, Node::Bytes(..)),
            row.raw_bytes().unwrap().len() == 4
        );
    }
}

#[test]
fn unsupported_layouts_and_exhausted_budgets_do_not_cross_threads() {
    let zero = Value::byte(0);
    let tail = Value::bytes(vec![1, 2]);
    let one = link("Item", zero.clone(), tail.clone());
    assert!(Block::pack(&one, &mut Budget { bytes: 2, cells: 0 }).is_none());
    assert!(Block::pack(&one, &mut Budget { bytes: 1, cells: 1 }).is_none());
    let erased = Value::record("builtin.Refined", "Byte", vec![]);
    let level = Label::new("Item", vec![Value::parameter("i")]);
    for row in [
        link(level, zero.clone(), tail.clone()),
        link("Other", zero, one),
        link("Item", erased, tail.clone()),
        link("Item", Value::int(0), tail.clone()),
        link(
            "Item",
            Value::record(
                "builtin.Refined",
                "Byte",
                vec![("value", Value::boolean(true))],
            ),
            tail,
        ),
        Value::record("builtin.List.Item", "Item", vec![]),
        Value::handle(7),
    ] {
        assert!(Block::pack(&row, &mut Budget::share(1)).is_none());
    }
}

fn program() -> Program {
    static DATA: OnceLock<Data> = OnceLock::new();
    Program {
        data: DATA.get_or_init(|| Data {
            entry: Entry::Script(Script::Value),
            strings: vec![],
            keys: vec![],
            view: Default::default(),
            functions: (0..5).map(|offset| Function { offset, slots: 0 }).collect(),
        }),
        request: |_, _, _| panic!("the host must remain on the caller's thread"),
        invoke: |mode, frame: &mut Frame<'_>| {
            let vm = &mut *frame.vm;
            assert_eq!(vm.map_workers, Some(1));
            assert!(vm.host.is_none());
            assert!((vm.program.unwrap().request)(vm, "probe", vec![]).is_err());
            if mode == 0 && vm.heap.is_empty() {
                vm.heap.push(Value::handle(HeapProbe));
            }
            let x = frame.args[0].raw_bytes().unwrap()[0];
            frame.result = Some(match mode {
                1 if x == 2 || x == 5 || x == 7 => Err(format!("error {x}")),
                2 => Ok(Next::Done(Value::unit())),
                3 => Ok(Next::Done(Value::bytes(vec![
                    x;
                    MAX_BYTES / MAX_WORKERS + 1
                ]))),
                _ => Ok(Next::Done(Value::bytes(vec![x]))),
            });
        },
    }
}

fn jobs() -> Vec<Block> {
    (0..16)
        .map(|x| Block {
            prefix: None,
            tail: Tail::Bytes(vec![x]),
        })
        .collect()
}

#[test]
fn isolated_workers_are_bounded_and_errors_follow_fold_right() {
    assert!(execute(program(), 0, jobs(), 1).is_none());
    let output = execute(program(), 0, jobs(), usize::MAX).unwrap().unwrap();
    assert_eq!(output.len(), 16);
    for (i, row) in output.into_iter().rev().enumerate() {
        let bytes = row.unpack().raw_bytes().unwrap();
        assert_eq!(usize::from(bytes[0]), i);
    }
    assert_eq!(RELEASED.load(Ordering::Relaxed), MAX_WORKERS);
    let error = execute(program(), 1, jobs(), 4).unwrap().err().unwrap();
    assert_eq!(error, "error 7");
    assert!(execute(program(), 2, jobs(), 3).is_none());
    assert!(execute(program(), 3, jobs(), MAX_WORKERS).is_none());
}

#[test]
fn service_reassembles_the_outer_list_with_the_original_callee() {
    let program = program();
    let mut vm = Runtime {
        program: Some(program),
        map_workers: Some(4),
        ..Runtime::default()
    };
    let callee = Value::closure(
        |vm, _, args| {
            let mut xs = args[1].clone();
            let mut results = vec![];
            while xs.tag() == Some("builtin.List.Item") {
                results.push(vm.call(args[0].clone(), vec![xs.required("value")?])?);
                xs = xs.required("rest")?;
            }
            Ok(Next::Done(Value::list("End", "Chunk", results.into_iter())))
        },
        vec![],
    );
    let input = Value::list(
        "Empty",
        "Item",
        (1..=4).map(|x| Value::bytes(vec![x; MIN_BYTES / 4])),
    );
    let mut frame = Frame {
        vm: &mut vm,
        data: program.data,
        env: &[],
        args: vec![],
        slots: vec![Some(callee), None],
        inputs: vec![compiled(4, vec![]), input],
        result: None,
    };
    let call = SERVICES[Api::MapBytes as usize];
    assert_eq!(call(&mut frame, 1, 0, 0), 1);
    let mut rows = frame.get(1).clone();
    for n in 1..=4 {
        assert_eq!(
            rows.required("value").unwrap().raw_bytes().unwrap(),
            vec![n]
        );
        rows = rows.required("rest").unwrap();
    }
    assert_eq!(rows.render().unwrap(), "End {}");
    frame.inputs = vec![compiled(4, vec![]), rows];
    assert_eq!(call(&mut frame, 1, 0, 0), 1);
    assert_eq!(frame.get(1).render().unwrap(), "End {}");
}

#[test]
fn nested_maps_captures_and_small_inputs_stay_on_the_caller() {
    let mut vm = Runtime {
        program: Some(program()),
        map_workers: Some(4),
        ..Runtime::default()
    };
    let step = compiled(0, vec![]);
    let inputs =
        |n, size| Value::list("Empty", "Item", (0..n).map(|_| Value::bytes(vec![0; size])));
    let large = inputs(4, MIN_BYTES / 4);
    let captured = compiled(0, vec![Value::handle(7)]);
    assert!(prepare(&mut vm, &[captured, large.clone()]).is_none());
    assert!(prepare(&mut vm, &[step.clone(), inputs(1, MIN_BYTES)]).is_none());
    assert!(prepare(&mut vm, &[step.clone(), inputs(4, MIN_BYTES / 4 - 1)]).is_none());
    assert!(prepare(&mut vm, &[step.clone(), inputs(MAX_JOBS + 1, 1024)]).is_none());
    vm.map_workers = Some(1);
    assert!(prepare(&mut vm, &[step, large]).is_none());
}
