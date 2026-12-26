use super::*;

#[test]
fn sign_cases_and_the_direction_of_elimination_are_observable() {
    check(
        r#"
        fn plus(n:Nat,k:Nat) ->
            (Nat.plus(n,Nat.Succ {previous:k}) ~= Nat.Succ {previous:Nat.plus(n,k)}) {
            refl(Nat.Succ {previous:Nat.plus(n,k)})
        }
        fn carry(n:Nat,k:Nat) ->
            (Int.neg_succ(n) + Int.neg_succ(k) ~= Int.neg_succ(Nat.Succ {previous:Nat.plus(n,k)})) {
            refl(Int.neg_succ(Nat.Succ {previous:Nat.plus(n,k)}))
        }
        fn borrow(n:Nat) -> (Int.neg_succ(Nat.Succ {previous:n}) + 1 ~= Int.neg_succ(n)) {
            refl(Int.neg_succ(n))
        }
        fn le(n:Nat,k:Nat) ->
            (Nat.le(Nat.Succ {previous:n}, Nat.Succ {previous:k}) ~= Nat.le(n,k)) {
            refl(Nat.le(n,k))
        }
        fn reversed(n:Nat,k:Nat) ->
            (Int.le(Int.neg_succ(n),Int.neg_succ(k)) ~= Nat.le(k,n)) { refl(Nat.le(k,n)) }
        fn invert(x:Int, y:Int) ->
            (Int.lt(x,y) ~= if Int.le(y,x) {false} else {true}) { refl(Int.lt(x,y)) }
        static nz_neg: (Int.is_nonzero(Int.neg_succ(Nat.Zero {})) ~= true) = refl(true);
        static nz_zero: (Int.is_nonzero(0) ~= false) = refl(false);
    "#,
    );
    for bad in [
        "fn eq(x:Int) -> (x + 0 ~= x) {refl(x)}",
        "fn le(x:Int) -> (x <= x ~= true) {refl(true)}",
        "fn plus(n:Nat) -> (Nat.plus(Nat.Zero {},n) ~= n) {refl(n)}",
        "fn rebuild(x:Int) -> (Int.induct(_ => Int, Int.of_nat, Int.neg_succ, x) ~= x) {refl(x)}",
        "fn nz(x:Nat) -> (Int.is_nonzero(Int.neg_succ(x)) ~= true) { refl(true) }",
    ] {
        reject(bad, "type_mismatch");
    }
}

#[test]
fn arithmetic_evidence_is_explicit_and_specific_to_the_operands() {
    assert_eq!(
        run(r#"
        fn positive(x: Int, d: Int, erased h: when (d > 0)) -> Int {
            let nz = Int.nonzero_of_pos(d, h);
            x / d
        }
        fn validate(x: Int, d: Int.NonZero) -> Bool {
            if h: Int.division_valid(x, d) {
                let eq = Int.division_equation(x, d, h);
                let bounds = Int.remainder_bounds(x, d, h);
                true
            } else { false }
        }
        static main = (positive(-7,3,()), validate(-7,-3), validate(7,-3), validate(0,3));
    "#),
        "(-3, true, true, true)"
    );
    reject(
        "fn f(d:Int, erased h:when (d > 0)) -> Int { 1 / d }",
        "missing_evidence",
    );
    reject("static bad = Int.nonzero_of_pos(0, ());", "type_mismatch");
    reject(
        "fn f(x:Int, d:Int.NonZero, h:when(Int.division_valid(x,d))) { Int.division_equation(x+1,d,h) }",
        "type_mismatch",
    );
}

#[test]
fn a_fixed_successor_law_rejects_an_unfinished_or_off_by_one_body() {
    let source = include_str!("../../../../examples/grow.sp");
    reject(&source.replace("{ n + 1 }", "{ @{} }"), "unsolved_hole");
    reject(&source.replace("{ n + 1 }", "{ n + 2 }"), "type_mismatch");
}

#[test]
fn induction_over_large_integers_does_not_require_unary_expansion() {
    let n = "131869903721481934767024920854720353747193887583098451228908991904011810004";
    let source = format!(
        r#"
        fn read(i: Int) -> Int {{
            Int.induct(_ => Int, n => Int.of_nat(n), n => Int.neg_succ(n), i)
        }}
        static positive: read({n}) ~= {n} = refl({n});
        static negative: read(-{n}) ~= -{n} = refl(-{n});
        static main = read(-{n});
    "#
    );
    assert_eq!(run(&source), format!("-{n}"));
}

#[test]
fn computation_and_execution_agree_on_all_signs_and_exact_division() {
    let mut source = String::new();
    let mut expected = vec![];
    for a in [-17_i64, -6, -1, 0, 1, 6, 17] {
        for b in [-3_i64, -2, 2, 3] {
            for (op, want) in [
                ("/", a.div_euclid(b)),
                ("%", a.rem_euclid(b)),
                ("+", a + b),
                ("*", a * b),
            ] {
                let index = expected.len();
                source.push_str(&format!(
                    "static v{index} = ({a}) {op} ({b});static p{index}: v{index} ~= ({want}) = refl({want});\n"));
                expected.push(want);
            }
        }
    }
    let p = check(&source);
    for (i, value) in expected.iter().enumerate() {
        assert_eq!(p.run_binding(&format!("v{i}")).unwrap(), value.to_string());
    }
}

#[test]
fn successor_evidence_across_zero_is_constructive() {
    let p = check(
        r#"
        static negative = Int.succ_lt_succ(-6, -1, _);
        static cross = Int.succ_lt_succ(-1, 0, _);
        static mixed = Int.add_one_le_of_lt(-5, 4, _);
        static zero = Int.succ_nonneg(0, _);
        static positive = Int.add_one_le_of_lt(4, 5, _);
    "#,
    );
    for name in ["negative", "cross", "mixed", "zero", "positive"] {
        assert_eq!(p.run_binding(name).unwrap(), "()");
    }
}

#[test]
fn tree_induction_exposes_one_hypothesis_for_each_child() {
    assert_eq!(
        run(r#"
        fn Arity(label: Bool) -> Type@<0> {
            Bool.induct(_ => Type@<0>, Empty, Bool, label)
        }
        static Tree = WellFoundedTree[Bool, Arity];
        static leaf: Tree = WellFoundedTree[Bool, Arity].Node { label: false, children: e => match e {} };
        fn branch(left: Tree, right: Tree) -> Tree {
            WellFoundedTree[Bool, Arity].Node { label: true, children: b => if b { right } else { left } }
        }
        fn count(label: Bool, children: Arity(label) -> Tree, ih: Arity(label) -> Int) -> Int {
            Bool.induct(b => (Arity(b) -> Int) -> Int, _ => 1, f => 1 + f(false) + f(true), label)(ih)
        }
        static tree: Tree = branch(leaf, branch(leaf, leaf));
        static main = WellFoundedTree.induct[Bool, Arity](_ => Int, count, tree);
        static ok: main ~= 5 = refl(5);
    "#),
        "5"
    );
}

#[test]
fn bytes_need_both_bounds_without_importing_os() {
    assert_eq!(
        run("fn inc(b: Byte, h: when (b.value < 255)) -> Byte {
                 let lo = Int.succ_nonneg(b.value, _);
                 let hi = Int.succ_lt_succ(b.value, 255, h);
                 b.value + 1
             }
             static main = (inc(0, ()).value, inc(254, ()).value);"),
        "(1, 255)"
    );
    for src in [
        "static bad: Byte = -1;",
        "static bad: Byte = 256;",
        "fn bad(n:Int, lo:when (n >= 0)) -> Byte { n }",
        "fn bad(n:Int, hi:when (n < 256)) -> Byte { n }",
    ] {
        reject(src, "missing_evidence");
    }
}

#[test]
fn scalar_encoding_rejects_the_first_invalid_index_not_the_byte_offset() {
    assert_eq!(
        run(r#"import os;
        fn first(xs: List[Int]) -> Int {
            match os.encode_scalars(xs) {
                Either.Left { value: let i } => i,
                Either.Right { ... } => -1,
            }
        }
        static main = (first([]), first([0, 55295, 57344, 1114111]),
            first([-1]), first([20013, 55296, -1]), first([0, 57343]), first([1, 2, 1114112]));
    "#),
        "(-1, -1, 0, 1, 1, 2)"
    );
}

#[test]
fn scalar_reduction_is_public_but_the_utf8_encoder_is_not_a_primitive() {
    check(
        r#"static codes: Str.scalars("A\0中🪴") ~= [65,0,20013,129716] = refl([65,0,20013,129716]);"#,
    );
    reject(
        r#"import os; static bytes: os.Path.from_text("中").bytes ~= [228,184,173] = refl([228,184,173]);"#,
        "type_mismatch",
    );
    reject(
        "fn bad(s:Str) -> (Str.scalars(s) ~= [65]) {refl([65])}",
        "type_mismatch",
    );
}

#[test]
fn float_operations_are_explicit_and_opaque_to_proofs() {
    check(
        r#"
        fn identity(x: F32) -> (x ~= x) { refl(x) }
        fn constant(x: F64) -> (x ~~ x) { Path.refl(x) }
    "#,
    );
    for bad in [
        "static bad: F32 = 1;",
        "static bad = F32.add(F32.from_int(1), F64.from_int(1));",
        "static bad: F32.bits(F32.from_bits(1)) ~= 1 = refl(1);",
        "static bad: F64.same(F64.from_int(0), F64.from_int(0)) ~= true = refl(true);",
    ] {
        reject(bad, "type_mismatch");
    }
    reject("static bad = F64 {};", "invalid_constructor");
    reject("pub primitive type F32 {}", "unknown_primitive");
    reject("fn f(x: F32) -> F32 { x + x }", "ambiguous_overload");
    reject(
        "static bad: F64 when F64.is_finite(self) = F64.from_int(1);",
        "missing_evidence",
    );
    assert_eq!(
        run(
            "type F32 { pub fn from_int(x: Int) -> Int { x + 1 } } static main = F32.from_int(41);"
        ),
        "42"
    );
}
