use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use wasmi::{Engine, Instance, Linker, Module, Store};

fn build(root: &Path, source: &str, flags: &[&str]) -> Output {
    fs::write(root.join("main.sp"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_sporec"))
        .current_dir(root)
        .env("PATH", root)
        .args(["build", "--wasm"])
        .args(flags)
        .args(["main.sp", "-o", "main.wasm"])
        .output()
        .unwrap()
}

fn compile(source: &str) -> (Store<()>, Instance) {
    let dir = tempfile::tempdir().unwrap();
    let output = build(dir.path(), source, &[]);
    assert!(output.status.success(), "{output:?}");
    let engine = Engine::default();
    let bytes = fs::read(dir.path().join("main.wasm")).unwrap();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    assert_eq!(module.imports().count(), 0);
    assert_eq!(module.exports().count(), 1);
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
    for other in ["--object", "--managed"] {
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
