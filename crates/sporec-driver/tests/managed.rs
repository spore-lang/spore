#![cfg(all(feature = "native", unix))]

use std::{fs, path::Path, process::Command};

const COMPILER: &str = env!("CARGO_BIN_EXE_sporec");

fn sdk(dir: &Path) {
    let status = Command::new(env!("CARGO"))
        .args([
            "build",
            "--offline",
            "--locked",
            "--release",
            "-p",
            "spore-rt",
            "--target-dir",
        ])
        .arg(dir)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn managed_code_agrees_with_the_evaluator_after_removing_the_input() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    sdk(root);
    let source = r#"
        type Expr {
            cases {
                case Literal { pub field n: Int; }
                case Sub { pub field x: Expr; pub field y: Expr; }
            }
        }
        fn eval(e: Expr) -> Int {
            match e {
                Expr.Literal { n: let x } => x,
                Expr.Sub { x: let a, y: let b } => eval(a) - eval(b),
            }
        }
        fn increase(by: Int) -> (Int -> Int) { x => by + x }
        fn main() -> (: Int, : List[Int]) {
            let f = increase(18446744073709551616);
            let e = Expr.Sub { x: Expr.Literal { n: 1 }, y: Expr.Literal { n: 42 } };
            let x = eval(e);
            (x, [f(x), x % -3])
        }
    "#;
    fs::write(root.join("input.sp"), source).unwrap();
    let reference = Command::new(COMPILER)
        .current_dir(root)
        .args(["run", "input.sp"])
        .output()
        .unwrap();
    assert!(reference.status.success(), "{reference:?}");
    let build = Command::new(COMPILER)
        .current_dir(root)
        .args([
            "build",
            "--managed",
            "--runtime",
            "release",
            "input.sp",
            "-o",
            "app",
        ])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    fs::remove_file(root.join("input.sp")).unwrap();
    let result = Command::new(root.join("app"))
        .current_dir(root)
        .env_clear()
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, reference.stdout);
    assert!(result.stderr.is_empty());
}

#[test]
fn managed_build_requires_a_valid_entry_and_an_explicit_runtime() {
    let dir = tempfile::tempdir().unwrap();
    for (source, reason) in [
        ("fn main(x: Int) -> Int { x }", "without arguments"),
        ("static main = 1 / 0;", "missing_evidence"),
        ("static main = 42;", "libspore_rt.rlib"),
    ] {
        fs::write(dir.path().join("input.sp"), source).unwrap();
        let out = Command::new(COMPILER)
            .current_dir(dir.path())
            .args([
                "build",
                "--managed",
                "--runtime",
                ".",
                "input.sp",
                "-o",
                "app",
            ])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{out:?}"
        );
        assert!(!dir.path().join("app").exists());
    }
}
