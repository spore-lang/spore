use super::*;

#[test]
fn implicit_and_explicit_arguments_obey_the_same_universe_equations() {
    reject(
        "fn@<u> need[A:Type@<u>](x:A) -> A {x} static main = need@<0>(Type@<0>);",
        "universe_mismatch",
    );
    reject(
        "fn keep[A: Type](x:A)->A{x} static main=keep@<0>(Type@<0>);",
        "universe_mismatch",
    );
    reject(
        "fn@<u> f[A: Type@<u>,B: Type@<u>](x:A,y:B) -> A {x} static a = f(1,Int);",
        "universe_mismatch",
    );
    reject("static bad: Type@<0> = Type;", "universe_mismatch");
    let prog = check("fn keep[A: Type](x:A)->A{x} static a=keep(1); static b=keep(Type@<0>);");
    assert_eq!(prog.signatures["a"].to_string(), "Int");
    assert_eq!(prog.signatures["b"].to_string(), "Type@<1>");
}

#[test]
fn inferred_binders_generalize_at_the_definition_not_the_first_use() {
    let defs = "fn identity[A: Type](x: A) -> A { x }
                static copy: [A] -> A -> A = identity;
                static alias = copy;
                static Pair = [A: Type, B: Type] => (: A, : B);";
    assert_eq!(
        run(&format!(
            "{defs}
        static lo: Pair@<0, 1>[Int, Type@<0>] = (alias(4), alias(Int));
        static hi: Pair@<1, 0>[Type@<0>, Int] = (alias(Int), alias(5));
        static main = (lo, hi);"
        )),
        "((4, Int), (Int, 5))"
    );
    reject(
        &format!("{defs} static bad = alias@<0>[Type@<0>](Int);"),
        "universe_mismatch",
    );
    reject(
        &format!("{defs} static bad = Pair@<0>[Int, Bool];"),
        "level_arity",
    );
}

#[test]
fn local_first_class_functions_get_fresh_levels_per_use() {
    assert_eq!(
        run("fn identity[A: Type](x: A) -> A { x }
        static main = {
            let copy = identity;
            (copy[Int](4), copy[Type@<0>](Int))
        };"),
        "(4, Int)"
    );
    reject(
        "fn bad(f: Type -> Int) -> Int { let copy = f; copy(Int) + copy(Type@<0>) }",
        "universe_mismatch",
    );
    reject(
        "fn@<u> choose(x:Int) -> Int {x} static wrong = (x:Int) => choose(x);",
        "ambiguous_level",
    );
}

#[test]
fn levels_specialize_dependent_fields_and_identify_nominal_instances() {
    check("type@<u> Box {pub field ty: Type@<u>;} static small: Box@<0> = Box@<0>{ty:Int};");
    reject(
        "type@<u> Box {pub field ty: Type@<u>;} static bad: Box@<1> = Box@<0>{ty:Int};",
        "type_mismatch",
    );
    reject(
        "type@<u> Box {pub field ty: Type@<u>;} static wrong = Box@<0>{ty:Type@<0>};",
        "universe_mismatch",
    );
    reject(
        "type@<u> Marker; fn bad(m:Marker@<0>)->Marker@<1>{m}",
        "type_mismatch",
    );
    check("type@<u> X[A:Type@<u>]{pub field x:A;} static t:X@<0>[Int]= X[Int]{x:2};");
    reject(
        "type@<u> X[A:Type@<u>]{pub field x:A;} static wrong=X@<0>[Type@<0>]{x:Int};",
        "universe_mismatch",
    );
    check("type@<u> Box {pub field ty: Type@<u>;} static TypeBox: Type@<1> = Box@<0>;");
}

#[test]
fn opaque_members_keep_their_declared_universe_after_specialization() {
    let api = "module api {
        pub type@<u> Box[A: Type@<u>] {
            pub static Element: Type@<u> = A;
            pub fn get() -> Type@<u> { A }
            pub field value: Type@<u> = A;
            pub property element: Type@<u> = A;
            pub method read() -> Type@<u> { A }
        }
        pub type Plain { pub property element: Type@<1> = Type@<0>; }
    }
    static box = api.Box[Type@<0>] {};
    static plain = api.Plain {};";
    for member in [
        "api.Box[Type@<0>].Element",
        "api.Box[Type@<0>].get()",
        "box.value",
        "box.element",
        "box.read()",
        "plain.element",
    ] {
        check(&format!("{api} static high: Type@<1> = List[{member}];"));
        reject(
            &format!("{api} static low: Type@<0> = List[{member}];"),
            "universe_mismatch",
        );
    }
}

#[test]
fn sum_formation_counts_each_branch_but_ignores_derived_members() {
    reject(
        "type Summed:Type@<0> {cases {A {pub field ty: Type@<0>;} B;}}",
        "universe_mismatch",
    );
    reject(
        "type Big {pub field ty: Type@<0>;} type Wide {cases {A {pub field value: Big;} B;}} static bad: Type@<0> = Wide;",
        "universe_mismatch",
    );
    check("type Index:Type@<0> { pub property t: Type@<1> = Type@<0>; }");
}

#[test]
fn successor_universe_is_exact_and_mutable_cells_are_level_polymorphic() {
    check("static@<i> Universe: Type@<i + 1> = Type@<i>;");
    for level in ["i", "i + 2"] {
        reject(
            &format!("static@<i> Wrong: Type@<{level}> = Type@<i>;"),
            "universe_mismatch",
        );
    }
    check("fn@<i> create() ~> Ref[Type@<i+1>] {Ref.new[Type@<i+1>](Type@<i>)}");
    reject(
        "fn@<i> bad() ~> Ref[Type@<i>] { Ref.new[Type@<i>](Type@<i>) }",
        "universe_mismatch",
    );
}

#[test]
fn successors_and_substitution_never_saturate_at_the_machine_limit() {
    reject(
        "static same: Type@<18446744073709551615> = Type@<18446744073709551615>;",
        "universe_mismatch",
    );
    check(
        r#"
        static above: Type@<18446744073709551616> = Type@<18446744073709551615>;
        static@<u> shift: Type@<u + 1844674407370955161601> = Type@<u+1844674407370955161600>;
        static higher:Type@<1844674407370955161609> = shift@<8>;
    "#,
    );
}

#[test]
fn nested_level_equations_share_a_single_solution_across_the_telescope() {
    let select = "fn@<u> select(A: Type@<u>, x: A, B: Type@<u>) -> A { x }";
    check(&format!(
        "{select} static good: (T: Type@<0>, y: T, U: Type@<0>) -> T = select;"
    ));
    reject(
        &format!("{select} static bad: (T: Type@<0>, y: T, U: Type@<1>) -> T = select;"),
        "universe_mismatch",
    );
    for source in [
        "fn@<u> id(a: Type@<u>) -> Type@<u> {a} static bad: Type@<0> -> Type@<1> = id;",
        "fn retain(a: Type) -> Type {a} static bad: Type@<1> -> Type@<0> = retain;",
        "fn@<u> constant(a: Type@<u>, b: Type@<u>) -> Int {1}
         static mixed: (Type@<1>, Type@<0>) -> Int = constant;",
    ] {
        reject(source, "universe_mismatch");
    }
    check("type@<u> Marker; static filled:Marker@<1>=Marker{};");
    check(
        "type F[family: [a:Type] -> Type] {}
           static x: F[[a] => List[a]]=F[[b: Type@<0>] => List[b]] {};",
    );
    check(
        "fn retain(a: Type) -> Type {a}
           static first: Type@<0> -> Type@<0> = retain;
           static other: Type@<3> -> Type@<3> = retain;",
    );
}

#[test]
fn unfolding_specializes_inferred_levels_inside_polymorphic_bodies() {
    let witness = "fn@<k> witness[T: Type@<k>](x: T) -> (x ~= x) { Id.refl(x) }";
    check(&format!(
        "{witness}
         static low: witness(0) ~= refl(0) = refl(refl(0));
         static high: witness(Int) ~= refl(Int) = refl(refl(Int));"
    ));
    reject(
        &format!("{witness} static wrong = witness@<1>(0);"),
        "universe_mismatch",
    );
}

#[test]
fn the_evaluator_and_conversion_specialize_the_same_level_arguments() {
    assert_eq!(
        run(r#"
        fn@<u> universe() -> Type@<u + 1> { Type@<u> }
        static proof: universe@<1>() ~= Type@<1> = refl(Type@<1>);
        static inferred: Type@<3> = universe();
        static main = (inferred, universe@<4>(), universe@<1>());
    "#),
        "(Type@<2>, Type@<4>, Type@<1>)"
    );
    assert_eq!(run("type@<u> M; static main:M@<1> = M{};"), "M@<1> {}");
    assert_eq!(run("static main:Type@<3> = Type;"), "Type@<2>");
    assert_eq!(
        run(r#"
        static f:[A:Type] -> A -> A =[A] => x => x;
        static small = f[Int](2);
        static main = (small, f[Type@<1>](Type@<0>));
    "#),
        "(2, Type@<0>)"
    );
    for source in [
        "static main = Type;",
        "static main = {let t = Type; 8};",
        "type@<u> M; static main = M{};",
        "fn@<u> pick(x:Int) -> Int {x} static main=pick(3);",
    ] {
        reject(source, "ambiguous_level");
    }
    assert!(
        check("fn@<u> main() -> Type@<u+1>{Type@<u>}")
            .run()
            .unwrap_err()
            .to_string()
            .contains("level arguments")
    );
}

#[test]
fn a_family_level_is_supplied_by_the_owner_and_checked_before_arguments() {
    let family = "type@<u> F[A:Type@<u>] {pub fn view()->Type@<u> {A}}";
    assert_eq!(
        run(&format!("{family} static main = F@<1>[Type@<0>].view();")),
        "Type@<0>"
    );
    reject(
        &format!("{family} static bad = F@<0>[Type@<0>].view();"),
        "universe_mismatch",
    );
    let header = "type@<u> F {pub fn high() -> Type@<u+1>{Type@<u>}}";
    assert_eq!(
        run(&format!("{header} static main=F@<1>.high();")),
        "Type@<1>"
    );
    reject(
        &format!("{header} static main=F.high();"),
        "missing_arguments",
    );
}

#[test]
fn local_level_abstraction_specializes_a_value_without_replaying_its_initializer() {
    assert_eq!(
        run(r#"
        static main = {
            let@<u> item: Type@<u + 1>;
            let@<v> item = Type@<v>;
            let@<w> later = () => item@<w>;
            let proof: item@<2> ~= Type@<2> = refl(Type@<2>);
            (later@<3>(), item@<1>)
        };
    "#),
        "(Type@<3>, Type@<1>)"
    );
    assert_eq!(
        run(r#"
        fn main() ~> Int {
            let r = Ref.new(0);
            let@<u> b = { Ref.set(r, Ref.get(r) + 1); Type@<u> };
            let x = b@<1>;
            let y = b@<4>;
            Ref.get(r)
        }
    "#),
        "1"
    );
}

#[test]
fn references_preserve_the_element_level_and_tasks_store_a_type() {
    let source = r#"
        import task;
        fn answer(q:Int) -> Type { Int }
        static@<i> Cell: Type@<i+1> = Ref[Type@<i>];
        static Program: Type@<1> = task.Task[Int,answer,Int];
    "#;
    check(source);
    for (from, to) in [
        ("Cell: Type@<i+1>", "Cell: Type@<i>"),
        ("Program: Type@<1>", "Program: Type@<0>"),
    ] {
        reject(&source.replace(from, to), "universe_mismatch");
    }
}

#[test]
fn a_symbolic_predecessor_must_work_at_every_valuation() {
    let get = "fn@<u> get() -> Type@<u + 1> { Type@<u> }";
    reject(
        &format!(r"{get} static@<x> bad:Type@<x \/ 1>=get();"),
        "universe_mismatch",
    );
    assert_eq!(
        run(&format!(
            r"{get}
        static@<x> good: Type@<x + 1 \/ 3> = get();
        static main = (good@<1>, good@<4>);
    "
        )),
        "(Type@<2>, Type@<4>)"
    );
}

#[test]
fn generalized_owner_levels_stay_polymorphic_across_member_uses() {
    let box_family = r#"
        type Box[T: Type] {
            pub static kind = T;
            pub fn id(x: T) -> T { x }
            pub fn expose() -> Type { T }
            pub overload pick { Box[T].id; Box[T].expose; }
        }
        static Low = Box[Int];
        static High = Box[Type@<0>];
        fn@<u> lift[A: Type@<u>]() -> Type@<u> { Box[A].kind }
    "#;
    assert_eq!(
        run(&format!(
            "{box_family}
            static a: Type@<0> = Box[Int].kind;
            static b: Type@<1> = Box[Type@<0>].kind;
            static c: Type@<0> = Low.kind;
            static d: Type@<1> = High.kind;
            static e: Type@<0> = Box[Int].pick();
            static f: Type@<1> = Box[Type@<0>].pick();
            static g: Type@<1> = lift@<1>[Type@<0>]();
            static main = (a, b, c, d, e, f, g);"
        )),
        "(Int, Type@<0>, Int, Type@<0>, Int, Type@<0>, Type@<0>)"
    );
    reject(
        &format!(
            "{box_family} static a: Type@<0> = Box[Int].kind; static bad: Type@<0> = Box[Type@<0>].kind;"
        ),
        "universe_mismatch",
    );
    let defaults = r#"
        type Holder[T: Type] {
            pub field kind: Type = T;
            pub property mirror: Type = T;
        }
        static low = Holder[Int] {};
        static high = Holder[Type@<0>] {};
        static a: Type@<0> = low.kind;
        static b: Type@<1> = high.kind;
        static c: Type@<0> = low.mirror;
        static d: Type@<1> = high.mirror;
        static main = (a, b, c, d);
    "#;
    assert_eq!(run(defaults), "(Int, Type@<0>, Int, Type@<0>)");
    reject(
        &defaults.replace("b: Type@<1>", "b: Type@<0>"),
        "universe_mismatch",
    );
    reject(
        &defaults.replace("d: Type@<1>", "d: Type@<0>"),
        "universe_mismatch",
    );
}

#[test]
fn opaque_types_under_open_and_closed_universe_aliases_cannot_lower_to_zero() {
    let open_universe = r#"
        module api {
            pub open static U: Type@<2> = Type@<1>;
            pub static T: U = Type@<0>;
        }
    "#;
    check(&format!(
        "{open_universe} static ok: Type@<1> = List[api.T];"
    ));
    reject(
        &format!("{open_universe} static bad: Type@<0> = List[api.T];"),
        "universe_mismatch",
    );

    let closed_universe_field = r#"
        module api {
            static U: Type@<2> = Type@<1>;
            static T: U = Type@<0>;
            pub type Wrap { field x: T; }
        }
    "#;
    check(&format!(
        "{closed_universe_field} static ok: Type@<1> = List[api.Wrap];"
    ));
    reject(
        &format!("{closed_universe_field} static bad: Type@<0> = List[api.Wrap];"),
        "universe_mismatch",
    );

    let inferred_owner = r#"
        module api {
            pub type Box[A: Type] {
                pub static Element = A;
            }
        }
    "#;
    check(&format!(
        "{inferred_owner}
        static low: Type@<0> = List[api.Box[Int].Element];
        static high: Type@<1> = List[api.Box[Type@<0>].Element];"
    ));
    reject(
        &format!("{inferred_owner} static bad: Type@<0> = List[api.Box[Type@<0>].Element];"),
        "universe_mismatch",
    );
}
