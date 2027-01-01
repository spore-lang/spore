use super::*;

const ATOMS: &str = r#"
type Atom[A: Type] {
    cases {
        Number <: Atom[Int] { pub field n: Int; }
        Flag <: Atom[Bool] { pub field b: Bool; }
    }
    match Atom.Number { n: 0 };
}
"#;

#[test]
fn a_declared_injection_refines_the_motive_and_removes_impossible_cases() {
    let source = r#"
        fn eval[A: Type](t: Atom[A]) -> A {
            match t { Atom.Number { n: let x } => x, Atom.Flag { b: let b } => b }
        }
        fn number(t: Atom[Int]) -> Int { match t { Atom.Number { n: let n } => n } }
        static main=if eval(Atom.Flag { b: true }) { number(Atom.Number { n: 5 }) } else { 0 };
    "#;
    assert_eq!(run(&format!("{ATOMS}{source}")), "5");
    for bad in [
        "static x: Atom[Bool].Number = Atom[Bool].Number { n: 1 };",
        "fn bad(t: Atom[Int]) -> Int { match t { Atom.Flag { ... } => 2, _ => 0 } }",
    ] {
        reject(&format!("{ATOMS}{bad}"), "case_index");
    }
}

#[test]
fn subtype_propositions_distinguish_case_indices() {
    assert_eq!(
        run("type A; type B <: A; type C <: A;
             type Tag[R: Type@<0>] {
                 cases {
                     First <: Tag[(B <: A)];
                     Second <: Tag[(C <: A)];
                 }
             }
             fn read(t: Tag[(B <: A)]) -> Int { match t { Tag.First {} => 1 } }
             fn main() -> Int { read(Tag.First {}) }"),
        "1"
    );
}

#[test]
fn a_default_crosses_every_case_edge_but_not_nested_types() {
    check("type A { match _; type Inner { match _; } }");
    check("type A { cases { B { cases { C { match _; } } } } }");
    reject(
        "type A { match A.B.C {}; cases { B { cases { C { match _; } } } } }",
        "default_match",
    );
    reject(
        "type Box[A:Type] { pub field x:A; match Box[A] { x:(A).Tag {} }; }",
        "default_match",
    );
}

#[test]
fn a_default_specializes_the_same_injection_without_inverting_neutral_functions() {
    let src = format!(
        "{ATOMS}
        fn get[A: Type](t: Atom[A], x: A) -> Int {{ if t {{ x }} else {{ 0 }} }}
        fn miss(t: Atom[Bool], h: when (t)) -> Empty {{ h }}
        fn M(b: Bool) -> Type@<0> {{ if b {{ Int }} else {{ Bool }} }}
        fn ask(b: Bool, t: Atom[M(b)]) -> Int {{ if t {{ 1 }} else {{ 0 }} }}
        static main = get[Int](Atom.Number {{ n: 0 }}, 2)
            + ask(true, Atom.Number {{ n: 0 }}) + ask(false, Atom.Flag {{ b: true }})
            + ask(true, Atom.Number {{ n: 7 }});"
    );
    assert_eq!(run(&src), "3");
    for bad in [
        "fn wrong(t: Atom[Bool], x: Bool) -> Int { if t { x } else { 0 } }",
        "fn guess(b: Bool, t: Atom[M(b)]) -> (b ~= b) { if t { refl(true) } else { refl(b) } }",
    ] {
        reject(&format!("{src}{bad}"), "type_mismatch");
    }
}

#[test]
fn opening_an_existential_restores_the_conversions_of_its_hidden_type() {
    let defs = "type P { pub field x:Int; } type Q { pub field y:Int; }
        type Pair where Pair <: P, Pair <: Q;
        type Wrapped { pub field pair:Pair; as super = pair; }
        static w = Wrapped {pair:Pair{x:1,y:2}};";
    for (bounds, body, expected) in [
        ("T <: P", "v.x", "1"),
        ("T <: P, T <: Q", "v.x * 10 + v.y", "12"),
        ("T <: Wrapped, T <: Q", "v.pair.x * 10 + v.y", "12"),
    ] {
        let source = format!(
            "{defs} type K {{ cases {{ Item[T] where {bounds} {{ pub field elem:T; }} }} }}
            fn read(k:K) -> Int {{ match k {{ K.Item {{elem:let v}} => {body} }} }}
            static main = read(K.Item[Wrapped] {{elem:w}});"
        );
        assert_eq!(run(&source), expected);
    }
}

#[test]
fn a_match_supplies_the_bounds_of_an_index_recovered_from_the_family() {
    let defs = "type P {pub field x:Int;} type Q {pub field y:Int;}
        type Pair where Pair <: P, Pair <: Q;
        type Wrapped {pub field pair:Pair; as super=pair;}
        type K[A:Type] {cases {Item[T <: P] <: K[T] {pub field elem:T;}}}
        static item:K[Wrapped] = K.Item[Wrapped]{elem:Wrapped{pair:Pair{x:1,y:2}}};";
    check(&format!(
        "{defs} fn get[A:Type](k:K[A]) -> A {{ match k {{ K.Item {{elem:let v}} => v }} }}"
    ));
    for (param, body, expected) in [("A:Type", "v.x", "1"), ("A <: Q", "v.x * 10 + v.y", "12")] {
        let source = format!(
            "{defs} fn read[{param}](k:K[A]) -> Int {{
                match k {{ K.Item {{elem:let v}} => {{fn local() -> Int {{ {body} }} local()}} }}
            }} static main=read(item);"
        );
        assert_eq!(run(&source), expected);
    }
    reject(
        &format!(
            "{defs} fn bad[A:Type](k:K[A], v:A) -> Int {{
            let n = match k {{ K.Item {{...}} => v.x }}; n + v.x
        }}"
        ),
        "unknown_member",
    );
}

#[test]
fn inherited_and_widened_branches_preserve_the_hidden_bound() {
    let defs = "type P { pub field x:Int; }
        type Wrapped { pub field p:P; as super = p; }
        static w = Wrapped {p:P{x:4}};";
    assert_eq!(
        run(&format!(
            "{defs}
        type K {{ cases {{ Item[T <: P] {{ pub field elem:T; cases {{ Sub; }} }} }} }}
        fn read(k:K) -> Int {{ match k {{ K.Item {{elem:let v}} => v.x }} }}
        static main = read(K.Item[Wrapped].Sub {{elem:w}});"
        )),
        "4"
    );
    assert_eq!(
        run(&format!(
            "{defs}
        type Base {{ pub field y:Int; }} type Child <: Base;
        type K[+A:Type] {{ cases {{ Item[T <: P] {{ pub field elem:T; pub field num:A; }} }} }}
        fn widen(k:K[Child]) -> K[Base] {{ k }}
        fn read(k:K[Base]) -> Int {{
            match k {{ K.Item {{elem:let v, num:let b}} => v.x + b.y }}
        }}
        type Extra <: K[Child].Item[Wrapped];
        static main = read(widen(Extra {{elem:w, num:Child{{y:2}}}}));"
        )),
        "6"
    );
}

#[test]
fn a_pattern_cannot_specialize_a_rigid_parameter_even_through_an_alias() {
    for bad in [
        "fn bad[A](xs: List[A]) -> Int { match xs { List[Int].Item { value: let v, ... } => v, _ => 0 } }",
        "static Item = List[Int].Item; fn bad(xs: List[Bool]) -> Int { match xs { Item { value: let v, ... } => v, _ => 0 } }",
        "type Box[A] { pub field value: A; } fn bad[A](x: Box[A]) -> Int { match x { Box[Int] { value: let v } => v } }",
    ] {
        reject(bad, "case_index");
    }
}

const BOX: &str = "type Any { cases { Box[T: Type] { pub field value: T; } } }";

#[test]
fn an_existential_is_fresh_in_each_branch_and_cannot_escape() {
    for (term, code) in [
        (
            "fn bad(x: Any) -> Int { match x { Any.Box[Int] { value: let v } => v } }",
            "case_index",
        ),
        (
            "fn bad(x: Any) -> Int { match x { Any.Box { value: let v } => v } }",
            "type_mismatch",
        ),
        (
            "fn bad(x: Any) { match x { Any.Box { value: let v } => v } }",
            "escaping_index",
        ),
    ] {
        reject(&format!("{BOX}{term}"), code);
    }
    let good = r#"
        fn use(x: Any) -> Int { match x { Any.Box { value: _ } => 17 } }
        static main=use(Any.Box[Bool] { value: false });
    "#;
    assert_eq!(run(&format!("{BOX}{good}")), "17");
}

const FIN: &str = r#"
    type Fin[n: Nat] {
        cases {
            Zero[k: Nat] <: Fin[Nat.Succ { previous: k }];
            More[k: Nat] <: Fin[Nat.Succ { previous: k }] { pub field i: Fin[k]; }
        }
    }
    static z = Nat.Zero {};
    static one = Nat.Succ { previous: z };
"#;

#[test]
fn an_opened_index_is_available_to_reduction_execution_and_recursion() {
    let source = r#"
        fn impossible(x: Fin[z]) -> Empty { match x {} }
        fn bound[k: Nat](x: Fin[k]) -> Nat { k }
        fn inner[n: Nat](x: Fin[n]) -> Int {
            match x { Fin.Zero {} => 0, Fin.More { i: let i } => Int.of_nat(bound(i)) }
        }
        fn count[n: Nat](x: Fin[n]) -> Int {
            match x { Fin.Zero {} => 1, Fin.More { i: let i } => 1 + count(i) }
        }
        static start: Fin[one] = Fin.Zero {};
        static test: Fin[Nat.Succ { previous: one }] = Fin.More[one] { i: start };
        static ok: inner(test) ~= 1 = Id.refl(1);
        static main = inner(test) + count(test);
    "#;
    let files = check(&format!("{FIN}{source}"));
    assert_eq!(files.run().unwrap(), "3");
    assert!(!files.run_binding("test").unwrap().contains("#index"));
    reject(
        &format!("{FIN} static bad: Fin[z] = Fin[z].Zero[z] {{}};"),
        "case_index",
    );
}

#[test]
fn hidden_arguments_are_retained_only_if_opened_for_computation() {
    let body = r#"
        type Tag[n: Int];
        type Box { cases { Seal[n: Int] { pub field token: Tag[n]; } } }
        fn unwrap[n: Int](t: Tag[n]) -> Int { n }
    "#;
    let open = r#"
        fn read(x: Box) -> Int { match x { Box.Seal { token: let t } => unwrap(t) } }
        fn test(x: Box) -> Int { if Box.Seal { token: let t } = x { unwrap(t) } else { 0 } }
    "#;
    let make = "fn make(erased n: Int) -> Box { Box.Seal[n] { token: Tag[n] {} } }";
    let test = r#"
        type More <: Box.Seal[3];
        static main = read(make(9)) + test(More { token: Tag[3] {} });
    "#;
    assert_eq!(
        run(&format!(
            "{body}{open}{}{test}",
            make.replace("erased ", "")
        )),
        "12"
    );
    reject(&format!("{body}{open}{make}{test}"), "erased_read");
    let ignore = r#"
        fn forget(x: Box) -> Int { match x { Box.Seal { ... } => 7 } }
        axiom static logical: Int;
        static main = forget(make(logical));
    "#;
    assert_eq!(run(&format!("{body}{make}{ignore}")), "7");
}

#[test]
fn matching_a_bound_bool_refines_the_enclosing_constructor() {
    let source = r#"
        type Box { cases { Wrap { pub field flag: Bool; } } }
        fn get(b: Box) -> Bool {
            match b { Box.Wrap { flag: let p } => p }
        }
        fn check(b: Box) -> (get(b) ~= get(b)) {
            match b {
                Box.Wrap { flag: let p } => match p {
                    Bool.True {} => refl(true),
                    Bool.False {} => refl(false)
                }
            }
        }
    "#;
    check(source);
    reject(
        &source.replace("refl(false)", "refl(true)"),
        "type_mismatch",
    );
}

#[test]
fn coverage_checks_the_ordered_union_of_nested_patterns() {
    let prefix = r#"
        type Pair { pub field x: Bool; pub field y: Bool; }
        fn select(p: Pair) -> Int {
            match p {
                Pair { x: Bool.True {}, ... } => 1,
                Pair { y: Bool.True {}, ... } => 2
    "#;
    let suffix = r#"
                , Pair { x: Bool.False {}, y: Bool.False {} } => 3
            }
        }
        static main = select(Pair {x: true, y: true}) * 10 + select(Pair {x: false, y: true});
    "#;
    assert_eq!(run(&format!("{prefix}{suffix}")), "12");
    reject(&format!("{prefix} }} }}"), "non_exhaustive");
    assert_eq!(
        run(r#"
        fn step(x: (: Bool, : Bool)) -> Int {
            match x { (Bool.True {}, _) => 1, (Bool.False {}, Bool.False {}) => 2, (Bool.False {}, Bool.True {}) => 3 }
        }
        static main = step((false, true));
    "#),
        "3"
    );
}

#[test]
fn literal_residuals_only_use_evidence_from_the_split_record() {
    let tag = "type Tag { pub field n: Int; pub erased field bit: when (47 = n); }";
    let get = "fn get(t: Tag) -> Int { match t { Tag { n: 47, ... } => 1 } }";
    assert_eq!(
        run(&format!("{tag}{get}static main=get(Tag {{n:47,bit:()}});")),
        "1"
    );
    reject(
        &format!("{tag}{}", get.replace("47", "41")),
        "non_exhaustive",
    );
    reject(
        "type E { pub erased field wrong: Empty; } fn f(x: Bool,e: E) -> Int { match x { Bool.True {} => 1 } }",
        "non_exhaustive",
    );
    check("fn s(x: Int,h: when (3 = x)) -> Int { match x { 3 => 1, _ => match h {} } }");
}

#[test]
fn a_synthesized_empty_branch_remains_a_safety_obligation() {
    let seal = r#"
        type Seal { pub field flag: Bool; pub erased field ok: when (flag); }
        fn open(x: Seal) -> Int { match x { Seal {flag: Bool.True {}, ...} => 42 } }
    "#;
    assert_eq!(
        run(&format!("{seal}static main=open(Seal{{flag:true,ok:()}});")),
        "42"
    );
    for misuse in [
        "static forged=Seal {flag: false,ok: lie}; static main=open(forged);",
        "fn pass(x: Seal) -> Seal {x} static main=open(pass(Seal {flag: false,ok: lie}));",
        "axiom static forged: Seal; static main=open(forged);",
        r#"
            fn use(x: Seal) -> Int { let Seal {flag: Bool.True {}, ...} = x; 42 }
            static main = use(Seal {flag: false,ok: lie});
        "#,
    ] {
        reject(
            &format!("{seal}axiom static lie: Empty;{misuse}"),
            "unproved_precondition",
        );
    }
}

#[test]
fn variance_preserves_opened_indices_without_leaking_erased_parameters() {
    let packet = r#"
        type Base {pub field v:Int;}
        type Sub <: Base {pub field b:Bool;}
        type Packet[+A:Type] {cases { Tagged[i:Int] {pub field a:A; pub field item:Part[i];} }}
        type Part[i:Int];
        fn tag[i:Int](x:Part[i])->Int{i}
        fn get(p:Packet[Base])->Int{match p {Packet.Tagged{item:let x,...}=>tag(x)}}
        fn wide(p:Packet[Sub])->Packet[Base]{p}
        static payload=Packet[Sub].Tagged[73]{a:Sub{v:3,b:true}, item:Part[73]{}};
        static proof: get(wide(payload)) ~= 73 = Id.refl(73);
        static main=get(wide(payload));
    "#;
    assert_eq!(run(packet), "73");
    assert_eq!(
        run(r#"
        type Tag[n:Int];
        type Box { cases { Seal[n: Int] { pub field token: Tag[n]; } } }
        fn make(erased secret: Int) -> Box { Box.Seal[secret] {token:Tag[secret]{}} }
        axiom static logical: Int;
        static main=make(logical);
    "#),
        "Box.Seal[_] { token: Tag[_] {} }"
    );
}

#[test]
fn bounded_case_refinement_reduces_helpers_and_ignores_hidden_view_witnesses() {
    let source = r#"
        type Label { pub field n: Int; }
        type Wrapped { pub field label: Label; as super = label; }
        type Package {
            cases {
                Item[T <: Label] { pub field value: T; }
            }
        }
        fn read(p: Package) -> Int {
            match p { Package.Item { value: let x } => x.n }
        }
        fn same_existential(p: Package) -> Int {
            match p {
                Package.Item { value: let x } => {
                    let eq: read(p) ~= x.n = Id.refl(x.n);
                    x.n
                }
            }
        }
        type K[A: Type] {
            cases {
                Item[T <: Label] <: K[T] { pub field elem: T; }
            }
        }
        fn read_family[A: Type](k: K[A]) -> Int {
            match k { K.Item { elem: let v } => v.n }
        }
        fn same_abstract[A: Type](k: K[A]) -> Int {
            match k {
                K.Item { elem: let v } => {
                    let eq: read_family(k) ~= v.n = Id.refl(v.n);
                    v.n
                }
            }
        }
        fn same_concrete(k: K[Wrapped]) -> Int {
            match k {
                K.Item { elem: let v } => {
                    let eq: read_family(k) ~= v.label.n = Id.refl(v.label.n);
                    v.label.n
                }
            }
        }
        type Tag[p: Package] {
            cases {
                Same[T <: Label, x: T] <: Tag[Package.Item[T] { value: x }];
            }
        }
        fn check_tag(p: Package, t: Tag[p]) -> Int {
            match p {
                Package.Item { value: let v } => match t { Tag.Same {} => v.n }
            }
        }
        fn infer_elem[x: Wrapped](t: Tag[Package.Item[Wrapped] { value: x }]) -> Int {
            x.label.n
        }
        static w = Wrapped { label: Label { n: 7 } };
        static pkg = Package.Item[Wrapped] { value: w };
        static fam: K[Wrapped] = K.Item[Wrapped] { elem: w };
        static main = (
            same_existential(pkg),
            same_abstract(fam),
            same_concrete(fam),
            check_tag(pkg, Tag.Same[Wrapped, w] {}),
            infer_elem(Tag.Same[Wrapped, w] {})
        );
    "#;
    assert_eq!(run(source), "(7, 7, 7, 7, 7)");
}
