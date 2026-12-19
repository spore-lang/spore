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
    compare(root, source);
}

#[test]
fn induction_preserves_predecessors_lazy_subtrees_and_path_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    sdk(dir.path());
    let output = compare(
        dir.path(),
        r#"
        fn parts(i: Int) -> Nat { Int.inductor(_ => Nat, n => n, n => n, i) }
        fn pred(n: Nat) -> Nat {
            match n { Nat.Zero {} => n, Nat.Succ { previous: let k } => k }
        }
        fn Args(b: Bool) -> Type { when (b) }
        static Tree = W[Bool, Args];
        static leaf: Tree = W[Bool, Args].Sup { label: false, children: e => match e {} };
        static root: Tree = W[Bool, Args].Sup { label: true, children: _ => leaf };
        fn size(b: Bool, children: Args(b) -> Tree, step: Args(b) -> Int) -> Int {
            if b { 1 + step(()) } else { 1 }
        }
        fn main() -> (: Nat, : Int, : Int, : Int, : Int, : Int, : Int) {
            let n = parts(-18446744073709551618);
            let digits = Nat.inductor(_ => Int, 7, (k, v) => 10 * v + Int.of_nat(k), parts(3));
            let p = path_transport_refl[Int, 0](_ => Int, digits);
            let q = Path.inductor_refl[Int, 0]([x] => _ => Int, 9);
            let height = W.inductor[Bool, Args](_ => Int, size, root);
            (pred(parts(-3)), Int.neg_succ(pred(n)), Int.of_nat(n * parts(2)),
             p@0, q@1, height, id_to_path(refl(digits))@1)
        }
        "#,
    );
    assert_eq!(
        output,
        "(Nat.Succ { previous: Nat.Zero {} }, -18446744073709551617, 36893488147419103234, 7012, 9, 2, 7012)\n"
    );
}

#[test]
fn erased_constructors_use_the_result_type_without_replaying_initializers() {
    let dir = tempfile::tempdir().unwrap();
    sdk(dir.path());
    let output = compare(
        dir.path(),
        r#"
        type Box[A: Type] { pub field items: List[A]; }
        fn boxed[erased A: Type](x: A) -> Box[A] { Box[A] { items: [x] } }
        type@<u> M;
        fn@<u> marker() -> M@<u> { M@<u> {} }
        type Pack { cases { case Make[A: Type@<0>] { pub field item: List[A]; } } }
        fn nil[erased A: Type]() -> List[A] { [] }
        fn@<u> make() -> Pack { Pack.Make[M@<u>] { item: nil() } }
        fn main() ~> (: Box[Int], : Box[Bool], : Type@<4>, : Type@<2>, : M@<2>, : Int, : Pack, : Type@<0>) {
            let r = Ref.new(0);
            let@<u> b = { Ref.set(r, Ref.get(r) + 1); Type@<u> };
            let@<v> later = () => M@<v+1>;
            (boxed(8), boxed(true), b@<3>, b@<1>, marker@<2>(), Ref.get(r), make@<2>(), later@<5>())
        }
        "#,
    );
    assert_eq!(
        output,
        concat!(
            "(Box[Int] { items: List[Int].Item { value: 8, rest: List[Int].Empty {} } }, ",
            "Box[Bool] { items: List[Bool].Item { value: true, rest: List[Bool].Empty {} } }, ",
            "Type@<3>, Type@<1>, M@<2> {}, 1, Pack.Make[M@<2>] { item: List[M@<2>].Empty {} }, M@<6>)\n"
        )
    );
}

#[test]
fn opened_indices_remain_computable_but_are_not_extra_fields() {
    let dir = tempfile::tempdir().unwrap();
    sdk(dir.path());
    let output = compare(
        dir.path(),
        r#"
        type Token[n: Int];
        type Some { cases { case Pack[n: Int] { pub field token: Token[n]; } } }
        fn index[n: Int](t: Token[n]) -> Int { n }
        fn read(v: Some) -> Int { match v { Some.Pack { token: let t } => index(t) } }
        static item = Some.Pack[7] { token: Token[7] {} };
        type Nest[A: Type] { cases { case End; case More { pub field inner: Nest[List[A]]; } } }
        fn wrap[erased A: Type](x: Nest[List[A]]) -> Nest[A] { Nest[A].More { inner: x } }
        static main = (read(item), item, wrap[Int](wrap[List[Int]](Nest[List[List[Int]]].End {})));
        "#,
    );
    assert_eq!(
        output,
        "(7, Some.Pack[7] { token: Token[7] {} }, Nest[Int].More { inner: Nest[List[Int]].More { inner: Nest[List[List[Int]]].End {} } })\n"
    );
}

#[test]
fn recursive_views_erase_only_the_forgotten_field() {
    let dir = tempfile::tempdir().unwrap();
    sdk(dir.path());
    compare(dir.path(), include_str!("language/structural-map.sp"));
}

#[test]
fn native_driver_releases_before_continuing_and_matches_product_prefixes_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    sdk(root);
    fs::write(
        root.join("driver.sp"),
        include_str!("../../../examples/driver.sp"),
    )
    .unwrap();
    let output = compare(
        root,
        r#"
        import driver;
        import task;
        fn probe(log: Ref[Int], n: Int) ~> Bool {
            Ref.set(log, Ref.get(log) * 10 + n);
            n > 1
        }
        fn main() ~> (: Int, : Int, : List[Int], : Int) {
            let log = Ref.new(0);
            let host = driver.sequential(log);
            let action = task.Task.with_resource[Int,driver.Reply,Int](
                1, _ => driver.issue(2), _ => task.Cleanup.request[Int,driver.Reply](3)
            );
            let total = task.run(host,task { let x = await action; x + await driver.issue(4) });
            let ordered = task.run(host,task.Task.all[Int,driver.Reply,Int]([
                task.Task.done[Int,driver.Reply,Int](total), driver.issue(5)
            ]));
            let trace = Ref.new(0);
            match (probe(trace,1), (probe(trace,2),probe(trace,3))) {
                (Bool.True {}, _) => (),
                (Bool.False {}, (Bool.False {}, _)) => (),
                _ => (),
            };
            (Ref.get(log), total, ordered, Ref.get(trace))
        }
    "#,
    );
    assert_eq!(
        output,
        "(12345, 6, List[Int].Item { value: 6, rest: List[Int].Item { value: 5, rest: List[Int].Empty {} } }, 12)\n"
    );
}

fn compare(root: &Path, source: &str) -> String {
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
    for path in fs::read_dir(root).unwrap() {
        let path = path.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "sp") {
            fs::remove_file(path).unwrap();
        }
    }
    let result = Command::new(root.join("app"))
        .current_dir(root)
        .env_clear()
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, reference.stdout);
    assert!(result.stderr.is_empty());
    String::from_utf8(result.stdout).unwrap()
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
fn concurrent_checkouts_share_one_link_but_not_the_executable_or_checks() {
    use std::{env, os::unix::fs::PermissionsExt, process::Stdio};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    sdk(root);
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    let wrapper = bin.join("rustc");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
PATH=${PATH#*:}
if [ "$1" != -vV ]; then echo compile >> "$LINKS"; fi
exec rustc "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let links = root.join("links");
    let path = env::var_os("PATH").unwrap();
    let path = env::join_paths([bin].into_iter().chain(env::split_paths(&path))).unwrap();
    let build = |tree: &str, source| {
        let work = root.join(tree);
        fs::create_dir(&work).unwrap();
        fs::write(work.join("main.sp"), source).unwrap();
        Command::new(COMPILER)
            .current_dir(work)
            .env("PATH", &path)
            .env("LINKS", &links)
            .env("SPORE_NATIVE_CACHE", root.join("cache"))
            .env("SPORE_NATIVE_CACHE_MODE", "read-write")
            .env_remove("SPORE_NATIVE_CACHE_BYTES")
            .args([
                "build",
                "--managed",
                "--runtime",
                "../release",
                "main.sp",
                "-o",
                "app",
            ])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let source = "static main = 18446744073709551616;";
    for child in [build("a", source), build("b", source)] {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let a = root.join("a/app");
    let b = root.join("b/app");
    assert_eq!(
        fs::metadata(&a).unwrap().permissions(),
        fs::metadata(&b).unwrap().permissions()
    );
    fs::write(a, "edited").unwrap();
    let out = build("c", source).wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fs::read_to_string(&links).unwrap(), "compile\n");
    for path in [b, root.join("c/app")] {
        let out = Command::new(path).env_clear().output().unwrap();
        assert_eq!(out.stdout, b"18446744073709551616\n");
    }
    let bad = build(
        "bad",
        "fn broken() -> Int { 1 / 0 } static main = 18446744073709551616;",
    )
    .wait_with_output()
    .unwrap();
    assert!(!bad.status.success() && !root.join("bad/app").exists());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("missing_evidence"));
    let runtime = root.join("release/libspore_rt.rlib");
    fs::rename(&runtime, root.join("old.rlib")).unwrap();
    fs::write(runtime, "invalid SDK").unwrap();
    let stale = build("stale", source).wait_with_output().unwrap();
    assert!(!stale.status.success() && !root.join("stale/app").exists());
    assert_eq!(fs::read_to_string(links).unwrap().lines().count(), 2);
}

#[test]
fn managed_build_requires_a_valid_entry_and_an_explicit_runtime() {
    let dir = tempfile::tempdir().unwrap();
    for (source, reason) in [
        ("fn main(x: Int) -> Int { x }", "without arguments"),
        (
            "fn@<u> main() -> Type@<u+1> { Type@<u> }",
            "level arguments",
        ),
        ("static main = 1 / 0;", "missing_evidence"),
        (
            "axiom static n: Nat; static main = Int.of_nat(n);",
            "runtime axiom",
        ),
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
