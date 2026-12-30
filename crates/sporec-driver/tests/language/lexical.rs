use super::*;

#[test]
fn formatting_preserves_operator_and_block_string_values() {
    for source in [
        "static\u{a0}main = - -1;",
        "fn main() -> Str {\n\"\"\"\r\nabc  \r\n  \r\n\"\"\"\n}",
    ] {
        let formatted = sporec_parser::format(source).unwrap();
        assert_eq!(run(&formatted), run(source));
        assert_eq!(sporec_parser::format(&formatted).unwrap(), formatted);
    }
}

#[test]
fn statement_only_blocks_require_a_statement_and_return_unit() {
    reject("fn f() {}", "parse-error");
    reject("fn f() { let n = 1 }", "parse-error");
    assert_eq!(
        check("fn f() { let n = 1; }").signatures["f"].to_string(),
        "() -> Unit"
    );
}

#[test]
fn branch_names_belong_to_their_immediate_owner() {
    check("type T { cases { A { cases { B; } } B; } } static leaf: T = T.A.B {};");
    reject("type T { cases { A; A; } }", "duplicate_name");
    reject("type T { cases { A; } type A; }", "duplicate_name");
    reject("type T { cases { A; } cases { B; } }", "invalid_cases");
}

#[test]
fn branch_bindings_do_not_leak_into_siblings_or_later_captures() {
    assert_eq!(
        run(r#"
            fn choose(flag: Bool, x: Int) -> Int {
                let offset = if x: flag { let _ = x; 1 } else { let _ = x; 2 };
                fn read() -> Int { x }
                read() + offset
            }
            static main = choose(true, 3) + choose(false, 4);
            "#,),
        "10"
    );
    reject(
        "fn leak(flag: Bool, x: Int) -> Bool { if flag { let x = true; x } else { x } }",
        "type_mismatch",
    );
}

#[test]
fn local_declarations_share_header_formation_recursion_and_static_reduction() {
    let files = check(
        r#"
        fn total(n: Int) -> Int {
            let offset = 2 * n;
            fn id[A: Type](x: A) -> A;
            fn id[A: Type](x: A) -> A { x }
            fn sum(xs: List[Int]) -> Int {
                match xs {
                    List.Empty {} => offset,
                    List.Item {value: let v, rest: let t} => id(v) + sum(t)
                }
            }
            sum([1, 2, 3])
        }
        fn four(n: Int) -> Int { let k=n+1; fn get() -> Int { k } get() }
        static test: four(3) ~= 4 = Id.refl(4);
        static main=total(4);
    "#,
    );
    assert_eq!(files.run().unwrap(), "14");
    assert!(files.signatures.keys().all(|s| !s.contains("block")));
    reject(
        "fn test(n: Int) -> Int { fn a() -> Int { b() } fn b() -> Int { a() } n }",
        "purity_mismatch",
    );
    reject(
        "static main={ fn id[A: Type](x: A) -> A; id(1) };",
        "missing_definition",
    );
    reject("static main={ 1: Bool; 3 };", "parse-error");
    reject("1: Bool;", "type_mismatch");
}

#[test]
fn closures_use_the_definition_scope_including_nested_receivers() {
    assert_eq!(
        run(r#"
        fn f(x: Int) -> () -> Int {
            let k=x+1;
            fn read() -> Int { k }
            let k=20;
            fn wrap() -> Int { read()+k }
            wrap
        }
        static main=f(4)();
    "#),
        "25"
    );
    assert_eq!(
        run(r#"
        module Inner {
            pub type Box {
                pub field x: Int;
                pub method get(n: Int) -> Int {
                    fn apply(k: Int) -> Int { x + k + n }
                    apply(3)
                }
            }
        }
        static main=Inner.Box { x: 4 }.get(6);
    "#),
        "13"
    );
    assert_eq!(
        run("fn f(n:Int)->Int{let r=n+1;let x=read();fn read()->Int{r} x}static main=f(4);"),
        "5"
    );
    reject(
        "fn f(x:Int)->Int{fn a()->Int{b()} let y=x; fn b()->Int{y} a()}",
        "uninitialized_capture",
    );
    reject(
        "fn f(erased n:Int)->Int{fn leak()->Int{n}leak()}",
        "erased_read",
    );
}

#[test]
fn forward_calls_distinguish_shadowed_lets_across_declarations() {
    assert_eq!(
        run(r#"
        fn previous(x: Int) -> Int { let y = x + 100; y }
        fn f(x: Int) -> Int {
            let y = x;
            fn early() -> Int { late() }
            fn late() -> Int { y }
            let y = x + 1;
            early() + y
        }
        static main = f(3);
    "#),
        "7"
    );
    reject(
        r#"
        fn previous(x: Int) -> Int { let y = x + 100; y }
        fn f(x: Int) -> Int {
            let y = x;
            fn early() -> Int { late() }
            let y = x + 1;
            fn late() -> Int { y }
            early()
        }
    "#,
        "uninitialized_capture",
    );
}

#[test]
fn type_members_need_a_qualifier_even_without_a_receiver() {
    for item in [
        "fn f() -> Int { n }",
        "field x: Int = n;",
        "static copy = n;",
        "fn f() -> Int { fn local() -> Int { n } local() }",
    ] {
        reject(
            &format!("type T {{ static n = 2; {item} }}"),
            "unknown_value",
        );
    }
    reject(
        "type T { overload flip { Int.negate; } fn f() -> Int { flip(1) } }",
        "unknown_value",
    );
    assert_eq!(
        run("static n = 1; type T {
        static n = 2;
        pub fn read() -> Int { n * 10 + T.n }
    } static main = T.read();"),
        "12"
    );
}

#[test]
fn parameters_and_local_binders_cannot_hide_their_type() {
    for item in [
        "method f(T: Int) -> Int { T }",
        "fn f[T: Type](x: T) -> T { x }",
        "as fn: Int -> Int = T => T;",
        "method f() { if T: true { 1 } else { 0 } }",
        "method f() { match 1 { let T => T } }",
        "method f() { fn T() { 1 } T() }",
        "method f() { fn local() { let T = 1; T } local() }",
    ] {
        reject(&format!("type T {{ {item} }}"), "receiver_shadow");
    }
    reject(
        "type Box { cases { A { fn f(A: Int) { A } } } }",
        "receiver_shadow",
    );
    check("type T; type U { fn f(T: Int) { T } } fn g(T: Int) { T }");
    check(
        r#"
        type Outer {
            type Inner[Outer: Type] { pub field x: Outer; }
            type Higher[f: (Outer: Int) -> Int];
            type Plain { pub fn f(Outer: Int) -> Int { Outer } }
            cases {
                Branch[Outer: Type] { pub field x: Outer; }
            }
        }
    "#,
    );
    for bad in [
        "type Outer { type Inner[Inner: Type]; }",
        "type Outer { type Inner[f: (Inner: Int) -> Int]; }",
        "type Outer { cases { Branch[Branch: Type]; } }",
        "type Outer { fn f(Outer: Int) -> Int { Outer } }",
        "type Outer { type Inner { fn f(Inner: Int) -> Int { Inner } } }",
    ] {
        reject(bad, "receiver_shadow");
    }
}

#[test]
fn local_names_do_not_leak_and_unused_declarations_still_check() {
    assert_eq!(
        run(r#"
        type Read {pub field get: () -> Int;}
        fn f(n:Int) -> Int {
            let reader = Read {get: () => n};
            reader.get()
        }
        static main = f(5);
    "#),
        "5"
    );
    reject(
        "fn f(n:Int)->Int{fn plus(x:Int)->Int{x+n} plus(2)}static main=plus(5);",
        "unknown_value",
    );
    reject(
        "static main={fn unused()->Int{missing} 1};",
        "unknown_value",
    );
    reject(
        "static main={primitive fn hidden(x:Int)->Int;1};",
        "parse-error",
    );
    assert_eq!(
        run("fn f(n:Int)->Int{axiom static x:Int; n}static main=f(4);"),
        "4"
    );
    assert!(
        check("fn f(n:Int)->Int{axiom static x:Int; x}static main=f(4);")
            .run()
            .unwrap_err()
            .contains("runtime axiom")
    );
}

#[test]
fn a_cross_file_diagnostic_stays_at_the_origin_of_the_contract_or_body() {
    let client = "import service; static main = service.read();";
    let main = ("main.sp", client);
    let body = ("service.sp", "pub fn read() -> Int { 不存在 }");
    let header = (
        "service.sp",
        "pub fn read() -> Missing; pub fn read() { 1 }",
    );
    for (files, bad, mark) in [
        (vec![main, body], 1, "不存在"),
        (vec![body, main], 0, "不存在"),
        (vec![main, header], 1, "Missing"),
        (vec![header, main], 0, "Missing"),
    ] {
        let sources = files
            .iter()
            .map(|(name, s)| source_file(*name, *s))
            .collect();
        let Err(CheckFailure::Diagnostics { diagnostics, .. }) =
            CheckedFiles::from_sources(sources)
        else {
            panic!("missing diagnostic for {files:?}")
        };
        let span = diagnostics[0].primary_span.as_ref().unwrap();
        assert_eq!(span.file, files[bad].0);
        assert_eq!(&files[bad].1[span.byte_range().unwrap()], mark);
    }
}

#[test]
fn completing_a_signature_preserves_the_whole_dependent_arrow() {
    for definition in [
        "static id: Int -> Int; fn id(value:Int) {value}",
        "fn id(n:Int)->Int; static id = value => value;",
        "fn id[A:Type](x:A)->A; fn id[B:Type](y:B) {y}",
        "fn@<u> id[A:Type@<u>](x:A)->A; fn@<v> id[B:Type@<v>](y:B) {y}",
        "static id: [A:Type] -> A -> A; fn id[T:Type](x:T) {x}",
    ] {
        assert_eq!(run(&format!("{definition} static main = id(25);")), "25");
    }
    reject("fn f(x:Int) -> Int; static f = 3;", "type_mismatch");
    for source in [
        "fn f(x:Int)->Int; fn f(y:Bool)->Int{3}",
        "fn f(x:Int) ~> Int; fn f(y:Int) -> Int {y}",
        "static f:Int -> Bool; fn f(y:Int) -> Int {y}",
        "fn f(erased input: Int) -> Int; fn f(input:Int){input}",
        "fn f(x:Int) -> Int; pub fn f(x:Int) -> Int {x}",
        "fn f[A:Type](x:A)->A; fn f(x:Int)->Int{x}",
    ] {
        reject(source, "incompatible_signature");
    }
}

#[test]
fn a_local_signature_has_no_value_until_its_own_block_completes_it() {
    assert_eq!(
        run(r#"
        static main = {
            let n: Int;
            let offset = {let n=3; n};
            let n=9;
            let increment: Int -> Int;
            let increment=x => x+1;
            increment(offset+n)
        };
    "#),
        "13"
    );
    assert_eq!(
        run(r#"
        static main = {
            let@<u> id: [A:Type@<u>] -> A -> A;
            let@<v> id = [B:Type@<v>] => (x:B) => x;
            id@<0>(19)
        };
    "#),
        "19"
    );
    reject(
        "static main={let x:Int; {let x=5; x}};",
        "missing_definition",
    );
    reject(
        "static main={let x:Int; let y=x; let x=1; y};",
        "uninitialized_binding",
    );
    reject(
        "static main={let x=9; let x:Int; let x=x; x};",
        "uninitialized_binding",
    );
    reject(
        "static main={let x:Int; let x:Int; let x=2; x};",
        "duplicate_name",
    );
    reject(
        "static main={let x:Int; let x:Bool=true; x};",
        "incompatible_signature",
    );
}

#[test]
fn exhaustive_local_patterns_use_the_match_proof_and_evaluate_the_source_once() {
    assert_eq!(
        run(r#"
        fn pair(log: Ref[Int]) ~> (a:Int, b:Int) {
            Ref.set(log, Ref.get(log)+10); (1,2)
        }
        fn main() ~> Int {
            let log = Ref.new(0);
            let (let x, let y) = pair(log);
            Ref.get(log)+x+y
        }
    "#),
        "13"
    );
    assert_eq!(
        run(r#"
        type Pair {pub field a:Int; pub field b:Int;}
        fn read(p:Pair)->Int { let Pair {a:let x,...}=p; fn get()->Int{x} get() }
        static main=read(Pair{a:8,b:9});
    "#),
        "8"
    );
    reject(
        "fn bad(b:Bool)->Int {let Bool.True {}=b; 2}",
        "non_exhaustive",
    );
    reject(
        "type R {pub erased field x:Int;} fn bad(r:R)->Int{let R{x:let y}=r; y}",
        "erased_read",
    );
}

#[test]
fn nested_sources_check_on_an_ordinary_worker_stack() {
    const DEPTH: usize = 512;
    let blocks = format!("static main={}1{};", "{".repeat(DEPTH), "}".repeat(DEPTH));
    assert_eq!(run(&blocks), "1");
    let sum = format!("static main={}0;", "1+".repeat(DEPTH));
    assert_eq!(run(&sum), DEPTH.to_string());
    let lists = format!("static main={}0{};", "[".repeat(DEPTH), "]".repeat(DEPTH));
    check(&lists);
    let aliases = (0..DEPTH)
        .map(|i| format!("static a{i} = a{};", i + 1))
        .collect::<String>();
    let source = format!("{aliases} static a{DEPTH}=Int; static main:a0=9;");
    assert_eq!(run(&source), "9");
}
