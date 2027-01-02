use super::*;

#[test]
fn polarity_composes_but_invariance_is_absorbing() {
    check("type Nested[+A: Type] {pub field call: (A -> Int) -> Int;}");
    check(
        "type Contra[-A: Type] {pub field call:A -> Int;} type Good[+A: Type] {pub field x:Contra[Contra[A]];}",
    );
    for src in [
        "type Nest[-A: Type] {pub field call: (A -> Int) -> Int;}",
        "type Invariant[A: Type] {pub field n:A;} type Broken[+A: Type] {pub field x: Invariant[A];}",
        "type Mixed[+A: Type] {cases {A1; A2{pub field consume:A -> Bool;}}}",
        "type Index[+A: Type] { cases {Num <: Index[Int];}}",
        "type Mixed[+A: Type] {pub method use[X:A]() -> Int {0}}",
    ] {
        reject(src, "invalid_variance");
    }
}

#[test]
fn structural_transport_preserves_tags_and_rebuilds_every_element() {
    assert_eq!(
        run(
            "type Branch[+A:Type] {cases {R{pub field a:A;}}} type Base {pub field n:Int;} type Sub <: Base {pub field b: Bool;} fn widen(v:Branch[Sub])->Branch[Base]{v} static main=widen(Branch[Sub].R{a: Sub{n: 7,b: true}});"
        ),
        "Branch[Base].R { a: Base { n: 7 } }"
    );
    assert_eq!(
        run(
            "type Base {pub field n:Int;} type Sub <: Base {pub field b: Bool;} static child = Sub{n: 7,b:true}; type Seq[+A:Type] {cases {End; Add {pub field v:A; pub field tail:Seq[A];}}} fn lift(s:Seq[Sub])->Seq[Base]{s} static main=lift(Seq[Sub].Add{v:child,tail:Seq[Sub].Add{v:child,tail:Seq[Sub].End{}}});"
        ),
        "Seq[Base].Add { v: Base { n: 7 }, tail: Seq[Base].Add { v: Base { n: 7 }, tail: Seq[Base].End {} } }"
    );
}

#[test]
fn functions_and_pairs_do_not_expose_forgotten_fields() {
    for src in [
        "type Base {pub field n:Int;} type Sub <: Base {pub field b: Bool;} static child = Sub{n: 7,b:true}; static next: Sub -> Base = (v:Base) => v; static main=next(child);",
        "type Base {pub field n:Int;} type Sub <: Base {pub field b: Bool;} static child = Sub{n: 7,b:true}; static f: () -> Base = () => child; static main=f();",
        "type Base {pub field n:Int;} type Sub <: Base {pub field b: Bool;} static child = Sub{n: 7,b:true}; fn identity(x:Base)->Base{x} type Sink[-A: Type] {pub field call:A->Base;} static f: Sink[Sub] = Sink[Base]{call:identity}; static main=f.call(child);",
    ] {
        assert_eq!(run(src), "Base { n: 7 }");
    }
    assert_eq!(
        run(
            "type Base {pub field n:Int;} type Sub <: Base {pub field b: Bool;} static child = Sub{n: 7,b:true}; fn project(t:(:Sub, :Int))->(:Base,:Int){t} static main=project((child,6));"
        ),
        "(Base { n: 7 }, 6)"
    );
}

#[test]
fn widening_runs_the_source_once_even_when_its_fields_disappear() {
    assert_eq!(
        run(r#"
            type EmptyView {}
            type Original <: EmptyView { pub field v:Int; }
            fn read(r:Ref[Int]) ~> Original { Ref.set(r,Ref.get(r)+1); Original { v: 7 } }
            fn hide(r:Ref[Int]) ~> EmptyView { read(r) }
            fn main() ~> Int { let r=Ref.new(0); hide(r); Ref.get(r)+3 }"#),
        "4"
    );
    assert_eq!(
        run(r#"
        type Base {pub field v:Int;}
        type Rich <: Base {pub field x:Int;}
        fn read(r:Ref[Int]) ~> Rich { Ref.set(r,Ref.get(r)+1); Rich {v:7,x:0} }
        fn get(r:Ref[Int]) ~> (() ~> Rich) {Ref.set(r,Ref.get(r)+1); () => read(r)}
        fn main() ~> Int {
            let r=Ref.new(0);
            let f: () ~> Base = get(r);
            let n=f().v+f().v;
            Ref.get(r)+n
        }"#),
        "17"
    );
}

#[test]
fn nested_refinements_require_independent_retained_inputs() {
    let source =
        "static Positive = Int when self > 0; static Narrow = Positive when (self.value < 7);";
    assert_eq!(
        run(&format!(
            "{source} static x: Narrow = 3; static main=x.value.value;"
        )),
        "3"
    );
    reject(
        &format!("{source} static x: Narrow = 7;"),
        "missing_evidence",
    );
    reject(
        "type Loop {pub field v:Loop; refines v;}",
        "invalid_projection",
    );
    reject(
        "type Extra {pub field n:Int=0;} type R <: Extra {pub field x:Int; refines x;}",
        "invalid_projection",
    );
    reject(
        "type Packed {pub erased field carrier: Type@<0>; pub field x: carrier; refines x;}",
        "invalid_projection",
    );
}

#[test]
fn refinement_checks_contextual_inputs_but_never_uses_witness_defaults() {
    let tagged = "type Tagged { pub field n: Int; pub erased field tag: Int = 99; refines n; }";
    assert_eq!(
        run(&format!("{tagged} static main: Int = Tagged {{ n: 47 }};")),
        "47"
    );
    reject(
        &format!("{tagged} static bad: Tagged = 47;"),
        "unsolved_hole",
    );
    reject(
        "type Bad { pub field n: Int; as super = n; refines n; }",
        "invalid_projection",
    );
    assert_eq!(
        run("type F { pub field call: Int -> Int; refines call; }
        type Args { pub field xs: List[Int]; refines xs; }
        static f: F = x => x + 1;
        static a: Args = [];
        static main = f.call(41);"),
        "42"
    );
}

#[test]
fn derived_members_share_the_receiver_in_signatures_and_captured_bodies() {
    assert_eq!(
        run(r#"
        type F {
            pub field T: Type@<0>;
            pub field value: T;
            pub property get: () -> self.T = () => self.value;
            as fn: () -> self.T = self.get;
            as type: Type@<0> = self.T;
        }
        static f = F { T: Int, value: 21 };
        static n: f = f();
        static main = n + f.get();
    "#),
        "42"
    );
    assert_eq!(
        run(r#"
        type Tagged { pub field tag: Int; }
        type Shape <: Tagged {
            cases { Circle; Square; }
            pub property tag: Int = match self { Shape.Circle {} => 0, Shape.Square {} => 1 };
            as type: Type@<0> = match self { Shape.Circle {} => Int, Shape.Square {} => Str };
        }
        static circle: Shape = Shape.Circle {};
        static square: Shape = Shape.Square {};
        static n: circle = 41;
        static s: square = "孢";
        fn read(t: Tagged) -> Int { t.tag }
        static main = n + read(square);
    "#),
        "42"
    );
    for item in [
        "field x: Int = self;",
        "static x = self;",
        "fn x() { self }",
    ] {
        reject(&format!("type T {{ {item} }}"), "unknown_value");
    }
}

#[test]
fn named_structures_share_a_carrier_but_keep_their_own_operations() {
    assert_eq!(
        run(r#"
        type Choice {
            pub field carrier: Type@<0>;
            pub field op: (carrier, carrier) -> carrier;
            as type = carrier;
            as fn = op;
        }
        type Nat {
            pub field n: Int;
            pub static first: Choice = Choice { carrier: Nat, op: (x, y) => x };
            pub static second: Choice = Choice { carrier: Nat, op: (x, y) => y };
        }
        fn combine(m: Choice, x: m, y: m) -> m { m(x, y) }
        static a: Nat.first = Nat.first(Nat { n: 1 }, Nat { n: 2 });
        static b: Nat.second = Nat.second(Nat { n: 1 }, Nat { n: 2 });
        static main = 10 * combine(Nat.first, a, b).n + combine(Nat.second, a, b).n;
    "#),
        "12"
    );
    reject(
        r#"
        type Family { pub field carrier: Type@<0>; as super = carrier; as type = carrier; }
        fn identity(t: Family, x: t) -> t { x }
        "#,
        "ambiguous_interpretation",
    );
}

#[test]
fn instance_and_container_members_never_retry_a_failed_selection() {
    let members = r#"
        type T {
            pub property n: Int = 1;
            pub fn n() -> Int { 2 }
            pub static read = 3;
            pub method read() -> Int { n + T.n() }
        }
        static t = T {};
    "#;
    assert_eq!(
        run(&format!("{members} static main = t.read() + T.read;")),
        "6"
    );
    reject(&format!("{members} static bad = t.n();"), "not_callable");
    reject(&format!("{members} static bad = T.read();"), "not_callable");
    reject(
        "type T { pub fn n(t: T) { 1 } } static bad = T {}.n();",
        "unknown_member",
    );
    reject(
        "type T { pub method n() { 1 } } static bad = T.n(T {});",
        "unknown_member",
    );
    reject("type T { static n = 1; fn n() { 2 } }", "duplicate_name");
    reject(
        "type T { static n = 1; method n() { 2 } property n: Int = 3; }",
        "duplicate_name",
    );
}

#[test]
fn bare_names_in_methods_follow_lexical_depth_even_inside_local_functions() {
    assert_eq!(
        run(r#"
        static n = 1;
        type T[value: Int] {
            static n = 2;
            property value: Int = 3;
            method get() -> Int { 4 }
            pub method read() -> Int {
                fn get() -> Int { 5 }
                fn inner() -> Int { n * 100 + value * 10 + get() }
                inner()
            }
        }
        static main = T[6] {}.read();
        "#),
        "135"
    );
    reject(
        "type T { static n = 2; method read() -> Int { fn inner() -> Int { n } inner() } }",
        "unknown_value",
    );
    assert_eq!(
        run(r#"
        static n = 1;
        type Outer {
            static n = 2;
            cases {
                Inner {
                    pub method read() -> Int { n }
                }
            }
        }
        static main = Outer.Inner {}.read();
        "#),
        "1"
    );
    reject(
        "type Outer { static n = 2; cases { Inner { method read() -> Int { n } } } }",
        "unknown_value",
    );
    reject(
        "type Outer { static n = 2; fn f() -> Int { n } }",
        "unknown_value",
    );
    reject(
        "type Outer { static n = 2; field x: Int = n; }",
        "unknown_value",
    );
    assert_eq!(
        run(r#"
        type Outer {
            static x = 99;
            pub type Inner {
                pub property x: Int = 3;
                pub method m() -> Int {
                    fn h() -> Int { x }
                    h()
                }
            }
        }
        static main = Outer.Inner {}.m();
        "#),
        "3"
    );
}

#[test]
fn cases_and_owner_shadowing_follow_separate_member_namespaces() {
    reject("type T { field T: Int; }", "receiver_shadow");
    reject("type T { field n: Int; cases { n; } }", "receiver_shadow");
    reject("type T { cases { n; } field n: Int; }", "receiver_shadow");
    reject(
        "type T { property n: Int = 1; cases { n; } }",
        "receiver_shadow",
    );
    reject("type T { static n = 1; cases { n; } }", "duplicate_name");
    assert_eq!(
        run(r#"
        type T {
            pub field n: Int;
            pub type n { pub static v = 4; }
        }
        static main = T { n: 2 }.n + T.n.v;
        "#),
        "6"
    );
}

#[test]
fn inherited_self_uses_the_static_view_at_each_selection() {
    let source = r#"
        type Counter { pub field value: Int; pub method same() -> Self { self } }
        type Child <: Counter;
        static child = Child { value: 1 };
        static view: Counter = child;
    "#;
    check(&format!(
        "{source} static kept: Child = child.same(); static widened: Counter = view.same();"
    ));
    reject(
        &format!("{source} static bad: Child = view.same();"),
        "type_mismatch",
    );
}

#[test]
fn self_specialization_reaches_nested_results_inputs_and_aliases() {
    let library = r#"
        type Base {
            pub method hold() -> () -> Self { () => self }
            pub method keep(x: Self) -> Self { x }
            pub method copy() -> Self { let View = Self; let v: View = self; v }
            pub method forget() -> Base { self }
        }
        type Rich <: Base { pub field n: Int; }
        static source = Rich { n: 2 };
    "#;
    assert_eq!(
        run(&format!(
            "{library} static main = source.keep(source.copy()).hold()().n;"
        )),
        "2"
    );
    assert_eq!(
        run(&format!("{library} static main = source.forget();")),
        "Base {}"
    );
    reject(
        &format!("{library} static main = source.keep(Base {{}}).n;"),
        "type_mismatch",
    );
    reject(
        "type Base { method make() -> Self { Base {} } }",
        "type_mismatch",
    );
    reject(
        "type Base { method make() -> Self { let T = Self; T {} } }",
        "invalid_constructor",
    );
    assert_eq!(
        run(r#"
        type Base { pub method id[Self: Type](x: Self) -> Self { x } }
        static main = Base {}.id(42);
    "#),
        "42"
    );
}

#[test]
fn an_inherited_method_reads_the_final_fixed_slot() {
    assert_eq!(
        run(r#"
        type Base { pub field x: Int; pub method read() -> Int { x } }
        type Rich <: Base { pub property x: Int = 4; }
        type Leaf <: Rich;
        static main = Leaf {}.read();
    "#),
        "4"
    );
}

#[test]
fn declarations_require_concrete_implementations_of_every_parent() {
    reject("type Unjustified <: Int;", "E_RELATION_INCOMPLETE");
    reject(
        "type V {pub field n:Int;} type Closed <: V {field n:Int;}",
        "visibility_mismatch",
    );
    for (a, b) in [("Bool", "Int"), ("Int", "Bool")] {
        reject(
            &format!(
                r#"
            type View[A: Type] {{ pub field payload: A; }}
            type Bad where Bad <: View[{a}], Bad <: View[{b}];
        "#
            ),
            "E_PATH_COHERENCE",
        );
    }
    reject(
        r#"
        type X { pub field n: Int = 1; }
        type Y { pub field n: Int = 2; }
        type Both where Both <: X, Both <: Y;
    "#,
        "E_PATH_COHERENCE",
    );
    for (a, b) in [("ViaFixed", "ViaOpen"), ("ViaOpen", "ViaFixed")] {
        assert_eq!(
            run(&format!(
                r#"
            type Root {{ pub field n: Int; }}
            type ViaOpen <: Root;
            type ViaFixed <: Root {{ pub property n: Int = 9; }}
            type Leaf where Leaf <: {a}, Leaf <: {b};
            static as_root: Root = Leaf {{}};
            static main = as_root.n;
        "#
            )),
            "9"
        );
    }
}

#[test]
fn dependencies_are_checked_against_the_final_slots() {
    assert_eq!(
        run(r#"
        type Registry { pub field T: Type; pub field item: T; }
        type Ints <: Registry { pub property T: Type = Int; }
        fn read(r: Ints) -> Int { r.item }
        static main = read(Ints { item: 8 });
    "#),
        "8"
    );
    let template = "type Nonempty { pub field k: Int; pub field ok: when (k > 0); }";
    assert_eq!(
        run(&format!(
            "{template} static main=Nonempty {{ok: _, k: 5}}.k;"
        )),
        "5"
    );
    reject(
        &format!("{template} static main=Nonempty {{ok: _, k: 0}}.k;"),
        "missing_evidence",
    );
    assert_eq!(
        run(r#"
        fn tick(r:Ref[Int],n:Int) ~> Int {Ref.set(r,10*Ref.get(r)+n); n}
        type Pair { pub field T: Type; pub field x: T; pub field y: Int; }
        fn main() ~> Int {
            let r = Ref.new(0);
            let p = Pair { x: tick(r,1), y: tick(r,2), T: Int };
            Ref.get(r)
        }
    "#),
        "12"
    );
}

#[test]
fn projection_paths_are_well_founded_and_agree_at_shared_targets() {
    reject(
        r#"
        type L[A: Type] { pub field r: R[List[A]]; as super = r; }
        type R[A: Type] { pub field l: L[List[A]]; as super = l; }
    "#,
        "projection_cycle",
    );
    reject(
        "type Root {pub field v:Int; as super=v; cases {Leaf;}}",
        "invalid_projection",
    );
    let pair = r#"
        type X { pub field n: Int; as super = n; }
        type Y { pub field b: Bool; as super = b; }
        type Pair where Pair <: X, Pair <: Y;
    "#;
    reject(&pair.replace("Bool", "Int"), "E_PATH_COHERENCE");
    assert_eq!(
        run(&format!("{pair} static main: Bool = Pair {{n:4, b:true}};")),
        "true"
    );
    reject(
        r#"
        type Callable {
            pub field f: Int -> Int;
            as super = f;
            as fn: Int -> Int = x => x;
        }
        fn use(v: Callable) -> Int { v(2) }
    "#,
        "ambiguous_interpretation",
    );
    assert_eq!(
        run(r#"
        type Wrap[A: Type] { pub field value: A; as super = value; }
        type Cov[+A: Type] { pub field value: A; }
        static main: Cov[Int] = Cov[Wrap[Wrap[Int]]] {
            value: Wrap[Wrap[Int]] { value: Wrap[Int] { value: 3 } }
        };
    "#),
        "Cov[Int] { value: 3 }"
    );
}

#[test]
fn subtype_propositions_keep_both_endpoints_in_evidence_types() {
    let program = check(
        r#"
        type Display { pub field render: () -> Str; }
        type Label <: Display { pub method render() -> Str { "ready" } }
        fn claim(_: (Label <: Display)) -> Int { 1 }
        fn forward[T <: Display](p: (T <: Display)) -> (T <: Display) { p }
        fn use(p: (Label <: Display)) -> Int { claim(forward(p)) }
        static Relation = Label <: Display;
        fn keep(p: Relation) -> (Label <: Display) { p }
        "#,
    );
    assert_eq!(
        program.signatures["claim"].to_string(),
        "(_: (Label <: Display)) -> Int"
    );
    assert_eq!(program.signatures["Relation"].to_string(), "Type@<0>");
    reject(
        "type A; type B <: A; type C <: A; fn bad(p: (B <: A)) -> (C <: A) { p }",
        "type_mismatch",
    );
    reject(
        "type A; type B <: A; fn bad(p: (B <: A)) -> (B <: B) { p }",
        "type_mismatch",
    );
    reject(
        "type A; type B <: A; fn bad() -> (B <: A) { () }",
        "type_mismatch",
    );
}

#[test]
fn subtype_propositions_check_existing_relations_in_scope() {
    check(
        "type A; type B <: A; type C <: B;
         fn transitive(_: (C <: A)) -> Int { 1 }
         fn bounded[T <: B](_: (T <: A)) -> Int { 2 }
         fn explicit[B <: A](C <: B, _: (B <: A), x: B) -> B { x }
         type Packed { pub field value: C; as super = value; }
         fn projected(_: (Packed <: A)) -> Int { 3 }",
    );
    reject(
        "type A; type B <: A; fn bad(_: (A <: B)) -> Int { 1 }",
        "invalid_bound",
    );
    reject(
        "type A; type B; fn bad(_: (B <: A), x: B) -> A { x }",
        "invalid_bound",
    );
    reject("type A; type B; static Bad = B <: A;", "invalid_bound");
    reject("static Bad = 1 <: Int;", "unknown_type");
    reject("static Bad = Int <: 1;", "unknown_type");
}

#[test]
fn subtype_propositions_in_headers_can_refer_to_later_declarations() {
    check(
        "type Proof[p] where p: (Child <: Parent);
         type Evidence { pub field relation: () -> (Child <: Parent); }
         type Child <: Parent;
         type Parent;",
    );
    reject(
        "type Proof[p: (Child <: Parent)]; type Child; type Parent;",
        "invalid_bound",
    );
}

#[test]
fn subtype_propositions_preserve_universe_levels() {
    check("fn@<u> law[A: Type@<u>]() -> Type@<u> { A <: A }");
    let program = check("static Law = Type@<0> <: Type@<0>;");
    assert_eq!(program.signatures["Law"].to_string(), "Type@<1>");
    reject(
        "static Bad: Type@<0> = Type@<0> <: Type@<0>;",
        "universe_mismatch",
    );
}

#[test]
fn repeated_memberships_require_one_principal_view_in_either_order() {
    let types = "type Base; type Rich <: Base { pub field n:Int; } type Other;";
    for bounds in ["m: Base, m: Rich", "m: Rich, m: Base", "m: Rich, m: Rich"] {
        let source = format!("{types} type F[m] where {bounds} {{ pub field x:Int = m.n; }}");
        assert_eq!(
            run(&format!("{source} static main = F[Rich {{ n:7 }}] {{}}.x;")),
            "7"
        );
        reject(
            &format!("{source} static bad = F[Base {{}}];"),
            "type_mismatch",
        );
    }
    for bounds in [
        "m: Base, m: Other",
        "m: Base, m <: Rich",
        "m <: Rich, m: Base",
    ] {
        reject(
            &format!("{types} type F[m] where {bounds};"),
            "incompatible_constraint",
        );
    }
    reject(
        "type F[T: Type@<0>] where T: Type@<1>;",
        "universe_mismatch",
    );
    check("type F[T: Type] where T: Type@<1>; static ok = F[Type@<0>];");
    reject(
        "type F[T: Type] where T: Type@<1>; static bad = F[Int];",
        "universe_mismatch",
    );
}

#[test]
fn every_bound_and_level_constrains_the_applied_owner() {
    let types = "type P; type Q; type Both where Both <: P, Both <: Q;";
    let family = format!(
        "{types} type F[T <: P] where T <: Q {{
        pub static n = 1;
        pub overload negate {{ Int.negate; }}
    }}"
    );
    check(&format!("{family} static good = F[Both].n;"));
    reject(&format!("{family} static bad = F[Q].n;"), "type_mismatch");
    reject(&format!("{family} static bad = F[P].n;"), "invalid_bound");
    reject(
        &format!("{family} static bad = F[P].negate(1);"),
        "invalid_bound",
    );
    reject(
        &format!(
            "{types} type K {{ cases {{ X[T <: P] where T <: Q; }} }} static bad = K.X[P] {{}};"
        ),
        "invalid_bound",
    );
    for bounds in ["T <: P, T <: Rich", "T <: Rich, T <: P"] {
        let family = format!(
            "type P; type Rich <: P {{ pub field n:Int; }}
            type F[T] where {bounds} {{ pub fn read(x:T) -> Int {{ x.n }} }}"
        );
        assert_eq!(
            run(&format!(
                "{family} static main = F[Rich].read(Rich {{n:7}});"
            )),
            "7"
        );
    }
    reject(
        "type P; type F[T:Type@<1>] where T <: P; static bad=F[P];",
        "universe_mismatch",
    );
    check("type T: Type where T: Type@<0>;");
}

#[test]
fn inferred_arguments_obey_the_same_bounds_and_universes_as_written_arguments() {
    let types = "type P; type Q; type Both where Both <: P, Both <: Q;
        type F[T <: P, x:T] where T <: Q;
        type Family[A:Type] { cases { Item[T <: P] <: Family[T]; } }";
    check(&format!(
        "{types} static a=F[_, Both {{}}]; static b=Family[Both].Item;"
    ));
    for term in ["F[_, P {}]", "F[_, Q {}]", "Family[Q].Item"] {
        reject(&format!("{types} static bad={term};"), "invalid_bound");
    }
    check("type F[T:Type@<1>, x:T]; static ok=F[_, Int];");
    reject(
        "type F[T:Type@<1>, x:T]; static bad=F[_, 1];",
        "universe_mismatch",
    );
}

#[test]
fn separate_bounds_carry_their_own_conversions() {
    let source = "type P { pub field x: Int; } type Q { pub field y: Int; }
        type Pair where Pair <: P, Pair <: Q;
        type Wrapped { pub field inner: Pair; as super = inner; }
        fn read(p:P, q:Q) -> Int { p.x * 10 + q.y }
        type F[T <: P, v:T] where T <: Q {
            pub field value: Int = v.y;
            pub fn combine() -> Int { fn local() -> Int { read(v, v) } local() }
        }
        static pair = Wrapped { inner: Pair { x: 1, y: 2 } };
        static Alias = F[Wrapped, pair];";
    assert_eq!(
        run(&format!(
            "{source} static main = Alias.combine() + Alias {{}}.value;"
        )),
        "14"
    );
}

#[test]
fn transparent_type_aliases_preserve_the_declared_container() {
    let source = "type T[k:Int] {
        pub fn get() -> Int { k }
        pub overload choose { T[k].get; }
        static hidden = 1;
    } static S = T[12]; static Alias = S;";
    assert_eq!(run(&format!("{source} static main = Alias.get();")), "12");
    assert_eq!(
        run(&format!(
            "{source} static main = {{ let Local = S; Local.choose() }};"
        )),
        "12"
    );
    reject(
        &format!("{source} static bad = S.choose;"),
        "overload_value",
    );
    check("type T { pub static val=1; } static Alias=T; static x=Alias.val;");
    reject(
        &format!("{source} static bad = {{ let Local = S; Local@<0>.get() }};"),
        "level_arity",
    );
    reject(
        "type A { pub static x=1; } fn use(T:Type) -> Int { T.x }",
        "unknown_member",
    );
    reject(
        &format!("{source} static bad = S.hidden;"),
        "private_member",
    );
    reject(
        "type A { pub static x=1; } type B <: A; static S=B; static bad=S.x;",
        "unknown_member",
    );
    reject(
        "type A { pub static x=1; } static s=A {}; static bad=s.x;",
        "unknown_member",
    );
}

#[test]
fn projected_generic_bounds_use_the_checked_conversion() {
    let library = r#"
        type Slot { pub field n: Int; as super = n; }
        type Reader[T <: Int] {
            pub field source: T;
            pub method get() -> Int { source }
            pub fn read(x:T) -> Int { x }
        }
        fn read[T <: Int](x: T) -> Int { x }
        fn forward[T <: Int](x: T) -> Int { read(x) }
        static get: Slot -> Int = read[Slot];
        static sample = Slot { n: 4 };
    "#;
    for code in [
        "forward(sample)",
        "get(sample)",
        "Reader[Slot].read(sample)",
        "Reader[Slot] {source: sample}.get()",
    ] {
        assert_eq!(run(&format!("{library} static main={code};")), "4");
    }
    assert_eq!(
        run(r#"
        type Cell { pub field n: Int; pub method get() -> Int { n } }
        type Packed { pub field item: Cell; as super = item; }
        fn read[T <: Cell](x: T) -> Int { x.n + x.get() }
        static main = read(Packed { item: Cell { n: 8 } });
    "#),
        "16"
    );
}

#[test]
fn an_erased_law_of_the_wrong_category_operation_still_fails() {
    let source = include_str!("../../../../examples/algebra.sp");
    let wrong = source.replace("c.left(a, a, f)", "c.right(a, a, f)");
    reject(&wrong, "type_mismatch");
}

#[test]
fn option_laws_depend_on_the_implementation_at_every_element_type() {
    let source = include_str!("../../../../examples/monad.sp");
    let broken = source.replace("=> f(x)\n", "=> Option[b].None {}\n");
    reject(&broken, "type_mismatch");
    reject(
        &source.replace("Monad[[a] => Option[a]]", "Monad[Option[Int]]"),
        "type_mismatch",
    );
}

#[test]
fn eta_requires_the_tag_and_every_existential_index() {
    let family = "type Choice {pub field n:Int; cases {L; R;}}";
    for bad in [
        "fn bogus(s:Choice) -> Id[Choice, s, Choice.L{n:s.n}] {Id.refl(s)}",
        "fn bogus(s:Choice) -> Path[Choice, Choice.L{n:s.n}, s] {Path.refl(s)}",
        "fn bogus(s:Choice.L) -> Id[Choice, s, Choice.R{n:s.n}] {Id.refl(s)}",
    ] {
        reject(&format!("{family}{bad}"), "type_mismatch");
    }
    check(&format!(
        "{family} fn good(s:Choice.L) -> Id[Choice, s, Choice.L{{n:s.n}}] {{Id.refl(s)}}"
    ));
    check(
        "type P {pub field x:Int;} type Wrapped {pub field p:P; as super=p;}
        type K {cases {Item[T <: P] {pub field elem:T;}}}
        fn good(s:K.Item[Wrapped]) -> Id[K, s, K.Item[Wrapped]{elem:s.elem}] {Id.refl(s)}",
    );
    let tagged = "type Box {cases {Seal[n:Int] {pub field x:Int;}}}
        fn good(s:Box.Seal[1]) -> Id[Box, s, Box.Seal[1]{x:s.x}] {Id.refl(s)}";
    check(tagged);
    reject(
        &tagged.replace("s, Box.Seal[1]", "s, Box.Seal[2]"),
        "type_mismatch",
    );
}

#[test]
fn widening_hides_subcase_fields_and_uses_the_declared_branch_map() {
    let source = r#"
        type Root {pub field n:Int; cases {A; B;}}
        type Extra <: Root.A {pub field label: Str;}
        type Child <: Root {cases {X <: Root.B; Y <: Root.A {pub field b: Bool;}}}
        fn hide(x:Extra) -> Root {x}
        fn lift(c: Child) -> Root {c}
        fn eta(x:Extra) -> Id[Root, hide(x), Root.A{n:x.n}] {Id.refl(hide(x))}
        fn observe(s:Root) -> Int {match s {Root.A{...}=>1, Root.B{...}=>2}}
        static main=(hide(Extra{n:9,label:"secret"}),lift(Child.Y{n:1,b:true}),observe(lift(Child.X{n:7})));
    "#;
    assert_eq!(run(source), "(Root.A { n: 9 }, Root.A { n: 1 }, 2)");
    reject(
        &source.replace("hide(x), Root.A", "hide(x), Root.B"),
        "type_mismatch",
    );
}

#[test]
fn multi_bound_selection_handles_forward_layouts_chains_pruning_and_ambiguity() {
    assert_eq!(
        run(r#"
        type F[T <: P] where T <: Q { pub fn read(v: T) -> Int { v.x * 10 + v.y } }
        type P { pub field x: Int; }
        type Base { pub field y: Int; }
        type Q <: Base;
        type Both where Both <: P, Both <: Q;
        static main = F[Both].read(Both { x: 1, y: 2 });
    "#),
        "12"
    );
    assert_eq!(
        run(r#"
        type P { pub field x: Int; }
        type Q { pub field y: Int; }
        type Pair where Pair <: P, Pair <: Q;
        type Wrapped { pub field inner: Pair; as super = inner; }
        type F[A <: P, B <: A] where A <: Q { pub fn read(v: B) -> Int { v.x * 10 + v.y } }
        static main = F[Wrapped, Wrapped].read(Wrapped { inner: Pair { x: 3, y: 4 } });
    "#),
        "34"
    );
    assert_eq!(
        run(r#"
        type P { pub field x: Int; }
        type Q <: P { pub property x: Int = 7; pub field y: Int; }
        type R { pub field z: Int; }
        type All where All <: Q, All <: R;
        type F1[T <: R] where T <: P, T <: Q {
            pub fn read(v: T) -> Int { v.x * 100 + v.y * 10 + v.z }
        }
        type F2[T <: P] where T <: Q, T <: R {
            pub fn read(v: T) -> Int { v.x * 100 + v.y * 10 + v.z }
        }
        static a = All { y: 2, z: 3 };
        static main = F1[All].read(a) * 1000 + F2[All].read(a);
    "#),
        "723723"
    );
    reject(
        r#"
        type Left { pub field x: Int; }
        type Right { pub field x: Int; }
        type F[T <: Left] where T <: Right { pub fn read(v: T) -> Int { v.x } }
    "#,
        "ambiguous_member",
    );
}

#[test]
fn where_clauses_enforce_holes_parameter_order_level_subjects_and_spans() {
    reject(
        "type Base; type F[T: Type@<1>] where T <: Base; static bad = F[_];",
        "unsolved_hole",
    );
    reject(
        "type B; type F[A, B: Type] where A <: B;",
        "uninitialized_binding",
    );
    reject("type A; type F[A] where A <: A;", "uninitialized_binding");
    for bad in [
        "type P; type F[T] where T@<0> <: P;",
        "type P; type F[T] where F@<0>[T] <: P;",
        "type P; type@<u> F[T] where F@<0>[T] <: P;",
        "type P; type@<u, v> F[T] where F@<v, u>[T] <: P;",
        "type P; type F[T] where F[T@<0>] <: P;",
    ] {
        reject(bad, "where_subject");
    }
    check("type P; type@<u> F[T: Type@<u>] where F@<u>[T] <: P;");
    let source = "type F[p] where p <: Purity;";
    let Err(CheckFailure::Diagnostics { diagnostics, .. }) =
        CheckedFiles::from_sources(vec![source_file("main.sp", source)])
    else {
        panic!("expected invalid_purity diagnostic");
    };
    assert_eq!(diagnostics[0].code, "invalid_purity");
    let span = diagnostics[0].primary_span.as_ref().unwrap();
    assert_eq!(&source[span.byte_range().unwrap()], "Purity");
}
