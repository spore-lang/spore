#![cfg(unix)]

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const COMPILER: &str = env!("CARGO_BIN_EXE_sporec");

fn build(dir: &Path, source: &str) -> Output {
    fs::write(dir.join("entry.sp"), source).unwrap();
    Command::new(COMPILER)
        .current_dir(dir)
        .args(["build", "entry.sp", "-o", "app"])
        .output()
        .unwrap()
}

#[test]
fn standalone_results_agree_with_the_evaluator_without_sources_or_tools() {
    for (source, expected) in [
        (include_str!("../../../examples/calendar.sp"), "146097"),
        ("fn main() -> Unit { () }", "()"),
        (
            "module api { pub type Box[A:Type] { pub fn keep(x:A) -> A { x } } }
             static main = api.Box[Int].keep(42);",
            "42",
        ),
        (
            "static answer = -9223372036854775808;",
            "-9223372036854775808",
        ),
        ("static main = if 3 != 4 { false } else { true };", "false"),
        (
            "fn choose(x: Int) -> Int {
                match x {
                    0 when false => 99,
                    let n when Int.is_nonzero(n) => {
                        let q = 12 / n;
                        if q > 2 { q } else if n > 0 { n + 1 } else { 0 }
                    },
                    _ => 0
                }
             }
             static main = choose(0) + choose(3) * 10 + choose(6);",
            "47",
        ),
        (
            "static main = match 1 {
                0 when 9223372036854775807 + 1 > 0 => 0,
                _ when (false, 2 > 0) => 1,
                _ => 2
            };",
            "2",
        ),
        (
            "fn pick(n: Int) -> Int {
                let p = (n, (true, n + 1));
                match p {
                    (0, _) => 0,
                    (let x, (Bool.True {}, let y)) when (let z = y + 1, x > 0) => z,
                    _ => n
                }
            }
            static main = pick(5) + pick(0) + pick(-1);",
            "6",
        ),
        (
            "fn f(x: Int, erased h: when (Int.is_nonzero(x))) -> Int { -7 / x }
          static main = f(3, ()) + f(-3, ());",
            "0",
        ),
        (
            "fn choose(b: Bool) -> Int { match b { Bool.False {} => 1, Bool.True {} => 2 } }
          static main = choose(false) * 10 + choose(true);",
            "12",
        ),
        (
            "fn on(b: Bool.True) -> Int { if b { 1 } else { 0 } }
             fn off(b: Bool.False) -> Int { if b { 1 } else { 0 } }
             static main = on(Bool.True {}) - off(Bool.False {});",
            "1",
        ),
        (
            "fn keep_second(x: Int, y: Int) -> Int { y }
             static main = keep_second(9223372036854775807 + 1, 42);",
            "42",
        ),
        (
            "static main = if true { 7 } else { 9223372036854775807 + 1 };",
            "7",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let built = build(dir.path(), source);
        assert!(built.status.success(), "{source}: {built:?}");
        let reference = Command::new(COMPILER)
            .arg("run")
            .arg(dir.path().join("entry.sp"))
            .output()
            .unwrap();
        assert!(reference.status.success(), "{reference:?}");
        assert_eq!(reference.stdout, format!("{expected}\n").as_bytes());
        fs::remove_file(dir.path().join("entry.sp")).unwrap();
        let out = Command::new(dir.path().join("app"))
            .current_dir(dir.path())
            .env_clear()
            .output()
            .unwrap();
        assert!(out.status.success(), "{source}: {out:?}");
        assert_eq!(out.stdout, reference.stdout);
        assert!(out.stderr.is_empty(), "{out:?}");
    }
}

#[test]
fn scalar_products_check_overflow_before_the_first_comparison() {
    for source in [
        "static main = match 1 { _ when (false, 9223372036854775807 + 1 > 0) => 1, _ => 2 };",
        "static main = if (false, 9223372036854775807 + 1 > 0) { 1 } else { 2 };",
        "static main = match (0, 9223372036854775807 + 1) { (1, 2) => 1, _ => 2 };",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let built = build(dir.path(), source);
        assert!(built.status.success(), "{source}: {built:?}");
        let out = Command::new(dir.path().join("app")).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{source}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("64-bit"));
    }
}

#[test]
fn direct_calls_resolve_imports_and_propagate_intermediate_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    fs::write(dir.join("math.sp"), "pub fn add(x: Int) -> Int { x + 1 }").unwrap();
    let built = build(
        dir,
        "import math; fn main() -> Int { math.add(9223372036854775807) - 1 }",
    );
    assert!(built.status.success(), "{built:?}");
    let out = Command::new(dir.join("app")).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("64-bit"));
}

#[test]
fn unsupported_or_unchecked_code_never_becomes_an_executable() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (source, reason) in [
        ("static main = 1 / 0;", "missing_evidence"),
        ("axiom static raw: Int; static main = raw;", "runtime axiom"),
        ("fn main(erased p: Unit) -> Int { 9 }", "explicit Int"),
        ("static main = 9223372036854775808;", "64-bit"),
        ("static main = \"text\";", "Str"),
        ("fn main() ~> Int { 2 }", "pure"),
        ("fn main(n: Int) -> Int { n }", "--object"),
        (
            "fn main() -> Int { let f = (x: Int) => x; f(2) }",
            "unsupported",
        ),
    ] {
        let out = build(dir, source);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{source}: {out:?}"
        );
        assert!(!dir.join("app").exists());
    }
}

#[test]
fn a_linker_failure_or_existing_output_never_publishes_over_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    fs::write(dir.join("entry.sp"), "static main = 1;").unwrap();
    let out = Command::new(COMPILER)
        .env("PATH", dir)
        .current_dir(dir)
        .args(["build", "entry.sp", "-o", "app"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cc"));
    assert!(!dir.join("app").exists());
    fs::write(dir.join("app"), "keep").unwrap();
    assert!(!build(dir, "static main = 2;").status.success());
    assert_eq!(fs::read(dir.join("app")).unwrap(), b"keep");
}

#[test]
fn one_object_accepts_runtime_inputs_and_matches_wide_integer_arithmetic() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    fs::write(
        dir.join("ops.sp"),
        r#"
        fn main(op: Int, unused: Int, x: Int, y: Int) -> Int {
            match op {
                0 => x + y, 1 => x - y, 2 => x * y,
                3 => if Int.is_nonzero(y) { x / y } else { 42 },
                4 => if Int.is_nonzero(y) { x % y } else { 42 },
                5 => -x,
                let n => if x < y { n } else if x == y { 0 } else { -n },
            }
        }
    "#,
    )
    .unwrap();
    let built = Command::new(COMPILER)
        .env("PATH", dir)
        .current_dir(dir)
        .args(["build", "--object", "ops.sp", "-o", "ops.o"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    fs::write(dir.join("caller.c"), r#"
        #include <inttypes.h>
        #include <stdio.h>
        #include <stdlib.h>
        extern int32_t spore_main(int64_t *, int64_t, int64_t, int64_t, int64_t);
        int main(int argc, char **argv) {
            for (int op = 0; op <= 6; ++op)
                for (int i = 1; i < argc; ++i)
                    for (int j = 1; j < argc; ++j) {
                        int64_t out;
                        int32_t status = spore_main(&out, op, 1234, strtoll(argv[i], 0, 10), strtoll(argv[j], 0, 10));
                        if (status == 1) puts("overflow");
                        else if (status == 0) printf("%" PRId64 "\n", out);
                        else return 2;
                    }
        }
    "#).unwrap();
    let link = Command::new("cc")
        .current_dir(dir)
        .args(["caller.c", "ops.o", "-o", "probe"])
        .output()
        .unwrap();
    assert!(link.status.success(), "{link:?}");
    let values = [
        i64::MIN,
        i64::MIN + 1,
        -17,
        -3,
        -1,
        0,
        1,
        3,
        17,
        i64::MAX - 1,
        i64::MAX,
    ]
    .map(i128::from);
    let output = Command::new(dir.join("probe"))
        .args(values.map(|v| v.to_string()))
        .env_clear()
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let actual = String::from_utf8(output.stdout).unwrap();
    let mut lines = actual.lines();
    for op in 0..=6 {
        for x in values {
            for y in values {
                let wide = match op {
                    0 => x + y,
                    1 => x - y,
                    2 => x * y,
                    3 | 4 if y == 0 => 42,
                    3 => x.div_euclid(y),
                    4 => x.rem_euclid(y),
                    5 => -x,
                    _ => (y - x).signum() * op,
                };
                let expected =
                    i64::try_from(wide).map_or_else(|_| "overflow".into(), |v| v.to_string());
                assert_eq!(
                    lines.next(),
                    Some(expected.as_str()),
                    "op {op}, x {x}, y {y}"
                );
            }
        }
    }
    assert_eq!(lines.next(), None);
}
