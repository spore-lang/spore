use super::*;

fn trace(body: &str, expected: &str) {
    let src = format!(
        r#"
        fn mark(log: Ref[Int], n: Int) ~> Bool {{
            Ref.set(log,10*Ref.get(log)+n);
            if n == 1 {{false}} else {{true}}
        }}
        fn main() ~> Int {{
            let log = Ref.new(0);
            let test = {body};
            Ref.get(log)
        }}
    "#
    );
    assert_eq!(run(&src), expected, "{src}");
}

#[test]
fn dependent_fields_see_only_prior_successful_tests_of_the_same_subject() {
    let common = "fn F(b: Bool) -> Type@<0> { if b { Int } else { Unit } }
        type P { pub field tag: Bool; pub field value: F(tag); }";
    let arm = "P { tag: Bool.True {}, value: 7 }";
    let example = |rows: &str| {
        format!(
            "{common}
        fn read(p: P, other: P) -> Int {{ match p {{ {rows}, _ => 0 }} }}"
        )
    };
    check(&example(&format!("{arm} => 1")));
    // A binder does not test the head and may precede its discriminant.
    check(&example("P { value: let v, tag: Bool.True {} } => v"));
    check(&example("P { tag: Bool.True {}, ... } => p.value"));
    let aliases = format!(
        "{common}
        fn via(p:P, other:P) -> Int {{
            let a=p; let b=a; let c=b; let d=c; let e=d;
            match p {{ P {{ tag:Bool.True {{}}, ... }} => e.value, _ => 0 }}
        }}"
    );
    check(&aliases);
    reject(&aliases.replace("let a=p", "let a=other"), "type_mismatch");
    check(&format!(
        "{common}
        fn saved(r: Ref[P]) ~> Int {{
            let p = Ref.get(r);
            match p {{ P {{ tag: Bool.True {{}}, ... }} => p.value, _ => 0 }}
        }}"
    ));
    reject(
        &format!(
            "{common}
        fn fresh(r: Ref[P]) ~> Int {{
            let p = Ref.get(r);
            match p {{ P {{ tag: Bool.True {{}}, ... }} => Ref.get[P](r).value, _ => 0 }}
        }}"
        ),
        "type_mismatch",
    );
    reject(
        &example("P { value: 7, tag: Bool.True {} } => 1"),
        "pattern_type",
    );
    reject(
        &example("P { tag: Bool.False {}, value: 7 } => 1"),
        "pattern_type",
    );
    reject(
        &example("P { tag: Bool.True {}, ... } => other.value"),
        "type_mismatch",
    );
    reject(
        &example("P { tag: Bool.True {}, ... } when false => 0, P { value: 7, ... } => 1"),
        "pattern_type",
    );
    reject(
        &example(&format!("{arm} => 1")).replace("pub field value", "pub erased field value"),
        "erased_read",
    );
}

#[test]
fn inferred_tuple_families_check_the_saved_components_in_order() {
    let src = "fn F(b: Bool) -> Type@<0> { if b { Int } else { Unit } }
        fn active[A: Type@<0>](p: (a: A, b: Bool, : F(b))) -> Bool {
            match p { (_, Bool.True {}, 7) => true, _ => false }
        }
        fn mark(log: Ref[Int], n: Int) ~> Int {
            Ref.set(log, 10 * Ref.get(log) + n);
            n
        }
        fn main() ~> Int {
            let log = Ref.new(0);
            let ok = active((mark(log, 1), true, mark(log, 7)));
            if ok { Ref.get(log) } else { 0 }
        }";
    assert_eq!(run(src), "17");
    reject(&src.replace("true, mark", "false, mark"), "type_mismatch");
    // The literal provides its index. An arbitrary tuple of the same
    // independently inferred component types does not.
    reject(
        &format!("{src} fn other(p: (: Int, : Bool, : Int)) -> Bool {{ active(p) }}"),
        "type_mismatch",
    );
    let saved = format!(
        "{src} fn read(r: Ref[Bool]) ~> Bool {{
            let b = Ref.get(r); if b {{ active((1, b, 7)) }} else {{ false }}
        }}"
    );
    check(&saved);
    let fresh = saved.replace("1, b, 7", "1, Ref.get(r), 7");
    // Reducing F to a constant makes the products convertible. It must
    // not bypass the stability check at the written binder.
    let constant = fresh.replace("if b { Int } else { Unit }", "Int");
    for call in [fresh, constant] {
        reject(&call, "unstable_index");
        reject(
            &call.replace("active((1", "active[Int]((1"),
            "unstable_index",
        );
    }
}

#[test]
fn a_type_field_classifies_the_result_of_an_inferred_tuple_match() {
    let source = "fn expose[A: Type@<0>](p: (a: A, T: Type@<0>, x: T, : x ~= x)) -> p.1 {
            match p { (_, _, let value, _) => value }
        }
        static answer: Bool = expose((1, Bool, true, refl(true)));";
    check(source);
    reject(
        &source.replace("refl(true)", "refl(false)"),
        "type_mismatch",
    );
    reject(&source.replace("Bool, true", "Bool, 1"), "type_mismatch");
    let nested = "fn expose[A: Type@<0>](p: (a: A, : (T: Type@<0>, : T))) -> p.1.0 {
            match p { (_, (_, let x)) => x }
        }
        static answer: Bool = expose((1, (Bool, true)));";
    check(nested);
    reject(
        &nested.replace("(Bool, true)", "(Bool, 1)"),
        "type_mismatch",
    );
}

#[test]
fn dependent_field_tests_compose_inside_products_and_cases() {
    let src = "fn F(b: Bool) -> Type@<0> { if b { Bool } else { Unit } }
        type Packet { cases { Put { pub field tag: Bool; pub field value: F(tag); } } }
        fn read(p: Packet) -> Int {
            match p {
                Packet.Put { tag: Bool.True {}, value: Bool.True {} } => 1,
                _ => 0,
            }
        }
        fn both(p: (tag: Bool, : F(tag))) -> Int {
            let q = p;
            match q { (Bool.True {}, Bool.True {}) => 1, _ => 0 }
        }
        fn main() -> Int {
            read(Packet.Put { tag: true, value: true }) +
            read(Packet.Put { tag: false, value: () }) +
            both((true, true)) + both((false, ()))
        }";
    assert_eq!(run(src), "2");
    reject(
        &src.replace("tag: Bool.True {}, value", "tag: Bool.False {}, value"),
        "hidden_constructor",
    );
}

#[test]
fn dependent_fields_retain_the_subject_of_declared_and_repacked_tests() {
    let common = "type Mode { cases { On; Off; } match Mode.On {}; }
        fn F(s: Mode) -> Type@<0> { match s { Mode.On {} => Bool, Mode.Off {} => Unit } }
        type P { pub field m: Mode; pub field v: F(m); match P { m: Mode.On {}, ... }; }";
    for test in [
        "p",
        "p.m",
        "(p.m, p.v)",
        "(Mode.On {}, Bool.True {}) = (p.m, p.v)",
    ] {
        let src = format!(
            "{common} fn read(p: P, q: P) -> Bool {{ if {test} {{ p.v }} else {{ false }} }}"
        );
        check(&src);
        reject(&src.replace("{ p.v }", "{ q.v }"), "type_mismatch");
    }
    check(&format!(
        "{common}
        fn first(p: (s: Mode, : F(s))) -> Bool {{
            let s=p.0; if s {{ p.1 }} else {{ false }}
        }}
        fn proof(p: (s: Mode, : F(s))) -> (first(p) ~= first(p)) {{
            if p.0 {{ refl(p.1) }} else {{ refl(first(p)) }}
        }}"
    ));
}

#[test]
fn dependent_field_families_reduce_on_nested_case_projections() {
    let source = "type Step[A: Type@<0>] { cases { Take { pub field x: A; } Stop; } }
        fn F[A: Type@<0>](m: Step[A]) -> Type@<0> {
            match m { Step.Take { x: _ } => Int, Step.Stop {} => Unit }
        }
        type P { pub field s: Step[Bool]; pub field v: F(s); }
        fn read(p: P) -> Int {
            match p {
                P { s: Step.Take { x: Bool.True {} }, v: 7 } => 1,
                P { s: Step.Take { ... }, v: let x } => x,
                P { s: Step.Stop {}, v: () } => 0,
            }
        }";
    for subject in ["p.s", "s", "q.s"] {
        check(&format!(
            "{source}
            fn project(p:P) -> Int {{
                let q=p; let s=q.s;
                match {subject} {{ Step.Take {{ ... }} => p.v, _ => 0 }}
            }}"
        ));
    }
    let nested = format!(
        "{source}
        type Box {{ pub field p: P; }}
        type Wrap {{ pub field inner: Box; }}
        fn project(w: Wrap, other: Wrap) -> Int {{
            let a = w; let b = a.inner; let s = b.p.s;
            match s {{ Step.Take {{ ... }} => w.inner.p.v, _ => 0 }}
        }}"
    );
    check(&nested);
    reject(
        &nested.replace("=> w.inner", "=> other.inner"),
        "type_mismatch",
    );
    reject(
        &source.replace("Step.Take { x: Bool.True {} }", "Step.Stop {}"),
        "pattern_type",
    );
}

#[test]
fn fixed_width_literals_refine_fields_and_exclude_only_failed_tests() {
    let src = "import numeric;
        type Packet { cases { Put { pub field tag: numeric.U8; } } }
        fn read(p: Packet) -> numeric.U8 {
            match p { Packet.Put { tag: let t } => t }
        }
        fn choose(n: numeric.U8) -> numeric.U8 {
            match n { 2u8 => 42u8, _ => n }
        }
        fn proof(x: numeric.U8) -> (choose(x) ~= choose(x)) {
            match x { 2u8 => refl(42u8), let rest => refl(rest) }
        }
        fn inside(p: Packet) -> (read(p) ~= read(p)) {
            match p { Packet.Put { tag: 2u8 } => refl(2u8), _ => refl(read(p)) }
        }";
    check(src);
    reject(&src.replace("tag: 2u8", "tag: 2u16"), "pattern_type");
    reject(
        &src.replace("2u8 => refl", "2u8 when false => refl"),
        "type_mismatch",
    );
    reject(&src.replace("tag: 2u8", "tag: 3u8"), "type_mismatch");
}

#[test]
fn tuple_refinement_keeps_known_values_and_distinguishes_siblings() {
    let src = "fn nested(a: Int, b: Int) -> (a ~= a) {
                   let p = ((a, b), true);
                   let q = p;
                   match q {
                       ((let x, let y), Bool.True {}) => refl(x),
                       _ => refl(a),
                   }
               }
               fn first(p: (: Int, : Int)) -> Int { match p { (let x, _) => x } }
               fn twice(p: (: Int, : Int)) -> Int {
                   let q = p;
                   let before = first(p);
                   let (let a, _) = p;
                   let (let x, let y) = q;
                   let proof: (a ~= x) = refl(a);
                   let prior: (before ~= x) = refl(x);
                   y
               }";
    check(src);
    for bad in [
        src.replace("refl(x)", "refl(y)"),
        src.replace("a ~= x", "a ~= y"),
        src.replace("before ~= x", "before ~= y"),
    ] {
        reject(&bad, "type_mismatch");
    }
}

#[test]
fn tuple_tests_refine_only_the_variables_that_supplied_the_fields() {
    let head = "fn head(xs: List[Int]) -> Int {
        match xs { List[Int].Item { value: let n, ... } => n, _ => 0 }
    }";
    for subject in ["(b, xs)", "(b, alias)", "pair"] {
        let code = format!(
            "{head}
            fn proof(b: Bool, xs: List[Int], ys: List[Int]) -> (head(xs) ~= head(xs)) {{
                let alias = xs;
                let pair = (b, alias);
                match {subject} {{
                    (_, List[Int].Item {{ value: let n, ... }}) => refl(n),
                    (_, List[Int].Empty {{}}) => refl(0),
                }}
            }}"
        );
        check(&code);
        reject(
            &code.replace("head(xs) ~= head(xs)", "head(xs) ~= head(ys)"),
            "type_mismatch",
        );
    }
    let twice = format!(
        "{head}
        fn shared(xs: List[Int]) -> (head(xs) ~= head(xs)) {{
            match (xs, xs) {{
                (List[Int].Item {{ value: let a, ... }}, List[Int].Item {{ value: let b, ... }}) =>
                    {{ let same: (a ~= b) = refl(a); refl(b) }},
                _ => refl(head(xs)),
            }}
        }}"
    );
    check(&twice);
    let mixed = format!(
        "{head}
        fn saved(xs: List[Int], r: Ref[Int]) ~> (head(xs) ~= head(xs)) {{
            let pair = (Ref.get(r), xs);
            match pair {{
                (0, List[Int].Item {{ value: let n, ... }}) => {{
                    Ref.set(r, 1);
                    let ok: (pair.0 ~= 0) = refl(0);
                    refl(n)
                }},
                _ => refl(head(xs)),
            }}
        }}"
    );
    check(&mixed);
    reject(
        &mixed.replace("let ok: (pair.0", "let now = Ref.get(r); let ok: (now"),
        "type_mismatch",
    );
}

#[test]
fn tuple_construction_is_strict_in_every_position() {
    for condition in [
        "mark(log,1), mark(log,2)",
        "(mark(log,1), mark(log,2))",
        "(Bool.True {}, _) = (mark(log,1), mark(log,2))",
    ] {
        trace(&format!("if {condition} {{1}} else {{2}}"), "12");
    }
    trace(
        "if ((mark(log,1), mark(log,2)), mark(log,3)) {1} else {2}",
        "123",
    );
    trace("if mark(log,1) { mark(log,2) } else { false }", "1");
    trace(
        "if (mark(log,2), mark(log,1), mark(log,3)) {0} else {1}",
        "213",
    );
    trace(
        "if (_,Bool.True {}) = (mark(log,1), mark(log,2)) {0} else {1}",
        "12",
    );
    trace(
        "{let p=(mark(log,1), mark(log,2)); if p {0} else {1}}",
        "12",
    );
    trace("(mark(log,1), mark(log,2)).0", "12");
    trace("[mark(log,1), mark(log,2)]", "12");
    trace("{ let (let x, _) = (mark(log,1), mark(log,2)); x }", "12");
}

#[test]
fn failed_arms_reuse_evaluations_but_discard_bindings() {
    let match_pair = |arms: &str, expected: &str| {
        trace(
            &format!("match (mark(log,1), (mark(log,2), mark(log,3))) {{ {arms} }}"),
            expected,
        );
    };
    match_pair("(Bool.True {}, _) => 0, _ => 1", "123");
    match_pair("_ => 1", "123");
    match_pair(
        "(Bool.True {}, _) => 0, let whole => if whole.0 {2} else {1}",
        "123",
    );
    match_pair("(Bool.False {}, (Bool.False {}, _)) => 0, _ => 1", "123");
    match_pair(
        "(Bool.False {}, (Bool.False {}, _)) => 0, (let b, (_, _)) => 1",
        "123",
    );
    match_pair("(Bool.False {}, _) => 0, _ => 1", "123");
    assert_eq!(
        run(r#"
        fn main() ~> Int {
            let x = 20;
            match (x+1, x+2) {
                (let x, 0) => x,
                (let x, let y) => x+y,
            }
        }
    "#),
        "43"
    );
}

#[test]
fn guards_resume_with_the_same_inputs_and_fresh_bindings() {
    trace(
        "match mark(log,2) {
        Bool.False {} when mark(log,3) => 0,
        let b when (b, mark(log,1), mark(log,4)) => 1,
        Bool.True {} when mark(log,5) => 2,
        _ when mark(log,6) => 3,
        _ => 4
    }",
        "2145",
    );
    trace(
        "match (mark(log,1), mark(log,2)) {
        (Bool.True {}, _) => 0,
        _ when mark(log,3) => 1,
        (_,_) => 2
    }",
        "123",
    );
    trace(
        "match (mark(log,2), mark(log,3)) {
        (let a, let b) when mark(log,1) => 0,
        (let a, let b) when (a, b) => 1,
        _ => 2
    }",
        "231",
    );
}

#[test]
fn guards_contribute_evidence_but_never_coverage_or_pattern_refutations() {
    assert_eq!(
        run(r#"
        fn divide(x: Int, y: Int) -> Int {
            match y {
                let d when Int.is_nonzero(d) => { let q = x / d; if q > 0 { q } else { 0 } },
                _ => 0
            }
        }
        static proof: divide(7,2) ~= 3 = refl(3);
        static main = (divide(7,2),divide(7,0),divide(7,-2));
    "#),
        "(3, 0, 0)"
    );
    reject(
        "fn f(x:Int)->Int {match x {let n when n>0 => 1, let n when n<=0 => 0}}",
        "non_exhaustive",
    );
    reject(
        "fn f(x:Int)->Int {match x {_ when Int.is_nonzero(x) => 1, _ => 7/x}}",
        "missing_evidence",
    );
    reject(
        "fn f(x:Int)->Int {match x {let n when n>0 => n, _ => n}}",
        "unknown_value",
    );
    reject(
        "fn f(x:Int)->Int {match x {0 when false => 0, _ => 7/x}}",
        "missing_evidence",
    );
    reject(
        "fn f(erased b:Bool)->Int {match 1 {_ when b => 1, _ => 2}}",
        "erased_read",
    );
    reject(
        "fn f(x:Bool)->Int {match x {_ when x => 1, _ => 2}} static bad: f(false) ~= 1 = refl(1);",
        "type_mismatch",
    );
}

#[test]
fn guarded_conditions_do_not_turn_into_unconditional_arithmetic_rules() {
    assert_eq!(
        run(r#"
        fn ratio(n: Int, d: Int) -> Int {
            match d {
                let x when x > 0 => {
                    let nz = Int.nonzero_of_pos(x, _);
                    n / x
                },
                _ => 0
            }
        }
        static main = (ratio(6, 2), ratio(6, 0));
    "#),
        "(3, 0)"
    );
    reject(
        r#"
        fn skip(x: Int) -> Bool { match x { 0 when false => false, _ => true } }
        fn bad(x: Int) -> Int { if skip(x) { 1 / x } else { 0 } }
    "#,
        "missing_evidence",
    );
    reject(
        "fn loop() -> Bool { match 0 { _ when loop() => true, _ => false } }",
        "purity_mismatch",
    );
}

#[test]
fn warn_only_about_effects_that_a_prefix_might_appear_to_skip() {
    for (body, expected) in [
        ("if b, read() {1} else {0}", true),
        ("if h: ((b, read()), true) {1} else {0}", true),
        ("match b { _ when (b, read()) => 1, _ => 0 }", true),
        ("if (read(), b) {1} else {0}", false),
        ("if (let x = 1, read()) {x} else {0}", false),
        ("if ((let x = 1, let y = 2), read()) {x+y} else {0}", false),
        ("if ((), read()) {1} else {0}", false),
        ("let u = (); if (u, read()) {1} else {0}", false),
        ("if b { if read() {1} else {0} } else {0}", false),
        ("let pair = (b, read()); if pair {1} else {0}", false),
    ] {
        let source = format!("fn f(b:Bool,read:() ~> Bool) ~> Int {{ {body} }}");
        let warnings = check(&source).warnings;
        assert_eq!(warnings.len(), usize::from(expected), "{body}");
        if expected {
            assert_eq!(warnings[0].code, "W_STRICT_CONDITION");
            let range = warnings[0]
                .primary_span
                .as_ref()
                .unwrap()
                .byte_range()
                .unwrap();
            assert_eq!(&source[range], "read()");
        }
    }
}

#[test]
fn effects_in_a_sibling_preserve_only_stable_subjects() {
    for branch in [
        "if h: (Int.is_nonzero(d), Ref.get(r)) { 1/d } else { 0 }",
        "let pair = (d!=0, Ref.get(r)); if pair { 1/d } else { 0 }",
        "let pair = (d!=0, Ref.get(r)); if pair.0 { 1/d } else { 0 }",
        "let (let ok, _) = (d!=0, Ref.get(r)); if ok { 1/d } else { 0 }",
        "let (let ok, _) = ((d!=0, Ref.get(r)), 1); if ok { 1/d } else { 0 }",
        "if ({(d!=0, Ref.get(r))}) { 1/d } else { 0 }",
        "if ((let n = d, Int.is_nonzero(d)), Ref.get(r)) { 1/n } else { 0 }",
        "match (Int.is_nonzero(d), Ref.get(r)) { (Bool.True {}, _) => 1/d, _ => 0 }",
        "match d { _ when (Int.is_nonzero(d), Ref.get(r)) => 1/d, _ => 0 }",
    ] {
        check(&format!("fn f(d:Int,r:Ref[Bool]) ~> Int {{ {branch} }}"));
    }
    reject(
        "fn f(b:Bool,r:Ref[when(b)]) ~> when(b) { match Ref.get(r) { _ => _ } }",
        "missing_evidence",
    );
    check("fn f(b:Bool,r:Ref[when(b)]) ~> when(b) { match Ref.get(r) { let h => _ } }");
    reject(
        "fn f(r:Ref[Int]) ~> Int { let (let d, _) = (Ref.get(r), 0); if d!=0 { 1 / Ref.get[Int](r) } else { 0 } }",
        "missing_evidence",
    );
    reject(
        "fn f(r:Ref[Int]) ~> Int { if 0 = Ref.get(r) { 0 } else { 1 / Ref.get[Int](r) } }",
        "missing_evidence",
    );
}

#[test]
fn projected_proofs_follow_the_saved_record_through_a_tuple() {
    let source = r#"
        type Divisor { pub field y: Int; pub field ok: when(y != 0); }
        fn divide(p: (: Divisor, : Int)) -> Int { p.1 / p.0.y }
        fn main() ~> (: Int, : Int, : Int) {
            let r = Ref.new(Divisor { y: 5, ok: () });
            let pair = (Ref.get(r), 10);
            let (let d, _) = (Ref.get(r), 0);
            (divide(pair), 15 / pair.0.y, 20 / d.y)
        }
    "#;
    assert_eq!(run(source), "(2, 3, 4)");
    reject(
        &source.replace("20 / d.y", "20 / Ref.get[Divisor](r).y"),
        "missing_evidence",
    );
}

#[test]
fn repacking_preserves_but_does_not_create_a_decrease() {
    check(
        "fn length(xs:List[Int]) -> Int {
        let pair = (true, xs);
        match pair { (_, List.Item {rest:let tail,...}) => 1 + length(tail), _ => 0 }
    }",
    );
    reject(
        "fn loop(xs:List[Int]) -> Int {
        match (true,xs) { (_,let same) => loop(same) }
    }",
        "purity_mismatch",
    );
}

#[test]
fn products_supply_evidence_only_on_success() {
    assert_eq!(
        run(r#"
        fn divides(n:Int,d:Int) -> Bool {
            if Int.is_nonzero(d) {n % d == 0} else {false}
        }
        static main=(divides(7,0),divides(8,2),divides(9,2));
    "#),
        "(false, true, false)"
    );
    for test in [
        "n % d == 0, Int.is_nonzero(d)",
        "Int.is_nonzero(d), n % d == 0",
        "(Int.is_nonzero(d), n % d == 0)",
    ] {
        reject(
            &format!("fn f(n:Int,d:Int) -> Bool {{ if {test} {{true}} else {{false}} }}"),
            "missing_evidence",
        );
    }
    reject(
        "fn f(d:Int) -> Int { match d { _ when (Int.is_nonzero(d), 1 / d > 0) => 1, _ => 0 } }",
        "missing_evidence",
    );
    reject(
        "fn f(d:Int) -> Type { when (Int.is_nonzero(d), 1 / d > 0) }",
        "missing_evidence",
    );
    assert_eq!(
        run("static main = { let x = 0; if (let x = 4, x == 0) { x } else { 2 } };"),
        "4"
    );
    reject(
        "fn f() -> Int {if (let x = 4, x == 4) {x} else {0}}",
        "unknown_value",
    );
    reject(
        "fn f(x:Bool)->Int {let Bool.True {}=x; 1}",
        "non_exhaustive",
    );
    reject(
        "fn f(r:Ref[Bool])->when (Ref.get(r), true) {()}",
        "effectful_index",
    );
    assert_eq!(
        run("static main = if ((), (true,), (true, (true,))) {1} else {0};"),
        "1"
    );
}
