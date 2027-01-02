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
fn byte_buffers_are_opaque_and_may_only_be_accessed_at_runtime() {
    check(
        r#"
        fn identity(b: ByteBuffer) -> (b ~= b) { refl(b) }
        fn delayed(b: ByteBuffer) -> (() ~> Bool) { () => ByteBuffer.write(b, 0, [255u8]) }
        "#,
    );
    for (source, code) in [
        ("static bad = ByteBuffer.new(4);", "purity_mismatch"),
        ("static bad = ByteBuffer {};", "invalid_constructor"),
        (
            "fn bad(b: ByteBuffer) -> Int { ByteBuffer.length(b) }",
            "purity_mismatch",
        ),
        (
            "fn bad(b: ByteBuffer) -> Type { ByteBuffer.length(b) ~= 0 }",
            "effectful_index",
        ),
        (
            "fn bad(b: ByteBuffer) ~> Bool { ByteBuffer.write(b, 0, [256u8]) }",
            "unsupported_literal",
        ),
        (
            "fn bad(b: ByteBuffer) -> (b ~~ b) { Path.refl(b) }",
            "non_kan_carrier",
        ),
        (
            "fn bad(xs: List[ByteBuffer]) -> (xs ~~ xs) { Path.refl(xs) }",
            "non_kan_carrier",
        ),
    ] {
        reject(source, code);
    }
}

#[test]
fn ref_requires_acyclic_element_types() {
    check(
        r#"
        import task;
        fn Reply(code: Int) -> Type { Int }
        type Witnessed {
            pub field n: Int;
            pub erased field proof: (x: Int) -> (x ~= x);
        }
        type Doc {
            pub field words: List[Str];
        }
        type Group[A: Type] {
            pub field items: List[A];
        }
        type Rose {
            pub field children: List[Rose];
            pub field tags: List[Str];
        }
        fn accepted(
            a: Ref[Int],
            b: Ref[List[Byte]],
            c: Ref[ByteBuffer],
            d: Ref[HostHandle],
            e: Ref[Option[Int]],
            f: Ref[Type@<0>],
            g: Ref[Witnessed],
            h: Ref[List[task.Ticket[Int, Reply]]],
            i: Ref[List[Doc]],
            j: Ref[List[Group[Int]]],
            k: Ref[List[Rose]],
        ) -> Unit {
            ()
        }
        fn predicate_ref(b: Bool, r: Ref[when (b)]) ~> when (b) {
            match Ref.get(r) { let h => h }
        }
        fn round_trip() ~> Int {
            let cell = Ref.new[Option[Int]](Option[Int].None {});
            Ref.set(cell, Option[Int].Some { value: 42 });
            match Ref.get(cell) {
                Option.None {} => 0,
                Option.Some { value: let n } => n,
            }
        }
        "#,
    );
    for source in [
        "fn bad() ~> Ref[Int -> Int] { Ref.new(x => x) }",
        "fn bad() ~> Unit { Ref.new((x: Int) => x); () }",
        "fn bad(r: Ref[Int ~> Int]) -> Unit { () }",
        "fn bad(r: Ref[Ref[Int]]) -> Unit { () }",
        "fn bad() ~> Ref[Array[Int]] { Ref.new(Array.from_list[Int]([1])) }",
        "type Wrapper { pub field f: Int -> Int; } fn bad(r: Ref[Wrapper]) -> Unit { () }",
        "fn bad() ~> Ref[Option[Int -> Int]] { Ref.new[Option[Int -> Int]](Option[Int -> Int].None {}) }",
        "fn bad(r: Ref[0 ~~ 0]) -> Unit { () }",
        "type Hide { cases { Pack[A: Type] { pub field v: A; } } } fn bad(r: Ref[Hide]) -> Unit { () }",
        "fn wrap[A: Type](x: A) ~> Ref[A] { Ref.new(x) } fn bad() ~> Ref[Int -> Int] { wrap(x => x) }",
        "fn bad[p: Purity](r: Ref[Int -[p]-> Int]) -> Unit { () }",
        "type Group[A: Type] { pub field items: List[A]; } fn bad(r: Ref[List[Group[Ref[Int]]]]) -> Unit { () }",
        "type Nest[A: Type] { cases { End; More { pub field next: Nest[List[A]]; } } } fn bad(r: Ref[Nest[Int]]) -> Unit { () }",
        "fn bad(r: Ref[(T: Type@<0>, : T)]) -> Unit { () }",
        "fn bad(r: Ref[(f: Bool -> Type@<0>, : f(true))]) -> Unit { () }",
        "fn ok[T: Type](r: Ref[T]) -> Unit { () } fn use_ok(r: Ref[Int]) -> Unit { ok[Int](r) } fn bad(r: Ref[(T: Type@<0>, : T)]) -> Unit { () }",
        "fn bad(r: Ref[[A: Type@<0>] -> A -> Int]) -> Unit { () }",
        "fn bad(r: Ref[@i -> Int]) -> Unit { () }",
    ] {
        reject(source, "non_acyclic_ref");
    }

    let loop_prog = check(
        r#"
        fn sum(n: Int, acc: Int) ~> Int {
            if n <= 0 {
                acc
            } else {
                let cell = Ref.new(n);
                Ref.set(cell, Ref.get(cell) + acc);
                sum(n - 1, Ref.get(cell))
            }
        }
        fn main() ~> Int { sum(20, 0) }
        "#,
    );
    assert_eq!(loop_prog.run().unwrap(), "210");
}
