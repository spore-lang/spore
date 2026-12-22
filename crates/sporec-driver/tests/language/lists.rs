use super::*;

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
                List.every[Int](Str.scalars(text), x => if x >= 48, x <= 57 { true } else { false })
            }
            static main = (digits(""), digits("007"), digits("1a"), List.length[Int](Str.scalars("葉😀")));
        "#),
        "(true, true, false, 2)"
    );
}
