use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use wasmi::{Engine, Instance, Linker, Module, Store};

fn build(root: &Path, source: &str, flags: &[&str]) -> Output {
    emit(root, source, "--wasm", flags)
}

fn emit(root: &Path, source: &str, target: &str, flags: &[&str]) -> Output {
    fs::write(root.join("main.sp"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_sporec"))
        .current_dir(root)
        .env("PATH", root)
        .args(["build", target])
        .args(flags)
        .args(["main.sp", "-o", "main.wasm"])
        .output()
        .unwrap()
}

fn compile(source: &str) -> (Store<()>, Instance) {
    load(source, "--wasm", false)
}

fn load(source: &str, target: &str, simd: bool) -> (Store<()>, Instance) {
    let dir = tempfile::tempdir().unwrap();
    let output = emit(dir.path(), source, target, &[]);
    assert!(output.status.success(), "{output:?}");
    let engine = Engine::default();
    let bytes = fs::read(dir.path().join("main.wasm")).unwrap();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    assert_eq!(module.imports().count(), 0);
    assert_eq!(
        module.exports().count(),
        if target == "--wasm" { 1 } else { 3 }
    );
    let mut config = wasmi::Config::default();
    config.wasm_relaxed_simd(false).wasm_simd(false);
    assert_eq!(
        Module::new(&Engine::new(&config), &bytes[..]).is_err(),
        simd
    );
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    (store, instance)
}

#[test]
fn scalar_wasm_handles_boundaries_without_trapping() {
    let (mut store, instance) = compile(
        r#"
        fn product(a: Int, b: Int) -> Int { a * b }
        fn main(op: Int, x: Int, y: Int) -> Int {
            match op {
                0 => x + y, 1 => x - y, 2 => product(x, y),
                3 when y != 0 => x / y, 4 when y != 0 => x % y,
                5 => if x <= y { x } else { y },
                6 => if x >= y { x } else { y },
                7 => if product(x, y) > 0 { 1 } else { 0 },
                _ => 42,
            }
        }
    "#,
    );
    let call = instance
        .get_typed_func::<(i64, i64, i64), (i32, i64)>(&store, "spore_main")
        .unwrap();
    let values = [i64::MIN, i64::MIN + 1, -23, -3, -1, 0, 1, 3, 23, i64::MAX];
    for op in 0..=7 {
        for x in values {
            for y in values {
                let expected = match op {
                    0 => x.checked_add(y),
                    1 => x.checked_sub(y),
                    2 => x.checked_mul(y),
                    3 | 4 if y == 0 => Some(42),
                    3 => x.checked_div_euclid(y),
                    4 => Some(i128::from(x).rem_euclid(i128::from(y)) as i64),
                    5 => Some(x.min(y)),
                    6 => Some(x.max(y)),
                    _ => x.checked_mul(y).map(|p| i64::from(p > 0)),
                };
                let result = call.call(&mut store, (op, x, y)).unwrap();
                assert_eq!(
                    result,
                    expected.map_or((1, 0), |n| (0, n)),
                    "op {op}, x {x}, y {y}"
                );
            }
        }
    }
}

#[test]
fn wasm_keeps_guards_local_and_never_evaluates_an_unselected_arm() {
    let (mut store, instance) = compile(
        r#"
        fn main(x: Int, y: Int) -> Bool {
            match (x < 0, y == 0) {
                (Bool.True {}, _) when x + y < 0 => true,
                (_, Bool.True {}) => false,
                _ => y < x,
            }
        }
    "#,
    );
    let call = instance
        .get_typed_func::<(i64, i64), (i32, i64)>(&store, "spore_main")
        .unwrap();
    for (args, result) in [
        ((-1, 0), (0, 1)),
        ((-1, 2), (0, 0)),
        ((2, 0), (0, 0)),
        ((i64::MAX, 1), (0, 1)),
        ((i64::MIN, -1), (1, 0)),
    ] {
        assert_eq!(call.call(&mut store, args).unwrap(), result);
    }
    let (mut store, instance) = compile("fn main() -> Unit { () }");
    let call = instance
        .get_typed_func::<(), (i32, i64)>(&store, "spore_main")
        .unwrap();
    assert_eq!(call.call(&mut store, ()).unwrap(), (0, 0));
}

#[test]
fn wasm_rejects_unsupported_inputs_and_preserves_existing_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("main.wasm");
    for (source, expected) in [
        ("fn main() -> Int { true }", "type_mismatch"),
        ("fn main() ~> Int { 1 }", "pure"),
        ("fn main(x: Bool) -> Bool { x }", "explicit Int"),
        ("static main = 9223372036854775808;", "signed 64-bit"),
    ] {
        let out = build(root, source, &[]);
        assert!(!out.status.success() && !path.exists());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(expected),
            "{out:?}"
        );
    }
    for other in ["--object", "--managed", "--wasm-batch"] {
        let out = build(root, "static main = 1;", &[other]);
        assert!(!out.status.success() && !path.exists());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(other),
            "{out:?}"
        );
    }
    fs::write(&path, b"keep").unwrap();
    assert!(!build(root, "static main = 1;", &[]).status.success());
    assert_eq!(fs::read(path).unwrap(), b"keep");
}

#[test]
fn batch_preserves_lane_order_checked_results_and_first_matching_guard() {
    let (mut store, instance) = load(
        r#"
        fn square(x: Int) -> Int { x * x }
        fn main(x: Int, y: Int) -> Int {
            match (x, y) {
                (0, 3) => 9,
                (0, _) => 11,
                (_, _) when (if x < 0 { y != 0 } else { false }) => x - y,
                (_, _) when (if x <= y { y >= 2 } else { false }) => square(x) + y,
                _ => if x > y { x * y } else if x == y { 17 } else { 13 },
            }
        }
    "#,
        "--wasm-batch",
        true,
    );
    let memory = instance.get_memory(&store, "memory").unwrap();
    let batch = instance
        .get_typed_func::<i32, i32>(&store, "spore_batch")
        .unwrap();
    let xs = [
        0i64,
        3,
        -2,
        -1,
        i64::MAX,
        i64::MIN,
        i64::MIN,
        4,
        1 << 33,
        1,
        0,
        1,
        5,
    ];
    let ys = [3i64, 4, 7, 0, 2, -1, 1, i64::MAX, 7, 5, 1, 1, 3];
    for count in 1..=xs.len() {
        let words = xs[..count]
            .iter()
            .chain(&ys[..count])
            .flat_map(|n| n.to_le_bytes())
            .collect::<Vec<_>>();
        memory.data_mut(&mut store).fill(0xaa);
        memory.write(&mut store, 0, &words).unwrap();
        assert_eq!(batch.call(&mut store, count as i32).unwrap(), 0);
        let bytes = memory.data(&store);
        assert_eq!(&bytes[..words.len()], words);
        assert!(bytes[4 * count * 8..].iter().all(|&b| b == 0xaa));
        let get = |i: usize| i64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
        for i in 0..count {
            let (x, y) = (xs[i], ys[i]);
            let expected = if x == 0 && y == 3 {
                Some(9)
            } else if x == 0 {
                Some(11)
            } else if x < 0 && y != 0 {
                x.checked_sub(y)
            } else if x <= y && y >= 2 {
                x.checked_mul(x).and_then(|v| v.checked_add(y))
            } else if x > y {
                x.checked_mul(y)
            } else if x == y {
                Some(17)
            } else {
                Some(13)
            };
            assert_eq!(
                (get(2 * count + i), get(3 * count + i)),
                expected.map_or((1, 0), |v| (0, v))
            );
        }
    }
}

#[test]
fn batch_checks_the_whole_layout_before_writing_and_accepts_growth() {
    let (mut store, instance) = load("static main = 42;", "--wasm-batch", true);
    let memory = instance.get_memory(&store, "memory").unwrap();
    let f = instance
        .get_typed_func::<i32, i32>(&store, "spore_batch")
        .unwrap();
    memory.data_mut(&mut store).fill(0xfe);
    for n in [-1, i32::MIN, i32::MAX, 4097, 0] {
        assert_eq!(f.call(&mut store, n).unwrap(), i32::from(n != 0));
        assert!(memory.data(&store).iter().all(|&x| x == 0xfe));
    }
    assert_eq!(f.call(&mut store, 4096).unwrap(), 0);
    assert_eq!(memory.grow(&mut store, 1).unwrap(), 1);
    assert_eq!(f.call(&mut store, 4097).unwrap(), 0);
    let results = memory.data(&store);
    assert!(results[..4097 * 8].iter().all(|&b| b == 0));
    assert!(
        results[4097 * 8..4097 * 16]
            .chunks_exact(8)
            .all(|x| x == 42i64.to_le_bytes())
    );
}

#[test]
fn unsupported_operations_use_the_scalar_batch_loop() {
    let (mut store, instance) = load(
        "fn main(x: Int, y: Int) -> Int { if y != 0 { x / y + x % y } else { 99 } }",
        "--wasm-batch",
        false,
    );
    let memory = instance.get_memory(&store, "memory").unwrap();
    let batch = instance
        .get_typed_func::<i32, i32>(&store, "spore_batch")
        .unwrap();
    let args = [-10i64, 10, i64::MIN, 5, 3, -3, -1, 0];
    let words: Vec<_> = args.into_iter().flat_map(i64::to_le_bytes).collect();
    memory.write(&mut store, 0, &words).unwrap();
    assert_eq!(batch.call(&mut store, 4).unwrap(), 0);
    let expected: Vec<_> = [0i64, 0, 1, 0, -2, -2, 0, 99]
        .into_iter()
        .flat_map(i64::to_le_bytes)
        .collect();
    assert_eq!(&memory.data(&store)[64..128], expected);
}

#[test]
fn inlining_budget_falls_back_before_expanding_the_whole_tree() {
    let mut source = String::from("fn double0(x: Int) -> Int { x + x }\n");
    for i in 1..9 {
        let prev = i - 1;
        source.push_str(&format!(
            "fn double{i}(x: Int) -> Int {{ double{prev}(double{prev}(x)) }}\n"
        ));
    }
    source.push_str("fn main(x: Int) -> Int { double8(x) }");
    let (mut store, instance) = load(&source, "--wasm-batch", false);
    let f = instance
        .get_typed_func::<i32, i32>(&store, "spore_batch")
        .unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    memory.write(&mut store, 0, &1i64.to_le_bytes()).unwrap();
    assert_eq!(f.call(&mut store, 2).unwrap(), 0);
    assert_eq!(&memory.data(&store)[16..24], &1i64.to_le_bytes());
    assert!(memory.data(&store)[24..48].iter().all(|&b| b == 0));
}
