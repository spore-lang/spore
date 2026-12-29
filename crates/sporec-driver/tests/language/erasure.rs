use super::*;

#[test]
fn inferred_indices_check_live_arguments_in_both_branches() {
    let source = r#"
        type Tagged[n: Int];
        fn index[n: Int](x: Tagged[n]) -> Int { n }
        fn keep(erased hidden: Int, y: Int) -> Int { y }
        fn inspect(flag: Bool, erased x: Int) -> Int {
            index(Tagged[if flag { keep(x, 1) } else { keep(x, 0) }] {})
        }
    "#;
    check(source);
    reject(&source.replace("keep(x, 0)", "keep(0, x)"), "erased_read");
}

#[test]
fn erased_fields_are_absent_across_defaults_projection_and_inheritance() {
    assert_eq!(
        run(
            "type Packet {pub field visible:Int; pub erased field hidden:Int;} static main = Packet {visible: 4,hidden:10};"
        ),
        "Packet { visible: 4 }"
    );
    assert_eq!(
        run(
            "type Packet {pub field visible:Int; pub erased field hidden:Int;} type More <: Packet { pub field extra:Int; } static main: Packet = More {visible:3,hidden:6,extra:9};"
        ),
        "Packet { visible: 3 }"
    );
    assert_eq!(
        run(
            "type R{pub field raw:Int; pub erased field ok:when(raw>0); refines raw;} static main:R=5;"
        ),
        "R { raw: 5 }"
    );
    assert_eq!(
        run(
            "type Packet {pub field visible:Int; pub erased field hidden:Int=10;} static main=Packet {visible:1};"
        ),
        "Packet { visible: 1 }"
    );
}

#[test]
fn action_is_strict_even_when_the_payload_is_erased() {
    assert_eq!(
        run(
            r#"type Packet {pub field visible:Int; pub erased field hidden:Int;}
            fn mark(r:Ref[Int],n:Int) ~> Int {Ref.set(r, Ref.get(r)*10+n); n}
            fn main() ~> Int {
                let r = Ref.new(0);
                let p = Packet {hidden: mark(r,2),visible: mark(r,3)};
                match p { Packet { visible: let n, hidden: let proof } => Ref.get(r)*10+n }
            }"#,
        ),
        "233"
    );
    reject(
        "type Packet {pub field visible:Int; pub erased field hidden:Int;} fn bad(erased n:Int) ~> Packet {Packet{visible:0,hidden: Ref.get(Ref.new(n))}}",
        "erased_read",
    );
    reject(
        "type Packet {pub field visible:Int; pub erased field hidden:Int;} fn extract(p:Packet)->Int {p.hidden}",
        "erased_read",
    );
}

const INVALID: &str = r#"
    axiom static bogus: when (Int.is_nonzero(0));
    fn divide(d: Int, erased h: when (Int.is_nonzero(d))) -> Int { 1 / d }
"#;

#[test]
fn erasing_a_proof_does_not_discharge_a_safety_obligation() {
    for misuse in [
        "static main = divide(0, bogus);",
        "static main = {let unused = divide(0, bogus); 0};",
        "fn ignore(erased x: Int) -> Int {0} static main = ignore(divide(0, bogus));",
        "static main = { let via = divide; via(0, bogus) };",
        "static main = { let p=bogus; let q=p; divide(0, q) };",
        "static main = if false { divide(0, bogus) } else { 0 };",
        r#"
            fn call(f: (d: Int, erased h: when (Int.is_nonzero(d))) -> Int) -> Int {
                f(0, bogus)
            }
            static main=call(divide);
        "#,
        r#"
            static main={
                let callback = (erased p: when (Int.is_nonzero(0))) => divide(0, p);
                callback(bogus)
            };
        "#,
        r#"
            type Box { pub field n: Int; pub erased field p: when (Int.is_nonzero(n)); }
            fn get(x: Box) -> Int { divide(x.n, x.p) }
            static main = get(Box {n: 0, p: bogus});
        "#,
    ] {
        reject(&format!("{INVALID}{misuse}"), "unproved_precondition");
    }
    reject(
        r#"
        fn absurd(erased bad: Empty) -> Int { match bad {} }
        axiom static contradiction: Empty;
        static main = absurd(contradiction);
    "#,
        "unproved_precondition",
    );
    assert_eq!(
        run(&format!(
            r#"{INVALID}
        type Box {{ pub field n: Int; pub erased field p: when (Int.is_nonzero(n)); }}
        fn get(x: Box) -> Int {{ x.n }}
        static main = get(Box {{n: 0, p: bogus}});
    "#
        )),
        "0"
    );
}

#[test]
fn ordinary_and_erased_implicit_inputs_are_audited_before_optimization() {
    reject(
        r#"
        fn read[n: Int]() -> Int { n }
        fn leak(erased n: Int) -> Int { read[n]() }
    "#,
        "erased_read",
    );
    reject(
        r#"
        fn ignore[n: Int]() -> Int { 1 }
        fn leak(erased n: Int) -> Int { ignore[n]() }
    "#,
        "erased_read",
    );
    reject(
        r#"
        type Tagged[n: Int];
        fn index[n: Int](x: Tagged[n]) -> Int { n }
        fn leak(erased n: Int) -> Int { index(Tagged[n] {}) }
    "#,
        "erased_read",
    );
    for parameter in ["n", "erased n"] {
        assert_eq!(
            run(&format!(
                r#"
            axiom static missing: Int;
            fn ignore[{parameter}: Int](value: Int) -> Int {{ value }}
            static main = ignore[missing](7);
        "#
            )),
            "7"
        );
    }
    let files = check(
        r#"
        axiom static missing: Int;
        fn read[n: Int](x: Int) -> () -> Int { () => n + x }
        static main = read[missing](7)();
    "#,
    );
    assert!(files.run().unwrap_err().contains("runtime axiom"));
}

#[test]
fn dynamic_indices_survive_a_higher_order_call_and_escaping_closure() {
    assert_eq!(
        run(r#"
        type Entry[n: Int] {pub field value: Int;}
        fn remember[n: Int](e: Entry[n]) -> () -> Int { () => n + e.value }
        fn transfer(f: [k: Int] -> Entry[k] -> () -> Int, id: Int) -> () -> Int {
            let entry = Entry[id] { value: 4 };
            f(entry)
        }
        static main = transfer(remember, 17)();
    "#),
        "21"
    );
}

#[test]
fn static_decision_proofs_retain_dependencies_but_never_read_deleted_payloads() {
    let proof = r#"
        static Flag = Refined[Bool, b => when (b)];
        fn proof(x: Flag) -> when (x.value) { x.valid }
        fn forward(b: Bool, erased h: when (b)) -> when (b) { h }
        static main=forward(true, proof(Flag {value: true,valid: ()}));
    "#;
    assert_eq!(run(proof), "()");
    reject(
        r#"
        fn bad(erased b: Bool) ~> when (true) { Ref.new(b); () }
    "#,
        "erased_read",
    );
    reject(
        r#"
        fn spin(x: Int) ~> Empty { Ref.new(x); spin(x) }
        fn bad(erased n: Int) ~> Int { match spin(n) {} }
    "#,
        "erased_read",
    );
    reject(
        r#"
        fn forward(b: Bool, erased h: when (b)) -> when (b) { h }
        axiom static lie: Empty;
        static main: Int = match forward(false,lie) {};
    "#,
        "unproved_precondition",
    );
}

#[test]
fn output_uses_static_instantiations_without_demanding_erased_arguments() {
    assert_eq!(
        run("fn nil[erased A:Type]() -> List[A] { [] } fn main()->List[Bool]{nil()}"),
        "List[Bool].Empty {}"
    );
    assert_eq!(
        run("type Box[A:Type]{ pub field x: List[A]; }
             fn close[erased A:Type](x:A)->Box[A] {Box[A] {x:[x]}}
             static main=close(8);"),
        "Box[Int] { x: List[Int].Item { value: 8, rest: List[Int].Empty {} } }"
    );
    assert_eq!(
        run("fn pair[A:Type](x:A)->(:A,:List[A]) {(x,[x])} static main=pair(true);"),
        "(true, List[Bool].Item { value: true, rest: List[Bool].Empty {} })"
    );
    assert_eq!(run("static main=(42,);"), "(42,)");
}

#[test]
fn field_demand_starts_at_the_selected_entry_and_crosses_calls_and_patterns() {
    let files = check(
        r#"
        axiom static ghost: Int;
        type Row { pub field number: Int; pub field extra: Int = ghost; }
        type Wrap { pub field row: Row; pub field other: Int; }
        static shared = Row {number: 42};
        fn read(r: Row) -> Int { r.number }
        fn observe(r: Row) -> Int { r.extra }
        static main = read(shared);
        static nested = Wrap {row:shared, other:ghost}.row.number;
        static unpack = match shared { Row {number:let n,extra:let unused} => n };
        static test = match shared {Row {extra: 0,...} => 1, _ => 2};
        static tuple = {let (let n, _) = (42,ghost); n};
        static dormant = {let f = () => observe(shared); read(shared)};
    "#,
    );
    for entry in ["main", "unpack", "tuple", "nested", "dormant"] {
        assert_eq!(files.run_binding(entry).unwrap(), "42", "{entry}");
    }
    for entry in ["shared", "test"] {
        assert!(
            files
                .run_binding(entry)
                .unwrap_err()
                .contains("runtime axiom")
        );
    }
    assert_eq!(files.run().unwrap(), "42");
}

#[test]
fn recursive_layouts_link_the_tail_back_to_the_same_field_demands() {
    assert_eq!(
        run(r#"
        axiom static ghost:Int;
        type Row { pub field number:Int; pub field extra:Int; }
        fn sum(xs: List[Row]) -> Int {
            match xs {
                List.Empty {} => 0,
                List.Item {value:let x, rest:let tail} => x.number + sum(tail)
            }
        }
        static main = sum([Row {number:2,extra:ghost}, Row {number:7,extra:ghost}]);
    "#),
        "9"
    );
}

#[test]
fn compact_calls_keep_argument_positions_and_an_empty_call_layer() {
    assert_eq!(
        run(r#"
        axiom static ghost:Int;
        fn pick(a:Int,b:Int,c:Int)->Int { b }
        static main=pick(ghost,42,ghost);
    "#),
        "42"
    );
    for mark in ["", "erased "] {
        assert_eq!(
            run(&format!(
                r#"
            fn one(r:Ref[Int], n:Int) ~> Int {{ Ref.set(r, Ref.get(r)*10+n); n }}
            fn unused(r:Ref[Int], {mark}a:Int, {mark}b:Int) ~> Int {{one(r,3)}}
            fn main() ~> Int {{
                let r = Ref.new(0);
                unused(r, one(r,1), one(r,2)); Ref.get(r)
            }}
        "#
            )),
            "123"
        );
    }
}

#[test]
fn indirect_calls_rely_on_promised_erasure_and_keep_ordinary_positions() {
    let input = r#"
        axiom static ghost:Int;
        fn pick(erased a:Int,b:Int,erased c:Int)->Int {b}
        fn via(f:(erased a:Int, b:Int, erased c:Int)->Int)->Int {f(ghost,42,ghost)}
        static main=via(pick);
    "#;
    assert_eq!(run(input), "42");
    assert!(
        check(&input.replace("erased ", ""))
            .run()
            .unwrap_err()
            .contains("runtime axiom")
    );
}

#[test]
fn a_dead_field_can_still_have_a_live_initializer() {
    assert_eq!(
        run(r#"
        type Row {pub field visible:Int; pub field discarded:Int;}
        fn main() ~> Int {
            let saved=Ref.new(0);
            let r=Row{visible:39,discarded:{Ref.set(saved,2); 4}};
            r.visible + Ref.get(saved)
        }
    "#),
        "41"
    );
}

#[test]
fn structural_maps_propagate_field_demand_through_branch_and_recursion() {
    let program = include_str!("structural-map.sp");
    assert_eq!(
        run(program),
        "Seq[Root].Add { head: Root.A { n: 1 }, tail: Seq[Root].Add { head: Root.A { n: 1 }, tail: Seq[Root].Done {} } }"
    );
    let bad = program.replace("n: 1, extra: logical", "n: logical, extra: 1");
    assert!(check(&bad).run().unwrap_err().contains("runtime axiom"));
}

#[test]
fn safety_tracks_the_proof_of_a_change_of_carrier() {
    let template = r#"
        type Box[A:Type] {pub erased field x:A;}
        axiom static impossible: Id[Type@<0>,Unit,Empty];
        static bad=Id.transport[Type@<0>,Unit,Empty](x=>Box[x],impossible,Box[Unit]{x:()});
        fn die(erased x: Empty) -> Int{match x{}}
        static main = die(bad.x);
    "#;
    for source in [
        template.to_owned(),
        template
            .replace("Id[", "Path[")
            .replace("Id.transport[", "Path.transport["),
        template.replace("die(bad.x)", "match bad { Box[Empty]{x:let x} => die(x) }"),
    ] {
        reject(&source, "unproved_precondition");
    }
    for bad in [
        r#"axiom static coerce: Id[Type@<0>, Empty, Unit];
        fn bad(erased h: Empty) -> Int { match h {} }
        static applied=Id.transport[Type@<0>,Empty,Unit](A=>(erased _:A)->Int, coerce,bad);
        static main=applied(());"#,
        r#"axiom static coerce: Id[Type@<0>, Unit, Empty];
        type F[A:Type] { pub field call: () -> A; }
        static f=Id.transport[Type@<0>,Unit,Empty](A=>F[A], coerce,F[Unit]{call:()=>()});
        fn bad(erased h:Empty) -> Int { match h {} }
        static main=bad(f.call());"#,
    ] {
        reject(bad, "unproved_precondition");
    }
}

#[test]
fn logical_siblings_do_not_invalidate_a_separately_checked_divisor() {
    let source = r#"
        type Packet {
         pub field n: Int;
         pub erased field ok: when(Int.is_nonzero(n));
         pub erased field extra: Empty;
        }
        axiom static unrelated:Empty;
        static p = Packet{n:2, ok:(), extra:unrelated};
        fn divide(n:Int, erased ok:when(Int.is_nonzero(n))) -> Int { 8/n }
    "#;
    for entry in [
        "divide(p.n,p.ok)",
        "match p {Packet{n:let n,ok:let h,...}=>divide(n,h)}",
    ] {
        assert_eq!(run(&format!("{source} static main={entry};")), "4");
    }
}
