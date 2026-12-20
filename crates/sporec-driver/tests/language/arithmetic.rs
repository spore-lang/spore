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
        "fn rebuild(x:Int) -> (Int.inductor(_ => Int, Int.of_nat, Int.neg_succ, x) ~= x) {refl(x)}",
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
            Int.inductor(_ => Int, n => Int.of_nat(n), n => Int.neg_succ(n), i)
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
fn w_induction_exposes_one_hypothesis_for_each_child() {
    assert_eq!(
        run(r#"
        fn Args(b: Bool) -> Type { when (b) }
        static Tree = W[Bool, Args];
        fn absurd(e: when (false)) -> Tree { match e {} }
        static leaf: Tree = W[Bool, Args].Sup { label: false, children: absurd };
        fn sub(u: when (true)) -> Tree { leaf }
        static root: Tree = W[Bool, Args].Sup { label: true, children: sub };
        fn count(b: Bool, children: Args(b) -> Tree, step: Args(b) -> Int) -> Int {
            if b { 1 + step(()) } else { 1 }
        }
        fn measure(t: Tree) -> Int { W.inductor[Bool,Args](_ => Int, count, t) }
        static main = measure(root);
        static ok: measure(root) ~= 2 = refl(2);
    "#),
        "2"
    );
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
fn scalar_and_utf8_reductions_agree_with_closed_lists_and_leave_open_text_neutral() {
    check(
        r#"import os;
        static codes: Str.scalars("A\0中🪴") ~= [65,0,20013,129716] = refl([65,0,20013,129716]);
        static bytes: os.Path.from_text("中").bytes ~= [228,184,173] = refl([228,184,173]);
        static out: Either[Int, List[os.Byte]] = Either[Int, List[os.Byte]].Right { value: [228,184,173] };
        static encoded: os.encode_scalars([20013]) ~= out = refl(out);
    "#,
    );
    reject(
        "fn bad(s:Str) -> (Str.scalars(s) ~= [65]) {refl([65])}",
        "type_mismatch",
    );
}
