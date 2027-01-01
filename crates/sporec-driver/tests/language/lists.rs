use super::*;

#[test]
fn a_tested_call_keeps_its_computed_fields_and_its_own_saved_input() {
    let known = "fn carry(xs: List[Int]) -> List[Int] { xs }
        fn proof() -> (carry([7]) ~= [7]) {
            match carry([7]) {
                List[Int].Item { value: let x, rest: let tail } =>
                    refl(List[Int].Item { value: x, rest: tail }),
                _ => refl([7]),
            }
        }";
    check(known);
    reject(&known.replace("value: x,", "value: 8,"), "type_mismatch");

    let saved = "fn view(xs: List[Int]) -> List[Int] { xs }
        fn use[C: List[Int] -> Type@<0>](r: Ref[List[Int]], k: (v: List[Int]) -> C(v)) ~> Bool {
            let xs = Ref.get(r);
            match view(xs) {
                List[Int].Item { value: let x, rest: let tail } => {
                    let ys = xs;
                    let _: C(view(ys)) = k(List[Int].Item { value: x, rest: tail });
                    true
                },
                _ => false,
            }
        }";
    check(saved);
    reject(
        &saved.replace("ys = xs", "ys = Ref.get(r)"),
        "type_mismatch",
    );
}

#[test]
fn map_keeps_positions_and_requires_a_pure_callback() {
    check(
        r#"
        static kinds = List.map[Bool, Type@<0>](b => if b { Int } else { Str }, [true, false]);
        static first: Array.from_list[Type@<0>](kinds).get_or(0, Bool) ~= Int = refl(Int);
        static none: List.length[Int](List.map[Str, Int](_ => 1, [])) ~= 0 = refl(0);
        "#,
    );
    assert_eq!(
        run(r#"
            fn render(n: Int) -> Int {
                let map = List.map[Bool, Int];
                let xs = map(b => if b { n } else { 0 }, [true, true, false]);
                List.fold_left[Int, Int]((a, x) => 10 * a + x, 0, xs)
            }
            static main = render(7);
        "#),
        "770"
    );
    reject(
        "fn effect(x: Int) ~> Int { x } static bad = List.map[Int, Int](effect, [1]);",
        "type_mismatch",
    );
}

#[test]
fn parallel_map_has_the_same_pure_definition_for_any_element_types() {
    check(
        r#"
        fn same[X: Type, Y: Type](step: X -> Y, xs: List[X]) -> (
            List.parallel_map[X, Y](step, xs) ~= List.map[X, Y](step, xs)
        ) { refl(List.map[X, Y](step, xs)) }
        "#,
    );
    reject(
        "fn write(xs: List[Byte]) ~> List[Byte] { xs }
         static bad = List.parallel_map[List[Byte], List[Byte]](write, [[1u8]]);",
        "type_mismatch",
    );
    reject(
        r#"
        import os;
        fn observe(fs: os.FileRead) ~> List[Byte] {
            let _path = os.current_dir(fs);
            []
        }
        fn main(fs: os.FileRead) ~> List[List[Byte]] {
            List.parallel_map[List[Byte], List[Byte]](
                xs => List.append[Byte](xs, observe(fs)), [[1u8]]
            )
        }
        "#,
        "type_mismatch",
    );
}

#[test]
fn array_indexing_computes_on_known_inputs_and_respects_the_element_type() {
    check(
        r#"
        static xs = Array.from_list[Int]([4, 8]);
        static hit: xs.get_or(1, 0) ~= 8 = refl(8);
        static past: xs.get_or(2, 3) ~= 3 = refl(3);
        static empty: Array.from_list[Int]([]).get_or(0, 9) ~= 9 = refl(9);
        static kinds = Array.from_list[Type@<0>]([Int, Bool]);
        static ty: kinds.get_or(0, Bool) ~= Int = refl(Int);
        "#,
    );
    reject("static xs: Array[Int] = [1, 2];", "type_mismatch");
    reject(
        "static bad = Array.from_list[Int]([1]).get_or(0, false);",
        "type_mismatch",
    );
}

#[test]
fn folds_keep_order_and_the_initial_state() {
    assert_eq!(
        run(r#"
            fn digit(acc: Int, x: Int) -> Int { 10 * acc + x }
            static xs = List.append[Int]([1, 2], [3]);
            static main = (
                List.fold_left[Int, Int](digit, 4, xs),
                List.fold_right[Int, Int]((x, acc) => digit(acc, x), 4, xs),
                List.fold_left[Int, Int](digit, 4, []),
                List.fold_right[Int, Int](digit, 4, [])
            );
        "#),
        "(4123, 4321, 4, 4)"
    );
}

#[test]
fn split_input_carries_state_across_chunks_in_only_one_order() {
    let program = r#"
        fn digit(acc: Int, x: Int) -> Int { 10 * acc + x }
        fn scan(acc: Int, xs: List[Int]) -> Int { List.fold_left[Int, Int](digit, acc, xs) }
        fn split(s: Int, xs: List[Int], ys: List[Int]) -> (
            scan(s, List.append[Int](xs, ys)) ~= scan(scan(s, xs), ys)
        ) { List.fold_left_append[Int, Int](digit, s, xs, ys) }
    "#;
    check(program);
    reject(
        &program.replace("scan(scan(s, xs), ys)", "scan(scan(s, ys), xs)"),
        "type_mismatch",
    );
}

#[test]
fn unfolding_a_recursive_match_cannot_capture_an_earlier_element() {
    let definition = "fn rotate(xs: List[Int], a: Int, b: Int) -> Int {
        match xs {
            List[Int].Empty {} => a,
            List[Int].Item { value: let v, rest: let tail } => rotate(tail, b, v),
        }
    }";
    let call = "rotate(xs, a, b)";
    let twice = "match xs {
        List[Int].Empty {} => a,
        List[Int].Item { value: let x, rest: let rest } => match rest {
            List[Int].Empty {} => b,
            List[Int].Item { value: let y, rest: let tail } => rotate(tail, x, y),
        },
    }";
    for (lhs, rhs) in [(call, twice), (twice, call)] {
        let proof = format!(
            "{definition}
             fn step(xs: List[Int], a: Int, b: Int) -> ({lhs} ~= {rhs}) {{ refl({lhs}) }}"
        );
        check(&proof);
        // On [1, 2], the correct result is 1. Rebinding x to the
        // inner y would make the following equality prove 1 ~= 2.
        reject(&proof.replace("tail, x, y", "tail, y, y"), "type_mismatch");
    }
}

#[test]
fn induction_aliases_compute_one_step_and_agree_on_an_unknown_tail() {
    let program = r#"
        fn count(xs: List[Int]) -> Int {
            List.inductor[Int](_ => Int, 0, (_, _, n) => 1 + n, xs)
        }
        fn step(xs: List[Int]) -> (
            count(List[Int].Item { value: 7, rest: xs }) ~= 1 + count(xs)
        ) { refl(1 + count(xs)) }

        static on_ints = List.induct[Int];
        fn same(xs: List[Int]) -> (
            on_ints(_ => Int, 0, (_, _, n) => 1 + n, xs) ~=
            List.induct[Int](_ => Int, 0, (_, _, n) => 1 + n, xs)
        ) { refl(count(xs)) }
    "#;
    check(program);
    reject(
        &program.replace("1 + count(xs)", "2 + count(xs)"),
        "type_mismatch",
    );
}

#[test]
fn length_counts_elements_and_every_stops_at_the_first_failure() {
    check(
        r#"
        static types = List.append[Type@<0>]([Int, Bool], []);
        static two: List.length[Type@<0>](types) ~= 2 = refl(2);
        static zero: List.length[Int]([]) ~= 0 = refl(0);
        fn stops(tail: List[Int]) -> (
            List.every[Int](List[Int].Item { value: 0, rest: tail }, x => x > 0) ~= false
        ) { refl(false) }
    "#,
    );
    assert_eq!(
        run(r#"
            fn digits(text: Str) -> Bool {
                List.every[Scalar](Str.scalars(text), c => {
                    let x = Scalar.to_int(c);
                    if x >= 48, x <= 57 { true } else { false }
                })
            }
            static main = (digits(""), digits("007"), digits("1a"), List.length[Scalar](Str.scalars("葉😀")));
        "#),
        "(true, true, false, 2)"
    );
}

#[test]
fn sort_by_reduces_statically_and_requires_a_pure_comparator() {
    check(
        r#"
        static empty: List.sort_by[Int]([], Int.lt) ~= [] = refl([]);
        static one: List.sort_by[Int]([7], Int.lt) ~= [7] = refl([7]);
        static descending: List.sort_by[Int]([1, 3, 2], Int.gt) ~= [3, 2, 1] = refl([3, 2, 1]);
        static types: List.sort_by[Type@<0>]([Int, Bool], (_, _) => false) ~= [Int, Bool] =
            refl([Int, Bool]);
        "#,
    );
    reject(
        r#"
        fn before(a: Int, b: Int) ~> Bool { a < b }
        static bad = List.sort_by[Int]([3, 2], before);
        "#,
        "type_mismatch",
    );
}
