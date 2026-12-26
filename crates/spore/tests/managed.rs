#![cfg(unix)]

use std::{fs, path::Path, process::Command};

const COMPILER: &str = env!("CARGO_BIN_EXE_sporec");

#[test]
fn managed_code_agrees_with_the_evaluator_after_removing_the_input() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = r#"
        type Expr {
            cases {
                Literal { pub field n: Int; }
                Sub { pub field x: Expr; pub field y: Expr; }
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
            let n = List.induct[Int](_ => Int, 0, (c, _, rest) => c + 2 * rest, Str.scalars(text));
            (x, [f(x), x % -3], square.area, text == "a🤖中", n)
        }
    "#;
    compare(root, source);
}

#[test]
fn left_fold_preserves_captures_empty_input_and_record_state() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type State { pub field n: Int; }
        fn scan(base: Int, xs: List[Int]) -> Int {
            let fold = List.fold_left[Int, State];
            fold((s, x) => State { n: base * s.n + x }, State { n: 4 }, xs).n
        }
        fn main() -> (: Int, : Int, : Int) {
            (scan(10, []), scan(10, [3, 2, 1]), List.length[Int]([1, 2]))
        }
    "#,
    );
    assert_eq!(output, "(4, 4321, 2)\n");
}

#[test]
fn arrays_preserve_order_captures_bounds_and_strict_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn shift(n: Int) -> (Int -> Int) { x => x + n }
        fn tick(r: Ref[Int]) ~> Int { Ref.set(r, Ref.get(r) + 1); Ref.get(r) }
        fn main() ~> (: Int, : Int, : Int, : Int, : Int, : Int, : Int, : Int) {
            let r = Ref.new(0);
            let xs = Array.from_list[Int]([tick(r), tick(r)]);
            let fs = Array.from_list[Int -> Int]([shift(11), shift(20)]);
            let get = xs.get_or;
            (xs.length, get(0, tick(r)), get(1, 0), get(-1, 7),
             get(18446744073709551616, 8), get(2, 9), fs.get_or(1, shift(0))(22), Ref.get(r))
        }
        "#,
    );
    assert_eq!(output, "(2, 1, 2, 7, 8, 9, 42, 3)\n");
}

#[test]
fn global_functions_keep_calls_and_level_specializations_independent() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn fresh() ~> (() ~> Int) {
            let r = Ref.new(0);
            () => { Ref.set(r, Ref.get(r) + 1); Ref.get(r) }
        }
        fn@<i> level() -> Type@<i+1> { Type@<i> }
        fn main() ~> (: Int, : Int, : Int, : Type@<1>, : Type@<3>) {
            let a = fresh();
            let b = fresh();
            (a(), a(), b(), level@<0>(), level@<2>())
        }
        "#,
    );
    assert_eq!(output, "(1, 2, 1, Type@<0>, Type@<2>)\n");
}

#[test]
fn induction_preserves_predecessors_lazy_subtrees_and_path_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn parts(i: Int) -> Nat { Int.induct(_ => Nat, n => n, n => n, i) }
        fn pred(n: Nat) -> Nat {
            match n { Nat.Zero {} => n, Nat.Succ { previous: let k } => k }
        }
        fn Args(b: Bool) -> Type { when (b) }
        static Tree = WellFoundedTree[Bool, Args];
        static leaf: Tree = WellFoundedTree[Bool, Args].Node { label: false, children: e => match e {} };
        static root: Tree = WellFoundedTree[Bool, Args].Node { label: true, children: _ => leaf };
        fn size(b: Bool, children: Args(b) -> Tree, step: Args(b) -> Int) -> Int {
            if b { 1 + step(()) } else { 1 }
        }
        fn main() -> (: Nat, : Int, : Int, : Int, : Int, : Int, : Int) {
            let n = parts(-18446744073709551618);
            let digits = Nat.induct(_ => Int, 7, (k, v) => 10 * v + Int.of_nat(k), parts(3));
            let p = Path.transport_refl[Int, 0](_ => Int, digits);
            let q = Path.induct_refl[Int, 0]([x] => _ => Int, 9);
            let height = WellFoundedTree.induct[Bool, Args](_ => Int, size, root);
            (pred(parts(-3)), Int.neg_succ(pred(n)), Int.of_nat(n * parts(2)),
             p@0, q@1, height, Id.to_path(refl(digits))@1)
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
    let output = compare(
        dir.path(),
        r#"
        type Box[A: Type] { pub field items: List[A]; }
        fn boxed[erased A: Type](x: A) -> Box[A] { Box[A] { items: [x] } }
        type@<u> M;
        fn@<u> marker() -> M@<u> { M@<u> {} }
        type Pack { cases { Make[A: Type@<0>] { pub field item: List[A]; } } }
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
    let output = compare(
        dir.path(),
        r#"
        type Token[n: Int];
        type Some { cases { Pack[n: Int] { pub field token: Token[n]; } } }
        fn index[n: Int](t: Token[n]) -> Int { n }
        fn read(v: Some) -> Int { match v { Some.Pack { token: let t } => index(t) } }
        static item = Some.Pack[7] { token: Token[7] {} };
        type Nest[A: Type] { cases { End; More { pub field inner: Nest[List[A]]; } } }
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
    compare(
        dir.path(),
        include_str!("../../sporec-driver/tests/language/structural-map.sp"),
    );
}

#[test]
fn empty_matches_do_not_read_erased_branch_proofs() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn absurd(erased e: Empty) -> Int { match e {} }
        fn main() -> Int {
            if h: false { let e: Empty = _; match e {} }
            else { if h: 2 < 2 { absurd(h) } else { 7 } }
        }
        "#,
    );
    assert_eq!(output, "7\n");
}

#[test]
fn native_guards_keep_observations_but_discard_failed_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn read(log: Ref[Int], n: Int) ~> Int {
            Ref.set(log, Ref.get(log) * 10 + n);
            n
        }
        fn main() ~> (: Int, : Int, : Int) {
            let log = Ref.new(0);
            let x = match read(log, 1) {
                0 when read(log, 9) > 0 => 0,
                let n when (let k = read(log, 2), n < 1, read(log, 8) > 0) => k,
                let n when (let k = read(log, 3), n > 0) => n + k,
                _ => 0
            };
            let y = match (read(log, 4), read(log, 5)) {
                (0, _) => 0,
                _ when read(log, 6) > 0 => 1,
                _ => 2
            };
            (x, y, Ref.get(log))
        }
        "#,
    );
    assert_eq!(output, "(4, 1, 1283456)\n");
}

#[test]
fn native_driver_releases_before_continuing_and_builds_the_whole_product_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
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
        "(12345, 6, List[Int].Item { value: 6, rest: List[Int].Item { value: 5, rest: List[Int].Empty {} } }, 123)\n"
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
        .env_clear()
        .env("PATH", "")
        .args(["build", "--managed", "input.sp", "-o", "app"])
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
fn concurrent_checkouts_share_one_link_but_not_the_executable_or_checks() {
    use std::process::Stdio;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let build = |tree: &str, source| {
        let work = root.join(tree);
        fs::create_dir(&work).unwrap();
        fs::write(work.join("main.sp"), source).unwrap();
        Command::new(COMPILER)
            .current_dir(work)
            .env("PATH", "")
            .env("SPORE_NATIVE_CACHE_REPORT", "1")
            .env("SPORE_NATIVE_CACHE", root.join("cache"))
            .env("SPORE_NATIVE_CACHE_MODE", "read-write")
            .env_remove("SPORE_NATIVE_CACHE_BYTES")
            .args(["build", "--managed", "main.sp", "-o", "app"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let source = "static main = 18446744073709551616;";
    let mut misses = 0;
    for child in [build("a", source), build("b", source)] {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        misses += usize::from(String::from_utf8_lossy(&out.stderr).contains("miss managed"));
    }
    assert_eq!(misses, 1);
    let a = root.join("a/app");
    let b = root.join("b/app");
    assert_eq!(
        fs::metadata(&a).unwrap().permissions(),
        fs::metadata(&b).unwrap().permissions()
    );
    fs::write(a, "edited").unwrap();
    let out = build("c", source).wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("hit managed"));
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
    let changed = build("changed", "static main = 42;")
        .wait_with_output()
        .unwrap();
    assert!(
        changed.status.success()
            && String::from_utf8_lossy(&changed.stderr).contains("miss managed")
    );
    assert_eq!(
        Command::new(root.join("changed/app"))
            .output()
            .unwrap()
            .stdout,
        b"42\n"
    );
}

#[test]
fn managed_build_requires_a_valid_entry_and_proofs() {
    let dir = tempfile::tempdir().unwrap();
    for (source, reason) in [
        (
            "fn main(x: Int) -> Int { x }",
            "entry must take no arguments",
        ),
        (
            "fn@<u> main() -> Type@<u+1> { Type@<u> }",
            "level arguments",
        ),
        ("static main = 1 / 0;", "missing_evidence"),
        (
            "axiom static n: Nat; static main = Int.of_nat(n);",
            "runtime axiom",
        ),
        (
            r#"
            axiom static n: Int;
            fn spin(x: Int) ~> Empty { Ref.new(x); spin(x) }
            fn main() ~> Int { match spin(n) {} }
            "#,
            "runtime axiom",
        ),
    ] {
        fs::write(dir.path().join("input.sp"), source).unwrap();
        let out = Command::new(COMPILER)
            .current_dir(dir.path())
            .args(["build", "--managed", "input.sp", "-o", "app"])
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

#[test]
fn float_operations_preserve_encodings_and_canonicalize_numerical_nans() {
    for (width, fraction) in [(32, 23), (64, 52)] {
        let sign = 1u64 << (width - 1);
        let infinity = sign - (1 << fraction);
        let nan = infinity + (1 << (fraction - 1));
        let payload = infinity + 1;
        let source = format!(
            r#"
            static bits = F{width}.bits;
            static zero = F{width}.from_int(0);
            static neg_zero = F{width}.negate(zero);
            static one = F{width}.from_int(1);
            static inf = F{width}.divide(one, zero);
            static snan = F{width}.from_bits({payload});
            static sum = F{width}.add(one, one);
            static square = F{width}.multiply(sum, sum);
            static main = (
                (bits(snan), bits(F{width}.negate(snan)), bits(F{width}.from_bits(-1))),
                (bits(F{width}.add(snan, one)), bits(F{width}.subtract(inf, inf)),
                 bits(F{width}.sqrt(F{width}.negate(one))), bits(F{width}.next_up(snan))),
                (bits(inf), bits(F{width}.next_down(inf)), bits(F{width}.divide(one, neg_zero))),
                (bits(F{width}.next_up(neg_zero)), bits(F{width}.next_down(zero)),
                 bits(F{width}.sqrt(neg_zero)), F{width}.same(neg_zero, zero)),
                (F{width}.is_finite(inf), F{width}.is_finite(one), F{width}.same(snan, snan),
                 F{width}.lt(zero, snan), F{width}.le(snan, inf)),
                F{width}.same(F{width}.subtract(F{width}.sqrt(square), one), one)
            );
        "#
        );
        let output = compare(tempfile::tempdir().unwrap().path(), &source);
        assert_eq!(
            output,
            format!(
                "(({payload}, {}, {}), ({nan}, {nan}, {nan}, {nan}), ({infinity}, {}, {}), (1, {}, {sign}, true), (false, true, false, false, false), true)\n",
                sign | payload,
                sign | (sign - 1),
                infinity - 1,
                sign | infinity,
                sign | 1
            )
        );
    }
}

#[test]
fn float_conversions_round_large_integers_directly_to_the_target_width() {
    // One integer past the first midpoint and one before the second.
    // Both offsets disappear when the integer first rounds to binary64.
    let above = (1u128 << 100) + (1u128 << 76) + 1;
    let below = (1u128 << 100) + (3u128 << 76) - 1;
    let huge = "1".to_owned() + &"0".repeat(400);
    let source = format!(
        r#"
        fn direct(x: Int) -> Int {{ F32.bits(F32.from_int(x)) }}
        fn twice(x: Int) -> Int {{ F32.bits(F32.from_f64(F64.from_int(x))) }}
        static main = (
            (direct({above}), direct(-{above}), direct({below}), direct(-{below})),
            (twice({above}), twice({below})),
            (F64.bits(F64.from_int(9007199254740993)), F64.bits(F64.from_int(9007199254740995))),
            (direct({huge}), F64.bits(F64.from_int(-{huge}))),
            (F32.bits(F32.from_f64(F64.from_bits(-1))), F64.bits(F64.from_f32(F32.from_bits(-1))))
        );
    "#
    );
    let output = compare(tempfile::tempdir().unwrap().path(), &source);
    let base = (127u32 + 100) << 23;
    let next = base + 1;
    let negative = next | (1 << 31);
    let wide = (1023u64 + 53) << 52;
    assert_eq!(
        output,
        format!(
            "(({next}, {negative}, {next}, {negative}), ({base}, {}), ({wide}, {}), ({}, {}), ({}, {}))\n",
            base + 2,
            wide + 2,
            f32::INFINITY.to_bits(),
            f64::NEG_INFINITY.to_bits(),
            0x7fc0_0000u32,
            0x7ff8_0000_0000_0000u64
        )
    );
}
