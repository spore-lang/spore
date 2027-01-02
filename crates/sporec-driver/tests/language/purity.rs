use super::*;
use sporec_parser::parse;

#[test]
fn arrows_associate_right_and_keep_their_own_purity() {
    let alias = |ty: &str| {
        parse(&format!("static F = {ty};"))
            .unwrap()
            .items
            .remove(0)
            .body
            .unwrap()
    };
    assert_eq!(
        alias("Int -[p]-> Bool ~> Int"),
        alias("Int -[p]-> (Bool ~> Int)")
    );
    assert_ne!(alias("Int ~> Bool"), alias("Int -[Runtime]-> Bool"));
    assert_ne!(alias("Int ~> Bool -> Int"), alias("Int -> Bool ~> Int"));
    assert_eq!(
        alias(r"Int -[(p \/ q)]-> Int"),
        alias(r"Int -[p \/ q]-> Int")
    );
    for bad in [
        "fn x() - [A]-> Int { 0 }",
        "fn x() -[A] -> Int { 0 }",
        "fn x() -[]-> Int { 0 }",
        "fn x() -[p, q]-> Int { 0 }",
        "axiom fn x(n: Nat) -> Int decreases n;",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn retired_effect_syntax_does_not_reserve_effect_or_handle() {
    for source in [
        "fn x() -> Int uses [A] { 0 }",
        "effect Read { fn get() -> Int; }",
        "fn x() { handle 1 { let x => x } }",
    ] {
        reject(source, "parse-error");
    }
    assert_eq!(
        run("fn effect(handle:Int) -> Int {handle} fn main() -> Int { effect(8) }"),
        "8"
    );
}

#[test]
fn axiom_results_cannot_supply_runtime_calls() {
    check("axiom fn inspect(f: Int ~> Int) -> Int; axiom static id: [A: Type] -> A -> A;");
    for source in [
        "axiom static f: Int ~> Int;",
        "axiom fn f() -> (Int -> (Int ~> Int));",
        "type T { axiom static f: [p: Purity] -> Int -[p]-> Int; }",
        "fn f() { axiom static g: () ~> Int; 0 }",
        "static IO = Int ~> Int; axiom fn get() -> IO;",
    ] {
        parse(source).unwrap();
        reject(source, "E_AXIOM_PURITY");
    }
}

#[test]
fn symbolic_joins_reduce_at_formation_and_instantiation() {
    let p = check(
        r#"
        fn compose[p:Purity,q:Purity](f: Int -[p]-> Int,g:Int -[q]-> Int)
            -> (Int -[Pure \/ p \/ (q \/ p)]-> Int) { x => g(f(x)) }
        fn incr(n:Int) -> Int {n+1}
        fn io(n:Int) ~> Int {Ref.get(Ref.new(n))}
        fn a() {compose(incr,incr)(1)}
        fn b() {compose(incr,io)(1)}
        fn c() {compose[Runtime \/ Pure, Pure](incr,incr)(1)}
        fn d[p:Purity](f: () -[p]-> Int) -[p \/ Runtime]-> Int {f()}
    "#,
    );
    assert_eq!(p.signatures["a"].to_string(), "() -> Int");
    for name in ["b", "c"] {
        assert_eq!(p.signatures[name].to_string(), "() ~> Int");
    }
    assert!(p.signatures["d"].to_string().ends_with("~> Int"));
    reject(
        "fn x[p:Purity]() -[p]-> Int {0} fn y() {x()}",
        "ambiguous_argument",
    );
    reject(
        "fn x[p:Purity]() -[p]-> Int {0} fn y() {x[Int]()}",
        "invalid_purity",
    );
    reject("fn bad[T:Type]() -[T]-> Int {1}", "invalid_purity");
    reject("fn f[p:Purity]() -> p {0}", "unknown_type");
    reject("fn f(p:Purity) -> Int {0}", "invalid_purity");
    reject("fn f[erased p:Purity]() -> Int {0}", "invalid_purity");
}

#[test]
fn mutable_cells_alias_without_granting_ambient_reads() {
    let src = r#"
        type Counter {pub field advance: () ~> Int;}
        fn make(r:Ref[Int]) -> Counter {
            Counter {advance: () => {let n=Ref.get(r)+1; Ref.set(r,n); n}}
        }
        fn main() ~> Int {
            let r=Ref.new(10);
            let s=Ref.new(3);
            let f=make(r).advance;
            let g=make(r);
            f() * 100 + g.advance() + Ref.get(s)
        }"#;
    let p = check(src);
    for _ in 0..2 {
        assert_eq!(p.run().unwrap(), "1115");
    }
    reject("fn bad() -> Int {Ref.get(Ref.new(0))}", "purity_mismatch");
    reject("static bad = Ref.new(0);", "purity_mismatch");
    reject(
        "fn store(erased x:Int) ~> Ref[Int] {Ref.new(x)}",
        "erased_read",
    );
    reject(
        "fn store(r:Ref[Int],erased x:Int) ~> Unit {Ref.set(r,x)}",
        "erased_read",
    );
    reject(
        "type Loop {pub field next: Ref[Loop];}",
        "negative_recursion",
    );
    reject(
        "type C[A:Type] {pub field next: Ref[A];} type Loop {pub field field1: C[Loop];}",
        "negative_recursion",
    );
    reject(
        "type Item[key:Int]; fn read() ~> Int {0} fn bad(x:Item[read()]) -> Unit {()}",
        "effectful_index",
    );
}

#[test]
fn forwarding_preserves_arrows_and_ordinary_signatures_must_be_implemented() {
    for body in [
        "fn sample() ~> Int; fn sample() { 9 }",
        "fn sample() ~> Int {9} fn sample() ~> Int;",
    ] {
        let p = check(&format!("{body} fn main() ~> Int {{sample()}}"));
        assert!(p.warnings.is_empty());
        assert_eq!(p.signatures["sample"].to_string(), "() ~> Int");
        assert_eq!(p.run().unwrap(), "9");
    }
    reject(
        "fn x() -> Int; fn x() {Ref.get(Ref.new(0))}",
        "purity_mismatch",
    );
    reject("fn x() -> Int;", "missing_definition");
    reject(
        "fn x() -> Int; fn x() -> Bool {true}",
        "incompatible_signature",
    );
    reject(
        "pub fn x() -> Int; fn x() -> Int {1}",
        "incompatible_signature",
    );
    reject("primitive fn x() -> Int;", "unknown_primitive");
    reject(
        "module os {fn encode_utf8(text:Str) -> List[Int];}",
        "missing_definition",
    );
    reject("module task {pub fn run() ~> Int;}", "missing_definition");
}

#[test]
fn eta_conversion_requires_a_provably_pure_arrow() {
    check("fn eta(f: (Int, Int) -> Int) -> (((x: Int, y: Int) => f(x, y)) ~= f) { refl(f) }");
    reject(
        "fn swap(f: (Int, Int) -> Int) -> (((x: Int, y: Int) => f(y, x)) ~= f) { refl(f) }",
        "type_mismatch",
    );
    check("fn e(f:Int -> Int) -> (f ~= ((x:Int) => f(x))) {refl(f)}");
    reject(
        "fn e(f:Int ~> Int) -> (f ~= ((x:Int) => f(x))) {refl(f)}",
        "type_mismatch",
    );
    reject(
        "fn e[p:Purity](f:Int -[p]-> Int) -> (f ~= ((x:Int) => f(x))) {refl(f)}",
        "type_mismatch",
    );
}

#[test]
fn inferred_recursion_requires_runtime_unless_every_cycle_descends() {
    let p = check(
        r#"
        fn depth(n: Nat) {match n {Nat.Zero {} => 0,Nat.Succ {previous: let p} => depth(p)+1}}
        fn retry(stop: Bool) {if stop {0} else {retry(stop)}}
        fn spin() ~> Int {spin()}
        fn delayed() -> (() ~> Int) { () => spin() }
    "#,
    );
    assert_eq!(p.signatures["depth"].to_string(), "Nat -> Int");
    assert_eq!(p.signatures["retry"].to_string(), "Bool ~> Int");
    reject(
        "fn spin(n:Nat) ~> Int decreases n { spin(n) }",
        "invalid_decreases",
    );
    reject(
        "fn spin(n:Int) ~> Int decreases n { spin(n-1) }",
        "invalid_decreases",
    );
    let group = r#"
        fn left(a:Nat,b:Nat) -> Int {
            match a {Nat.Zero {} => 0,Nat.Succ {previous: let p} => right(b,p)}
        }
        fn right(a:Nat,b:Nat) -> Int { left(b,a) }
    "#;
    check(group);
    reject(&group.replace("left(b,a)", "left(a,a)"), "purity_mismatch");
    reject(
        &group.replace("right(b,p)", "{let p = a; right(b,p)}"),
        "purity_mismatch",
    );
}

#[test]
fn byte_arrays_are_pure_and_kan_eligible() {
    check(
        r#"
        import bytes;
        import numeric;
        fn identity(b: ByteArray) -> (b ~= b) { refl(b) }
        fn carrier(b: ByteArray) -> (b ~~ b) { Path.refl(b) }
        fn nested(xs: List[ByteArray]) -> (xs ~~ xs) { Path.refl(xs) }
        fn updated(b: ByteArray) -> Option[ByteArray] { ByteArray.set(b, 0, 255u8) }
        static reduced: Bool = match ByteArray.new(4) {
            Option.Some { value: let b } => match bytes.write_u32_le(b, 0, 0x04030201u32) {
                Option.Some { value: let next } => match bytes.read_u32_le(next, 0) {
                    Option.Some { value: 0x04030201u32 } => true,
                    _ => false,
                },
                _ => false,
            },
            _ => false,
        };
        static reduced_ok: reduced ~= true = refl(true);
        "#,
    );
    for (source, code) in [
        ("static bad = ByteArray {};", "invalid_constructor"),
        (
            "fn bad(b: ByteArray) -> Option[ByteArray] { ByteArray.write(b, 0, ByteArray.from_list([256u8])) }",
            "unsupported_literal",
        ),
        (
            "fn bad(r: Ref[ByteArray]) -> (r ~~ r) { Path.refl(r) }",
            "non_kan_carrier",
        ),
    ] {
        reject(source, code);
    }
}
