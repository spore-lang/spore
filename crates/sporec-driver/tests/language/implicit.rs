use super::*;

fn warnings(input: &str) -> Vec<&str> {
    check(input)
        .warnings
        .into_iter()
        .filter(|w| w.code == "W_IMPLICIT_UNINFERABLE")
        .map(|w| &input[w.primary_span.unwrap().byte_range().unwrap()])
        .collect()
}

#[test]
fn diagnostics_use_byte_ranges_and_ignore_calls() {
    let source =
        "fn 颜色[深: Bool](x: Int) -> Int { if 深 { x } else { 7 } } static main = 颜色[false](4);";
    assert_eq!(warnings(source), ["深: Bool"]);
    let header = source.split("static").next().unwrap();
    assert_eq!(warnings(header), warnings(source));
    assert_eq!(run(source), "7");
    reject(
        &format!("{header} static main = 颜色(0);"),
        "ambiguous_argument",
    );
}

#[test]
fn dependency_closure_has_no_implicit_roots() {
    assert_eq!(
        warnings("fn keep[A, unused:A](item:A) -> A { item }"),
        ["unused:A"]
    );
    assert_eq!(warnings("fn none[A, b:A]() -> Int { 0 }"), ["A", "b:A"]);
    assert!(warnings("fn witness[A, a:A](p: a ~= a) -> Int { 1 }").is_empty());
    assert_eq!(
        warnings("fn map[A: Type](f[A]: A -> A) -> Int { f(4) }"),
        ["A: Type"]
    );
    assert!(warnings("fn high[E: Purity](f: () -[E]-> Int) -[E]-> Int { f() }").is_empty());
    assert_eq!(
        warnings("fn output[E: Purity]() -[E]-> Int { 0 }"),
        ["E: Purity"]
    );
}

#[test]
fn functions_fields_properties_and_methods_share_the_rule() {
    assert_eq!(
        warnings(
            "type T {method low[x:Bool]() -> Int { 0 } field apply: [y: Bool] -> Int -> Int; property reset: [z: Bool] -> Int -> Int = a => a; } fn sample[p: Bool]() -> Int { 1 }"
        ),
        ["x:Bool", "y: Bool", "z: Bool", "p: Bool"]
    );
    assert_eq!(
        warnings("fn read(rule[mode:Bool]: Int -> Int) { rule[true](12) }"),
        ["mode:Bool"]
    );
}

#[test]
fn reduction_and_shadowing_determine_which_indices_remain() {
    assert_eq!(
        warnings(
            "static F: [X:Type] -> Type = [Y] => List[Y]; static Const: [A:Type] -> Type = [Z] => Int; axiom static Abstract:[V: Type] -> Type; fn unused[Q:Type]() -> Type {Int}"
        ),
        ["A:Type", "Q:Type"]
    );
    assert_eq!(
        warnings("static group: [X: Type, Y: Type] -> Type = [Y, X] => List[X];"),
        ["X: Type"]
    );
    assert_eq!(
        warnings(
            "type Store {pub field t: Type; as type = t; } fn look[m: Store](x:m)->m {x} type Mark[s: Store]; fn use[s: Store](x:Mark[s])->Int {0}"
        ),
        ["m: Store"]
    );
    assert!(warnings("fn opaque[b: Bool](f: Bool -> Type, v: f(b)) -> Int {0}").is_empty());
}

#[test]
fn expected_implicit_arrow_introduces_an_abstraction() {
    assert_eq!(
        run("static id: [X] -> X -> X = a => a; static main = id(333);"),
        "333"
    );
    assert_eq!(
        run("static f: [n: Int] -> Int = n + 2; static main = f[5];"),
        "7"
    );
}

#[test]
fn inference_collects_constraints_before_selecting_a_minimum() {
    let prefix = "fn once() ~> Int { 1 }";
    for inputs in [
        "a: () -[E \\/ F]-> Int, b: () -[F]-> Int",
        "a: () -[F]-> Int, b: () -[E \\/ F]-> Int",
    ] {
        let s = format!(
            "{prefix} fn both[E: Purity, F: Purity]({inputs}) -[E \\/ F]-> Int {{ a() + b() }} fn use() ~> Int {{both(once,once)}}"
        );
        check(&s);
    }
    reject(
        "fn once() ~> Int { 1 } fn both[E: Purity, F: Purity](a: () -[E \\/ F]-> Int) -[E \\/ F]-> Int { a() } fn main() ~> Int {both(once)}",
        "ambiguous_purity",
    );
}

#[test]
fn later_operands_can_constrain_earlier_holes() {
    assert_eq!(
        run("fn get[A, x: A]() -> A {x} static main = get[_, 3]();"),
        "3"
    );
    assert_eq!(
        run("fn get[A, x: A]() -> A {x} static main = get[_, true]();"),
        "true"
    );
    reject(
        "fn get[A, x: A]() -> A {x} static main = get[Int, true]();",
        "type_mismatch",
    );
    assert_eq!(
        run("fn apply[A,B](k:A -> B,x:A) -> B {k(x)} static main=apply(a=>a + 3, 4);"),
        "7"
    );
}

#[test]
fn a_missing_constraint_can_be_a_value_type() {
    let f = "type Color[flag:Bool]; fn f[flag](x:Color[flag])->Bool { flag }";
    assert_eq!(
        check(f).signatures["f"].to_string(),
        "[flag: Bool] -> Color[flag] -> Bool"
    );
    assert_eq!(
        run("fn keep[k]() -> Bool {k} static main = keep[true]();"),
        "true"
    );
    reject("fn unknown[t](x:Int) -> Int {x}", "ambiguous_input");
}

// Compute the least assignment independently by intersecting all valid
// assignments, then check whether the intersection itself is a model.
#[test]
fn callback_joins_agree_with_all_two_variable_assignments() {
    // Each formal and assignment is a two-bit mask with E at bit 0.
    let names = ["pure", "io"];
    let variables = ["Pure", "E", "F", r"E \/ F"];
    for (a, u) in variables.iter().enumerate() {
        for (b, v) in variables.iter().enumerate() {
            if a | b != 3 {
                continue;
            }
            for (x, f) in names.iter().enumerate() {
                for (y, g) in names.iter().enumerate() {
                    let solves = |i: usize| (x == 0 || i & a != 0) && (y == 0 || i & b != 0);
                    let least = (0..4).filter(|&i| solves(i)).fold(3, |m, i| m & i);
                    let src = format!(
                        r#"
                        fn pure() -> Int {{ 1 }} fn io() ~> Int {{ 2 }}
                        fn route[E: Purity, F: Purity](u: () -[{u}]-> Int, v: () -[{v}]-> Int)
                            -[E \/ F]-> Int {{ u() + v() }}
                        fn use() {{ route({f}, {g}) }}"#
                    );
                    if (0..4).all(|i| !solves(i)) {
                        assert!(
                            CheckedFiles::from_sources(vec![source_file("input.sp", &src)])
                                .is_err(),
                            "{src}"
                        );
                    } else if solves(least) {
                        let expected = if least == 0 { "() -> Int" } else { "() ~> Int" };
                        assert_eq!(check(&src).signatures["use"].to_string(), expected, "{src}");
                    } else {
                        reject(&src, "ambiguous_purity");
                    }
                }
            }
        }
    }
}
