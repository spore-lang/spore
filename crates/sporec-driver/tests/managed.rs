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
        type Rectangle {
            pub field width: Int;
            pub field height: Int;
            pub property area: Int = width * height;
        }
        type Square <: Rectangle {
            pub field side: Int;
            pub property width: Int = side;
            pub property height: Int = side;
        }
        fn main() -> (: Int, : List[Int], : Int, : Bool, : Int) {
            let f = increase(18446744073709551616);
            let e = Expr.Sub { x: Expr.Literal { n: 1 }, y: Expr.Literal { n: 42 } };
            let x = eval(e);
            let square = Square { side: 3 };
            let text = "a🤖中";
            let n = List.inductor[Int](_ => Int, 0, (c, _, rest) => c + 2 * rest, Str.scalars(text));
            (x, [f(x), x % -3], square.area, text == "a🤖中", n)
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
fn resolved_sources_cannot_grant_permissions_or_bypass_proof_checking() {
    use std::{io::Write, process::Stdio};
    let dir = tempfile::tempdir().unwrap();
    let mut source = serde_json::json!({
        "names": ["app::main", "basic-cli::bridge", "basic-cli::native"],
        "sources": ["fn main() ~> Int { 1 / 0 }",
            "pub type Exports { pub field run: () ~> Int; } pub fn connect(app: () ~> Int) -> Exports { Exports { run: app } }",
            "pub fn argv() ~> List[Str];"],
        "imports": [{}, {}, {}],
        "entry": "app::main.main", "adapter": "basic-cli::bridge.connect", "host": "basic-cli::native"
    });
    for expected in ["missing_evidence", "unknown field"] {
        let mut child = Command::new(COMPILER)
            .current_dir(dir.path())
            .args(["link", "--host", "missing.rlib", "-o", "app"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(source.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(expected),
            "{out:?}"
        );
        assert!(!dir.path().join("app").exists());
        source["permissions"] = serde_json::json!({"read_argv": true});
    }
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
