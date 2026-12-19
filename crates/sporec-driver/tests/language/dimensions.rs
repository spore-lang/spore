use super::*;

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
fn coordinates_follow_captures_and_paths_are_callable_after_transport() {
    let p = check(
        r#"
        fn shift(x: Int) -> Int {x + 2}
        fn end(p: Path[Int, 8, 8]) -> Int { (@i => shift(p@i))@1 }
        fn main() -> Int { end(Path.refl(8)) }
        static reversed = path_symm(id_to_path(refl(42)))@1;
        static joined = path_compose(Path.refl(4), Path.refl(4))@0;
        static mapped = path_congr_arg(shift, Path.refl(8))@0;
        static f = function_path_from_pointwise[Int, _ => Int, shift, shift](x => Path.refl(shift(x)))@1;
        static projected = f(9);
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
