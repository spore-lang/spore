use super::*;

#[test]
fn paths_and_dimensions_require_kan_carriers_but_identity_does_not() {
    check(
        "fn same(f: Int ~> Int) -> (f ~= f) { refl(f) }
           fn cell(x: Ref[Int]) -> (x ~= x) { refl(x) }
           fn transport_io(f: Int ~> Int) { Id.induct[Int,0,0]([x] => p => Int ~> Int, f, refl(0)) }
           fn pure(f: Int -> Int) -> (f ~~ f) { Path.refl(f) }
           fn generic[A: Type](x: A) -> Path[A, x, x] { @i => x }
           static good = generic(42);",
    );
    for src in [
        "fn bad(f: Int ~> Int) -> (f ~~ f) { Path.refl(f) }",
        "fn bad[p: Purity](f: Int -[p]-> Int) -> (f ~~ f) { @i => f }",
        "fn bad(f: Int ~> Int) -> Path[Int ~> Int, f, f] { @i => f }",
        "fn bad(f: Int ~> Int) { Path.refl(f) }",
        "fn bad(f: Int ~> Int) { Id.to_path(refl(f)) }",
        "fn bad(f: Int ~> Int) { Path.to_id[Int ~> Int, f, f] }",
        "fn bad(f: Int ~> Int) { Path.induct[Int,0,0]([x] => p => Int ~> Int, f, Path.refl(0)) }",
        "fn bad(f: Int ~> Int) { let cast = Path.transport[Int,0,0]; cast(x => Int ~> Int, Path.refl(0), f) }",
        "static bad = Path.transport[Bool,false,false](x => if x {Ref[Int]} else {Int}, Path.refl(false), 1);",
        "fn bad(x:Ref[Int]) { Path.transport[Type@<0>,Ref[Int],Ref[Int]](t => t, Path.refl(Ref[Int]), x) }",
        "static bad = Path.refl[Int ~> Int];",
        "static bad = @i -> Ref[Int];",
        "type Box { pub field T:Type@<0>; pub field x:T; } fn bad(b:Box) { Path.refl(b.x) }",
        "fn bad(p:Path[Type@<0>, Int, Ref[Int]]) { @i -> p@i }",
        "axiom static T: Type@<0>; fn bad(x:T) { Path.refl(x) }",
        "fn bad(x: HostHandle) { @i => x }",
        "fn bad(f: Int ~> Int) { Path.transport(_ => Int ~> Int, Path.refl(0), f) }",
    ] {
        reject(src, "non_kan_carrier");
    }
}

#[test]
fn homotopy_predicates_require_paths_not_just_identity_proofs() {
    check(
        r#"
        fn@<u> prop[A: Type@<u>](h: is_contr(A)) -> is_prop(A) {
            (x, y) => Path.compose(Path.reverse(h.1(x)), h.1(y))
        }
        fn cells(x: Ref[Int], y: Ref[Int], h: Id.is_prop(Ref[Int])) -> (x ~= y) {
            h(x, y)
        }
        fn paths[A: Type, a: A, b: A](h: is_set(A), p: a ~~ b, q: a ~~ b) -> (p ~~ q) {
            Path.by_uniqueness(h, p, q)
        }
    "#,
    );
    for predicate in ["is_contr", "is_prop", "is_set"] {
        reject(
            &format!("fn bad(h: {predicate}(Ref[Int])) -> Unit {{ () }}"),
            "non_kan_carrier",
        );
    }
    reject(
        "fn mix[A: Type, a: A, b: A](h: Id.is_set(A), p: a ~~ b, q: a ~~ b) {
            Path.by_uniqueness[A, a, b](h, p, q)
        }",
        "type_mismatch",
    );
}

#[test]
fn a_client_can_use_an_exported_path_without_forming_a_new_one() {
    let api = "module api {
        pub static T: Type@<0> = Int;
        pub fn line(x:T) -> (x ~~ x) { Path.refl(x) }
        pub fn use_path[A:Type](x:A) -> A { Path.refl(x)@0 }
    }";
    check(&format!(
        "{api} fn client(x:api.T) -> api.T {{ api.line(x)@0 }}"
    ));
    reject(
        &format!("{api} fn bad(x:Ref[Int]) {{ api.use_path(x) }}"),
        "non_kan_carrier",
    );
}

#[test]
fn kan_checks_follow_stored_fields_and_specialized_signatures() {
    let defs = "type Box[A: Type] { pub field item: A; }
                type Doc { pub field words: List[Str]; }
                type Tree { cases { Leaf; Node { pub field next: Tree; } } }
                type Nest[A: Type] { cases { End; More { pub field next: Nest[List[A]]; } } }
                type Mixed { cases { Leaf; Node { pub field io: Ref[Int]; } } }
                type Nested { cases { Node { cases { Bad { pub field io: Ref[Int]; } } } } }
                type Any { cases { Pack[A:Type] { pub field item:A; } } }
                type Indexed[A:Type] { cases {
                    Number <: Indexed[Int] { pub field n:Int; }
                    Cell <: Indexed[Bool] { pub field r:Ref[Int]; }
                } }
                type Phantom[A:Type] { pub method path(a:A) -> (a ~~ a) { Path.refl(a) } }
                fn generic[A: Type](x: A) -> (x ~~ x) { Path.refl(x) }";
    check(&format!(
        "{defs} fn trees(x: Box[Tree]) -> (x ~~ x) {{ generic(x) }}
                fn nested(xs: List[List[Int]]) {{ generic(xs) }}
                fn docs(xs: List[Doc]) {{ generic(xs) }}
                fn numbers(x: Indexed[Int]) {{ generic(x) }}
                fn good(x: Phantom[Ref[Int]]) -> (x ~~ x) {{ @i => x }}"
    ));
    for ty in [
        "Box[Box[Ref[Int]]]",
        "List[List[Ref[Int]]]",
        "Nest[Int]",
        "Mixed",
        "Nested",
        "Any",
        "Indexed[Bool]",
        "(: Int, : HostHandle)",
        "(Int ~> Int) -> Int",
    ] {
        reject(
            &format!("{defs} fn bad(x: {ty}) {{ generic(x) }}"),
            "non_kan_carrier",
        );
    }
}

#[test]
fn neutral_recursive_families_check_every_reachable_fibre() {
    let family = "fn family(n: Nat) -> Type@<0> {
                      match n { Nat.Zero {} => Int, Nat.Succ {previous: let rest} => family(rest) }
                  }
                  fn line(n: Nat, x: family(n)) { Path.refl(x) }";
    check(family);
    reject(
        &family.replace("=> Int,", "=> Ref[Int],"),
        "non_kan_carrier",
    );
    reject(
        "fn arrows(i:Int) -> Type@<0> { Int -> arrows(i+1) }
         fn line(f:arrows(0)) { Path.refl(f)@0 }
         fn use(f:arrows(0)) { line(f) }",
        "non_kan_carrier",
    );
    reject(
        "fn next(n:Nat,i:Int) -> Type@<0> {
             match n { Nat.Zero {} => if i == 7 { Ref[Int] } else { Int },
                       Nat.Succ {previous: let rest} => next(rest,i+1) }
         }
         fn bad(n:Nat,x:next(n,0)) { Path.refl(x) }",
        "non_kan_carrier",
    );
}

#[test]
fn a_generic_body_cannot_hide_a_non_kan_instantiation() {
    let defs = "fn use_path[A:Type](x:A) -> A { let p=Path.refl(x); p@0 }
                fn forward[A:Type](x:A) -> A { use_path(x) }
                fn identity[A:Type](x:A) -> A { x }";
    check(&format!(
        "{defs} fn ok(x: Ref[Int]) {{ (forward(2), identity(x)) }}"
    ));
    reject(
        &format!("{defs} fn bad(x:Ref[Int]) {{ forward(x) }}"),
        "non_kan_carrier",
    );
    reject(
        "fn wrap[A:Type](x:A) -> List[x ~~ x] { List[x ~~ x].Empty {} }
            fn bad(x:Ref[Int]) { wrap(x) }",
        "non_kan_carrier",
    );
    reject(
        "type Law[A:Type,x:A] { pub field laws: List[x ~~ x]; }
            fn bad(x:Ref[Int], l:Law[Ref[Int],x]) -> Unit { () }",
        "non_kan_carrier",
    );
}

#[test]
fn an_owners_parameter_is_constrained_only_by_the_selected_member() {
    let defs = "type P[A: Type] {
                    pub method line(a:A) -> A { Path.refl(a)@0 }
                    pub method keep(a:A) -> A { a }
                    pub fn strip(a:A) -> A { Path.refl(a)@0 }
                    pub fn forward(a:A) -> A { P[A].strip(a) }
                }
                fn use(p:P[Ref[Int]], a:Ref[Int]) -> Ref[Int]";
    check(&format!("{defs} {{ p.keep(a) }}"));
    for call in [
        "p.line(a)",
        "P[Ref[Int]].strip(a)",
        "P[Ref[Int]].forward(a)",
    ] {
        reject(&format!("{defs} {{ {call} }}"), "non_kan_carrier");
    }
    reject(
        "type P { pub field io:Ref[Int]; pub method line() -> Self { Path.refl(self)@0 } }
         fn bad(p:P) { p.line() }",
        "non_kan_carrier",
    );
}

#[test]
fn anonymous_arrow_inputs_keep_independent_carrier_requirements() {
    let defs = "fn hidden(A:Type@<0>) -> Int { let f = Path.refl[A]; 1 }
                fn ignore(A:Type@<0>) -> Int { 2 }
                static f: Type@<0> -> Int = hidden;
                static g: Type@<0> -> Int = ignore;";
    check(&format!("{defs} static ok = (f(Int), g(Ref[Int]));"));
    reject(
        &format!("{defs} static bad = f(Ref[Int]);"),
        "non_kan_carrier",
    );
    reject(
        "fn hidden(F:Int -> Type@<0>) -> Int { let f = Path.refl[F(0)]; 1 }
         static f: (Int -> Type@<0>) -> Int = hidden;
         static bad = f(_ => Ref[Int]);",
        "non_kan_carrier",
    );
}

#[test]
fn an_implicit_lambda_and_its_returned_function_bind_separate_inputs() {
    let defs = "static f: [B:Type@<0>] -> (B,Type@<0>) -> Int =
                    [B] => (x,t) => { let p = Path.refl[t]; 1 };";
    check(&format!("{defs} fn good(x:Ref[Int]) {{ f(x, Int) }}"));
    for call in ["f(42, Ref[Int])", "f[Int](42, Ref[Int])"] {
        reject(&format!("{defs} static bad = {call};"), "non_kan_carrier");
    }
}

#[test]
fn sharing_an_arrow_type_does_not_share_the_implementations_obligations() {
    let defs = "static Arrow = Type@<0> -> Int;
                type Box { pub field run: Arrow; }
                fn hidden(A:Type@<0>) -> Int { let f = Path.refl[A]; 1 }
                fn ignore(A:Type@<0>) -> Int { 2 }
                fn apply(f:Arrow, t:Type@<0>) -> Int { f(t) }
                fn via(k:(Arrow,Type@<0>) -> Int, f:Arrow, t:Type@<0>) -> Int { k(f,t) }
                fn forward(f:Arrow, t:Type@<0>) -> Int { apply(f,t) }
                fn capture(f:Arrow, t:Type@<0>) -> Int { apply(x => f(x),t) }
                fn project(b:Box, t:Type@<0>) -> Int { b.run(t) }
                fn unpack(f:Arrow, t:Type@<0>) -> Int {
                    let pair = (f,t);
                    let (let g, let a) = pair;
                    g(a)
                }
                static use_path: Arrow = A => { let p=Path.refl[A]; 1 };
                static constant: Arrow = _ => 2;
                static direct = apply(ignore, Int);
                static f: Arrow = hidden;
                static g: Arrow = ignore;
                static first = Box { run: f };
                static second = Box { run: g };";
    check(&format!(
        "{defs} static ok = (f(Int), g(Ref[Int]), first.run(Int), second.run(Ref[Int]),
                              apply(hidden, Int), apply(ignore, Ref[Int]), via(apply, ignore, Ref[Int]),
                              forward(hidden, Int), forward(ignore, Ref[Int]),
                              capture(hidden, Int), capture(ignore, Ref[Int]),
                              project(first, Int), project(second, Ref[Int]),
                              unpack(hidden, Int), unpack(ignore, Ref[Int]),
                              use_path(Int), constant(Ref[Int]));"
    ));
    for call in [
        "f(Ref[Int])",
        "first.run(Ref[Int])",
        "apply(hidden, Ref[Int])",
        "via(apply, hidden, Ref[Int])",
        "forward(hidden, Ref[Int])",
        "capture(hidden, Ref[Int])",
        "project(first, Ref[Int])",
        "unpack(hidden, Ref[Int])",
        "use_path(Ref[Int])",
    ] {
        reject(&format!("{defs} static bad = {call};"), "non_kan_carrier");
    }
}

#[test]
fn tuple_patterns_keep_each_callback_with_its_own_carrier() {
    let defs = "open static Arrow = Type@<0> -> Int;
                fn hidden(A: Type@<0>) -> Int { let p = Path.refl[A]; 1 }
                fn ignore(A: Type@<0>) -> Int { 2 }
                module api {
                    pub static first: Type@<0> -> Int = hidden;
                    pub static second: Type@<0> -> Int = ignore;
                    pub static f: Arrow = first;
                    pub static g: Arrow = second;
                }
                fn apply(p: (: (: Arrow, : Type@<0>), : Bool)) -> Int {
                    match p { ((let g, let a), Bool.True {}) => g(a), _ => 0 }
                }
                fn split(p: (: Arrow, : Type@<0>)) -> Int {
                    let (let g, _) = p;
                    let (_, let a) = p;
                    g(a)
                }
                fn via(k: (: Arrow, : Type@<0>) -> Int, p: (: Arrow, : Type@<0>)) -> Int { k(p) }
                static ok = (apply(((hidden, Int), true)), apply(((ignore, Ref[Int]), true)),
                             split((hidden, Int)), split((ignore, Ref[Int])),
                             split((api.first, Int)), split((api.second, Ref[Int])),
                             split((api.f, Int)), split((api.g, Ref[Int])),
                             via(split, (hidden, Int)), via(split, (ignore, Ref[Int])));";
    check(defs);
    for call in [
        "apply(((hidden, Ref[Int]), true))",
        "split((hidden, Ref[Int]))",
        "split((api.first, Ref[Int]))",
        "split((api.f, Ref[Int]))",
        "via(split, (hidden, Ref[Int]))",
    ] {
        reject(&format!("{defs} static bad = {call};"), "non_kan_carrier");
    }
}

#[test]
fn projected_carriers_require_a_tracked_input() {
    let defs = "fn line(p: (: Int, : Type@<0>)) -> Int {
                    let (_, let a) = p;
                    let f = Path.refl[a];
                    1
                }
                static ok = line((0, Int));";
    check(defs);
    reject(
        &format!("{defs} static bad = line((0, Ref[Int]));"),
        "non_kan_carrier",
    );
    reject(
        "fn produce() ~> (: Int, : Type@<0>) { (0, Ref[Int]) }
         fn main() ~> Int {
             let p = produce();
             let (_, let a) = p;
             let f = Path.refl[a];
             3
         }",
        "non_kan_carrier",
    );
}

#[test]
fn repeated_forwarding_keeps_distinct_arguments_of_the_same_callback() {
    let defs = "static Arrow = Type@<0> -> Int;
                fn hidden(A: Type@<0>) -> Int { let p = Path.refl[A]; 1 }
                fn apply(f: Arrow, t: Type@<0>) -> Int { f(t) }
                fn twice(f: Arrow, t: Type@<0>) -> Int { apply(f,t) + apply(f,t) }";
    check(&format!("{defs} static ok = twice(hidden,Int);"));
    reject(
        &format!("{defs} static bad = twice(hidden,Int) + twice(hidden,Ref[Int]);"),
        "non_kan_carrier",
    );
}

#[test]
fn renaming_binders_or_passing_the_motive_does_not_drop_kan_requirements() {
    reject(
        "fn hidden[A:Type](x:A) -> A { Path.refl(x)@0 }
            fn bad(x: Ref[Int]) { let p: [B: Type] -> B -> B = hidden; p(x) }",
        "non_kan_carrier",
    );
    reject(
        "fn hidden[A:Type](x:A) -> A { Path.refl(x)@0 }
         fn get(u:Unit) { hidden }
         fn bad(x:Ref[Int]) { let f: Unit -> [B:Type] -> B -> B = get; f(())(x) }",
        "non_kan_carrier",
    );
    reject(
        "static Poly = [B:Type@<0>] -> B -> B;
         fn hidden[A:Type@<0>](x:A) -> A { Path.refl(x)@0 }
         fn get(u:Unit) { hidden }
         fn bad(x:Ref[Int]) { let f: Unit -> Poly = get; f(())(x) }",
        "non_kan_carrier",
    );
    reject(
        "fn hidden[A:Type@<0>](x:A) -> A { Path.refl(x)@0 }
         fn apply(f:[B:Type@<0>] -> B -> B, x:Ref[Int]) { f(x) }
         fn bad(x:Ref[Int]) {
             let app: (([A:Type@<0>] -> A -> A), Ref[Int]) -> Ref[Int] = apply;
             app(hidden,x)
         }",
        "non_kan_carrier",
    );
    reject(
        "fn hidden[A:Type@<0>](x:A) -> A { Path.refl(x)@0 }
         fn bad(x:Ref[Int]) {
             let both = (hidden, 2);
             let pair: (: [B:Type@<0>] -> B -> B, : Int) = both;
             let (let f, _) = pair;
             f(x)
         }",
        "non_kan_carrier",
    );
    let cast = "fn cast(F:Int -> Type, x:F(0)) { Path.transport[Int,0,0](F,Path.refl(0),x) }";
    check(&format!("{cast} static ok = cast(_ => Int, 42);"));
    reject(
        &format!("{cast} fn bad(x:Ref[Int]) {{ cast(_ => Ref[Int], x) }}"),
        "non_kan_carrier",
    );
}

#[test]
fn a_family_used_as_a_carrier_checks_each_applied_index() {
    let defs = "fn line(i:Bool, F:Bool -> Type@<0>) -> Int { let f = Path.refl[F(i)]; 1 }
                fn family(b:Bool) -> Type@<0> { if b { Ref[Int] } else { Int } }";
    check(&format!(
        "{defs} static ok = (line(false, family), line(true, _ => Int));"
    ));
    reject(
        &format!("{defs} static bad = line(true, family);"),
        "non_kan_carrier",
    );
    check(
        "type Box[A:Type] { pub field item:A; }
           fn line(F:Int -> Type@<0>, x:Box[F(1)]) { Path.refl(x)@0 }
           fn nested(x:Box[Box[Int]]) { line(_ => Box[Int], x) }",
    );
    check(
        "fn line(F:Bool -> Type@<0>, x:F(false)) { Path.refl(x)@0 }
           static ok = line(b => if b { Ref[Int] } else { Int }, 42);",
    );
    reject(
        "fn lines(F:Type@<0> -> Type@<0>, x:F(Int), y:F(Ref[Int])) {
             (Path.refl(x)@0, Path.refl(y)@0)
         }
         fn bad(y:Ref[Int]) { lines(t => t, 42, y) }",
        "non_kan_carrier",
    );
}

#[test]
fn a_dimension_family_checks_the_actual_fibres() {
    let line = "fn line(p:@i -> Type@<0>, x:p@0) { Path.refl(x)@0 }";
    check(&format!("{line} static ok = line(@i => Int, 42);"));
    reject(
        &format!("{line} fn bad(x:Ref[Int]) {{ line(@i => Ref[Int], x) }}"),
        "non_kan_carrier",
    );
}

#[test]
fn kan_fibres_follow_the_actual_coordinates_and_the_remaining_applications() {
    check(
        "fn diagonal(q:Path[Type@<0>,Int,Ref[Int]],
                     p:@(x,y) -> Type@<0> @[x=0=>q@y, x=1 & y=0=>Ref[Int]]) {
             @i -> p@(i,i)
         }
         fn cut(p:@(x,y) -> Type@<0> @[x=1=>Ref[Int]]) { @i -> p@0@i }
         fn apply(p:@i -> (Bool -> Type@<0>) @[i=0=>b => if b {Ref[Int]} else {Int}]) {
             @j -> p@j(false)
         }",
    );
    for src in [
        "fn bad(p:@(x,y) -> Type@<0> @[x=1 & y=1=>Ref[Int]]) { @i -> p@(i,i) }",
        "fn bad(p:@i -> (@j -> Type@<0>) @[i=0=>@j => Ref[Int]]) { @x -> p@x@x }",
        "fn bad(p:@i -> (Int -> Type@<0>) @[i=0=>n => Ref[Int]]) {
             let line:@j -> (Int -> Type@<0>) = p; let t = line; @x -> t@x(1)
         }",
        "fn bad(p:@i -> ([n:Int] -> Type@<0>) @[i=0=>[n] => Ref[Int]]) { @x -> p@x[1] }",
    ] {
        reject(src, "non_kan_carrier");
    }
}

#[test]
fn weakening_a_type_line_does_not_hide_its_endpoint_computation() {
    for body in [
        "fibre(q)",
        "fibre(@i => q@i)",
        "let line = @i => q@i; let forwarded = @j => line@j; fibre(forwarded)",
    ] {
        let source = format!(
            "fn fibre(p:@j -> Type@<0>) {{ @x -> p@0 }}
             fn use_line(q:Int ~~ Ref[Int]) {{ {body} }}"
        );
        check(&source);
        reject(&source.replace("p@0", "p@1"), "non_kan_carrier");
    }
    reject(
        "fn bad(q:Int ~~ Ref[Int]) { let x = @i => q@i; let y = @j => x@j; @k -> y@k }",
        "non_kan_carrier",
    );
}

#[test]
fn named_dimension_abstractions_compute_under_projection() {
    let source = "static family = @(i,j) => Int;
                  static line = @i => 42;
                  static beta: (line@1 ~= 42) = refl(42);
                  fn cell(x:family@0@1) { Path.refl(x)@0 }
                  static main = cell(line@0);";
    assert_eq!(run(source), "42");
    reject(
        "static family = @(i,j) => Ref[Int]; fn cell(x:family@0@1) { Path.refl(x)@0 }",
        "non_kan_carrier",
    );
}

#[test]
fn dimension_eta_compares_fresh_coordinates_in_order() {
    check(
        "fn eta(p:@i -> Int) -> ((@i => { let x = p@i; x }) ~= p) { refl(p) }
         fn expand(p:@i -> Int @[1=>7]) -> (@i -> Int @[1=>7]) { @i => p@i }
         fn full(p:@i -> Int @[1=>7]) -> (expand(p) ~= p) { refl(p) }",
    );
    reject(
        "fn bad(p:@(x,y) -> Int) -> ((@(x,y) => p@(y,x)) ~= p) { refl(p) }",
        "type_mismatch",
    );
}

#[test]
fn a_curried_or_aliased_family_must_have_kan_fibres() {
    let defs = "static Family = Int -> Type@<0>;
                fn one(F:Family,x:F(1)) { Path.refl(x)@0 }
                fn two(F:Int -> Int -> Type,x:F(1)(2)) { Path.refl(x)@0 }
                fn mixed(F:Int -> Family,x:F(1)(2)) { Path.refl(x)@0 }";
    check(&format!(
        "{defs} static ok = (one(_ => Int, 1), two(_ => _ => Int, 2));"
    ));
    for call in [
        "one(_ => Ref[Int], x)",
        "two(_ => _ => Ref[Int], x)",
        "mixed(_ => _ => Ref[Int], x)",
    ] {
        reject(
            &format!("{defs} fn bad(x:Ref[Int]) {{ {call} }}"),
            "non_kan_carrier",
        );
    }
}

#[test]
fn prefix_projection_forgets_its_formal_faces_but_keeps_full_computation() {
    let source = r#"
      fn cut(s: @(x,y) -> Int @[x=0 | y=0 => 11]) { s@0 }
      fn generic(s: @(x,y) -> Int @[x=0 | y=0 => 11]) -> (@z -> Int @[z=0 => 11]) { s@1 }
      fn stronger(s: @(x,y) -> Int @[x=0 | y=0 => 11]) -> (@z -> Int @[1 => 11]) { s@0 }
      fn endpoint(s: @(x,y) -> Int @[x=0 | y=0 => 11]) -> ((s@0)@1 ~= 11) { refl(11) }
    "#;
    let program = check(source);
    let (_, _, out) = program.signatures["cut"].function().unwrap();
    assert!(out.to_string().contains("y = 0"));
    assert!(!out.to_string().contains("x = 0"));
    reject(
        &source.replace("1 => 11]) { s@0 }", "1 => 12]) { s@0 }"),
        "type_mismatch",
    );
    reject(
        "fn bad(s: @(x,y) -> Int @[x=0 | x=1 => 11]) -> (@i -> (@j -> Int @[1 => 11])) { @i => s@i }",
        "type_mismatch",
    );
}

#[test]
fn introduction_uses_fresh_names_in_nested_blocks() {
    let source = r#"
      fn shadow(p: Path[Int, 0, 1]) -> (@(x,y) -> Int @[y=0=>0,y=1=>1]) {
          @i => @i => p@i
      }
    "#;
    check(source);
    reject(&source.replace("y=", "x="), "wrong_boundary");
    reject(
        "static bad = @(i,j) -> Int @[i=0=>1, j=0=>2];",
        "incompatible_faces",
    );
    check("static disjoint = @(i,j) -> Int @[i=0 & j=0 => 1, j=1 => 2];");
    reject(
        "static bad = @i -> (@j -> Int @[i=0=>1]);",
        "unknown_dimension",
    );
    reject(
        "fn mistake(x: Int) -> Int { let t = @d => x; t@x }",
        "unknown_dimension",
    );
}

#[test]
fn acquiring_an_effectful_cube_is_strict_and_is_not_repeated() {
    let source = r#"
      fn acquire(r:Ref[Int]) ~> (@(x,y) -> Int) {
          Ref.set(r, Ref.get(r)+100);
          @(x,y) => 3
      }
      fn main() ~> Int {
          let r = Ref.new(0);
          let line = acquire(r)@1;
          let result = line@1 + line@0;
          result + Ref.get(r)
      }
    "#;
    assert_eq!(run(source), "106");
    assert_eq!(run(&source.replace("line@1 + line@0", "4")), "104");
}

#[test]
fn function_paths_round_trip_without_identifying_distinct_witnesses() {
    check(
        r#"
        fn assemble[A: Type, B: A -> Type, f: (x: A) -> B(x), g: (x: A) -> B(x)](
            p: f ~~ g
        ) -> (Path.funext(Path.pointwise(p)) ~= p) { refl(p) }
        fn apply[A: Type, B: A -> Type, f: (x: A) -> B(x), g: (x: A) -> B(x)](
            h: (x: A) -> (f(x) ~~ g(x))
        ) -> (Path.pointwise(Path.funext(h)) ~= h) { refl(h) }
        fn at_refl(f: Int -> Int, x: Int) -> (Id.pointwise(refl(f))(x) ~= refl(f(x))) {
            refl(refl(f(x)))
        }
        "#,
    );
    reject(
        "fn bad(f: Int -> Int, p: f ~~ f, q: f ~~ f) -> (
            Path.funext(Path.pointwise(p)) ~= q
        ) { refl(q) }",
        "type_mismatch",
    );
    reject(
        "fn bad(f: Int ~> Int) { Id.pointwise(refl(f))(0) }",
        "type_mismatch",
    );
}

#[test]
fn coordinates_follow_captures_and_paths_are_callable_after_transport() {
    let p = check(
        r#"
        fn shift(x: Int) -> Int {x + 2}
        fn end(p: Path[Int, 8, 8]) -> Int { (@i => shift(p@i))@1 }
        fn main() -> Int { end(Path.refl(8)) }
        static reversed = Path.reverse(Id.to_path(refl(42)))@1;
        static joined = Path.compose(Path.refl(4), Path.refl(4))@0;
        static mapped = Path.map(shift, Path.refl(8))@0;
        static f = Path.funext[Int, _ => Int, shift, shift](x => Path.refl(shift(x)));
        static projected = Path.pointwise(f)(9)@1;
    "#,
    );
    for (name, value) in [
        ("main", "10"),
        ("reversed", "42"),
        ("joined", "4"),
        ("mapped", "10"),
        ("projected", "11"),
    ] {
        assert_eq!(p.run_binding(name).unwrap(), value);
    }
}

#[test]
fn checking_a_wall_uses_the_fibre_under_its_face() {
    check(
        r#"
        fn line(p: Path[Type@<0>,List[Int],List[Bool]]) {
            @i -> p@i @[i=0 | i=1 => []]
        }
        fn square(p: Path[Type@<0>,Int,Bool]) {
            @(x,y) -> p@x @[x=0=>2,x=1=>true]
        }
    "#,
    );
    reject(
        "fn line(p: Path[Type@<0>,Int,Bool]) { @i -> p@i @[i=0|i=1=>2] }",
        "type_mismatch",
    );
}

#[test]
fn equality_compares_the_face_union_even_over_a_contractible_carrier() {
    check(
        r#"
        static A = @i -> Int @[i=0 | i=1 => 7];
        static B = @j -> Int @[j=1=>7, j=0=>7];
        static eq: (A ~= B) = refl(A);
        fn fill(p: @i -> Unit) -> (@j -> Unit @[1=>()]) {p}
    "#,
    );
    reject(
        "static A=@i->Unit @[1=>()];static B=@i->Unit;static bad:(A ~= B)=refl(A);",
        "type_mismatch",
    );
}

#[test]
fn finite_eta_applies_the_same_fibre_coercion_as_explicit_abstraction() {
    let base = "type Base{pub field v:Int;} type Sub <: Base{pub field b:Bool;}
        static obj=Sub{v:4,b:true};";
    for body in ["x", "@i => x@i"] {
        assert_eq!(
            run(&format!(
                "{base} fn view(x:@i -> Sub) -> (@i -> Base) {{{body}}}
            static main=view(@i => obj)@0;"
            )),
            "Base { v: 4 }"
        );
    }
    assert_eq!(
        run(&format!(
            "{base}
        fn get(r:Ref[Int]) ~> (@i -> Sub) {{ Ref.set(r,Ref.get(r)+100); @j => Sub{{v:3,b:true}} }}
        fn forget(r:Ref[Int]) ~> (@i -> Base) {{get(r)}}
        fn main() ~> Int {{ let r=Ref.new(0); let p=forget(r); p@0.v + p@1.v + Ref.get(r) }}"
        )),
        "106"
    );
}
