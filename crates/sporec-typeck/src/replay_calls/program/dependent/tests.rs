//! Exercise the source-to-certificate boundary without a sibling checkout.
//! Vary one binding or decision at a time. The full replay separately
//! type checks the generated Agda against the specification.
use super::group;

fn accept(unit: &str, src: &str) -> String {
    let (actual, proof) = group(src, true, "example").unwrap_or_else(|| panic!("{src}"));
    assert_eq!(actual, unit);
    assert!(proof.contains("complete = Whole.certify"));
    proof
}

fn reject(src: &str) -> String {
    let (_, proof) = group(src, false, "example").unwrap_or_else(|| panic!("{src}"));
    assert!(proof.contains("Whole.refute"));
    assert!(!proof.contains("complete = Whole.certify"));
    proof
}

#[test]
fn a_bad_call_after_a_good_definition_is_not_a_refuted_arm() {
    let read = "fn get[A: Type@<0>](p: (a: A, T: Type@<0>, x: T, : x ~= x)) -> p.1 {
        match p { (_, _, let z, _) => z }
    }";
    let call = format!("{read} static answer: Bool = get((1, Bool, true, refl(true)));");
    let plain = accept("ObservedProducts", read);
    assert_eq!(plain, accept("ObservedProducts", &call));
    assert!(plain.contains("accepted schema fs 2"));
    let bad = call.replace("refl(true)", "refl(false)");
    assert!(group(&bad, true, "example").is_none());
    assert!(group(&bad, false, "example").is_none());
}

#[test]
fn swapping_the_callback_inputs_also_swaps_the_subject_in_the_motive() {
    let src = "fn@<u, v> turn[A: Type@<u>, F: (p: (: A, : A), x: A, y: A) -> Type@<v>](
        p: (: A, : A), k: (a: A, b: A) -> F((b, a), b, a)
    ) -> F(p, p.0, p.1) { match p { (let x, let y) => k(y, x) } }";
    let proof = accept("ObservedProducts", src);
    assert!(proof.contains("Branches.Exchange"));
    assert!(proof.contains("Goals.Read.Full"));
    reject(&src.replace("F((b, a)", "F((a, b)"));
    reject(&src.replace("k(y, x)", "k(x, y)"));
}

#[test]
fn repeated_reads_preserve_the_original_classifier() {
    fn observed(proof: &str) -> &str {
        proof
            .lines()
            .find(|line| line.contains("observed = "))
            .unwrap()
    }
    let call = |params: &str, positions: &[&str]| {
        let args = positions.join(", ");
        let fields = positions.join(", p.");
        format!("type Duo {{ pub field T: Type@<0>; pub field x: T; pub field y: T; }}
          fn@<u> lift[C: ({params}) -> Type@<u>](p: Duo,
            k: (T: Type@<0>, x: T, y: T) -> C({args})
          ) -> C(p.{fields}) {{ match p {{ Duo {{ y: let y, x: let x, T: let A }} => k(A, x, y) }} }}")
    };
    let params = "A: Type@<0>, a: A, b: A";
    let direct = call(params, &["T", "x", "y"]);
    assert!(accept("ObservedProducts", &direct).contains("Goals.Read.prefix"));
    let repeated = call(params, &["T", "x", "x"]);
    assert!(accept("ObservedProducts", &repeated).contains("P.Select.again"));
    let first = call(
        "A: Type@<0>, a: A, B: Type@<0>, b: A",
        &["T", "y", "T", "x"],
    );
    let second = first.replace("b: A", "b: B");
    let one = accept("ObservedProducts", &first);
    let two = accept("ObservedProducts", &second);
    assert_eq!(observed(&one), observed(&two));
    assert!(one.contains("Goals.Read.Select.result"));
    assert!(two.contains("Goals.Read.Use.result"));
    reject(&second.replace("p.y, p.T", "p.x, p.T"));
}

#[test]
fn the_constructor_pairs_the_type_and_value_arms_in_opposite_orders() {
    let source = "type Input { cases {
        None;
        Some { pub field T: Type@<0>; pub field x: T; pub field y: T; }
    } }
    fn Elem(p: Input) -> Type@<0> {
        match p { Input.Some { T: let A, ... } => A, Input.None {} => Unit }
    }
    fn read(p: Input) -> Elem(p) {
        match p { Input.None {} => (), Input.Some { x: let v, ... } => v }
    }";
    let x = accept("ObservedAlternatives", source);
    let y = accept(
        "ObservedAlternatives",
        &source.replace("x: let v", "y: let v"),
    );
    for proof in [&x, &y] {
        let (first, second) = proof.split_once("module Arm1 where").unwrap();
        assert!(first.contains("TypeArm1.accepted"));
        assert!(second.contains("TypeArm0.accepted"));
    }
    assert_ne!(x, y);
    reject(&source.replace("} => v", "} => ()"));
}

#[test]
fn a_tag_controls_both_projection_and_dependent_elimination() {
    let prefix = "type Tag { cases { Fixed; With { pub field T: Type@<0>; } } }
        fn Elem(k: Tag) -> Type@<0> {
            match k { Tag.With { T: let A } => A, Tag.Fixed {} => Bool }
        }
        type Data { pub field tag: Tag; pub field x: Elem(tag); }";
    let read = format!(
        "{prefix}
        fn read(p: Data) -> Elem(p.tag) {{
            match p {{
                Data {{ tag: Tag.Fixed {{}}, x: let x }} => x,
                Data {{ x: let v, tag: Tag.With {{ ... }} }} => v,
            }}
        }}"
    );
    let proof = accept("ObservedTagPayloads", &read);
    assert!(proof.contains("Arm0.selected Arm1.selected"));
    let fold = format!(
        "{prefix}
        fn@<u> fold[C: Data -> Type@<u>](p: Data,
            f: (x: Bool) -> C(Data {{ tag: Tag.Fixed {{}}, x: x }}),
            g: (A: Type@<0>, x: A) -> C(Data {{ tag: Tag.With {{ T: A }}, x: x }})
        ) -> C(p) {{
            match p {{
                Data {{ tag: Tag.With {{ T: let A }}, x: let v }} => g(A, v),
                Data {{ tag: Tag.Fixed {{}}, x: let x }} => f(x),
            }}
        }}"
    );
    let proof = accept("ObservedTagPayloads", &fold);
    assert!(proof.contains("Arm1.step Arm0.step"));
    reject(&fold.replace("g(A, v)", "f(v)"));
    // An operand outside the observed lexical slots cannot certify
    // even a genuine rejection in the source checker.
    assert!(group(&fold.replace("g(A, v)", "g(Bool, v)"), false, "example").is_none());
}

#[test]
fn boolean_families_use_constructor_order_even_when_written_backwards() {
    let src = "fn F(b: Bool) -> Type@<0> {
        match b { Bool.False {} => Bool, Bool.True {} => Unit }
    }
    fn get(p: (b: Bool, : F(b))) -> F(p.0) {
        match p { (Bool.True {}, let t) => t, (Bool.False {}, let f) => f }
    }";
    let proof = accept("ObservedTagTests", src);
    assert!(proof.contains("S.boolean S.unit"));
    assert!(proof.contains("Arm1.selected Arm0.selected"));
    let other = src.replace("False {} => Bool", "False {} => Unit");
    let constant = accept("ObservedTagTests", &other);
    assert!(constant.contains("S.unit S.unit"));
}

#[test]
fn a_let_and_a_match_give_the_same_dependent_call() {
    let src = "fn@<u, v, w> run[A: Type@<u>, B: A -> Type@<v>, C: (p: (x: A, : B(x))) -> Type@<w>](
        p: (x: A, : B(x)), k: (x: A, y: B(x)) -> C((x, y))
    ) -> C(p) { let (let a, let b) = p; k(a, b) }";
    let other = src.replace(
        "let (let a, let b) = p; k(a, b)",
        "match p { (let x, let y) => k(x, y) }",
    );
    assert_eq!(
        accept("ObservedProducts", src),
        accept("ObservedProducts", &other)
    );
    reject(&src.replace("k(a, b)", "k(b, a)"));
}

#[test]
fn a_proof_field_is_identified_by_its_position() {
    let src = "type Cell {
        pub field T: Type@<0>; pub field x: T;
        pub field a: (x ~= x); pub field b: (x ~= x);
        pub field P: (e: (x ~= x)) -> Type@<0>; pub field value: P(b);
    }
    fn pick(p: Cell) -> p.P(p.b) {
        match p { Cell { value: let v, ... } => v }
    }";
    let proof = accept("ObservedProducts", src);
    assert!(proof.contains("S.apply"));
    reject(&src.replace("p.P(p.b)", "p.P(p.a)"));
}

#[test]
fn reconstructing_the_right_record_does_not_fix_a_wrong_projection() {
    let src = "type Span { pub field T: Type@<0>; pub field a: T; pub field b: T; }
    fn@<u> run[C: (p: Span, x: p.T, y: p.T) -> Type@<u>](
        p: Span, k: (T: Type@<0>, a: T, b: T) -> C(Span { T: T, a: a, b: b }, b, a)
    ) -> C(p, p.b, p.a) { match p { Span { T: let t, a: let l, b: let r } => k(t, l, r) } }";
    let proof = accept("ObservedProducts", src);
    assert_eq!(proof.matches("Goals.Read.Append.result").count(), 2);
    reject(&src.replace("p.b, p.a", "p.a, p.b"));
}

#[test]
fn an_identity_motive_keeps_its_endpoint_order() {
    let identity =
        "fn same[A: Type@<0>](p: (: A, : A), k: (x: A, y: A) -> (x ~= y)) -> p.0 ~= p.1 {
        match p { (let x, let y) => k(x, y) }
    }";
    assert!(accept("ObservedProducts", identity).contains("Goals.Read.equal"));
    reject(&identity.replace("p.0 ~= p.1", "p.1 ~= p.0"));
}

#[test]
fn rejection_stops_at_the_first_bad_arm_in_source_order() {
    let src = "fn@<u> select[C: Bool -> Type@<u>](b: Bool, f: C(false), t: C(true)) -> C(b) {
        match b { Bool.True {} => t, Bool.False {} => f }
    }";
    let proof = accept("ObservedAlternatives", src);
    assert!(proof.contains("Arm1.step Arm0.step"));
    let first = reject(&src.replace("=> t,", "=> f,"));
    let second = reject(&src.replace("=> f }", "=> t }"));
    assert!(!first.contains("module Arm1 where"));
    assert!(second.contains("module Arm1 where"));
}
