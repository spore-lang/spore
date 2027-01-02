#![cfg(unix)]

#[path = "support/cache.rs"]
mod cache;

use std::{fs, path::Path, process::Command};

const COMPILER: &str = env!("CARGO_BIN_EXE_sporec");

#[test]
fn byte_maps_preserve_aliases_captures_and_strict_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        import numeric;
        import os;
        open static Chunk = List[os.Byte];
        fn expand(xs: List[Byte]) -> List[Byte] {
            let a = List.append[Byte](xs, xs);
            let b = List.append[Byte](a, a);
            let c = List.append[Byte](b, b);
            List.append[Byte](c, c)
        }
        fn first(xs: List[Byte]) -> List[Byte] {
            match xs {
                List.Item { value: let x, ... } => [x, 2u8],
                List.Empty {} => [],
            }
        }
        fn inputs(log: Ref[Int]) ~> List[Chunk] {
            Ref.set(log, Ref.get(log) + 1);
            let big = expand(expand(expand([1u8, 2u8, 3u8, 4u8])));
            [big, big, big, big]
        }
        fn main() ~> (: List[Chunk], : List[Chunk], : Int) {
            let log = Ref.new(0);
            let closed = List.parallel_map[List[Byte], List[Byte]](first, inputs(log));
            let n = Ref.get(log);
            let captured = List.parallel_map[Chunk, Chunk](x => if n == 1 { first(x) } else { [] }, inputs(log));
            (closed, captured, Ref.get(log))
        }
        "#,
    );
    assert_eq!(output.matches("List[Chunk].Item").count(), 8);
    assert!(output.ends_with(", 2)\n"));
}

#[test]
fn managed_code_agrees_with_the_evaluator_after_removing_the_input() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = r#"
        type Expr {
            cases {
                Literal { pub field n: Int; }
                Sub { pub field x: Expr; pub field y: Expr; }
            }
        }
        fn eval(e: Expr) -> Int {
            match e {
                Expr.Literal { n: let x } => x,
                Expr.Sub { x: let a, y: let b } => eval(a) - eval(b),
            }
        }
        fn increase(by: Int) -> (Int -> Int) { x => by + x }
        type Rectangle {
            pub field width: Int;
            pub field height: Int;
            pub property area: Int = width * height;
        }
        type Square <: Rectangle {
            pub field side: Int;
            pub property width: Int = side;
            pub property height: Int = side;
        }
        fn main() -> (: Int, : List[Int], : Int, : Bool, : Int) {
            let f = increase(18446744073709551616);
            let e = Expr.Sub { x: Expr.Literal { n: 1 }, y: Expr.Literal { n: 42 } };
            let x = eval(e);
            let square = Square { side: 3 };
            let text = "a🤖中";
            let n = List.induct[Scalar](_ => Int, 0, (c, _, rest) => Scalar.to_int(c) + 2 * rest, Str.scalars(text));
            (x, [f(x), x % -3], square.area, text == "a🤖中", n)
        }
    "#;
    compare(root, source);
}

#[test]
fn field_projection_keeps_inherited_refinements_and_skips_unrelated_methods() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type Chain {
            cases { More { field tail: Chain; } End; }
            pub method next() -> Chain {
                match self { Chain.More { tail: let rest } => rest, _ => self }
            }
        }
        type Cell { pub field next: Chain; }
        type Deferred <: Cell {
            pub field current: Chain;
            pub property next: Chain = match current {
                Chain.More { tail: let item } => item,
                _ => current,
            };
        }
        type Base {
            pub field next: Int;
            pub method read() -> Int { next }
        }
        type Fixed <: Base {
            pub field data: List[Int];
            pub property next: Int = match data {
                List.Item { value: let n, ... } => n,
                _ => 0,
            };
        }
        type Leaf <: Fixed;
        fn main() -> (: Int, : Int) {
            (Base { next: 42 }.read(), Leaf { data: [17] }.read())
        }
        "#,
    );
    assert_eq!(output, "(42, 17)\n");
}

#[test]
fn constructing_an_unread_refinement_does_not_require_its_axiom() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        axiom static missing: Int;
        type Base { pub field value: Int; }
        type Deferred <: Base { pub property value: Int = missing; }
        type Other { pub field value: Int; }
        fn read(a: Base, b: Other) -> Int { a.value + b.value }
        static main = (Deferred {}, read(Base { value: 2 }, Other { value: 3 }));
        "#,
    );
    assert_eq!(output, "(Deferred {}, 5)\n");
}

#[test]
fn indirect_projection_flows_through_a_container() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type Source { pub field amount: Int; }
        type Row <: Source {
            pub field data: List[Int];
            pub property amount: Int = match data {
                List.Item { value: let n, ... } => n,
                _ => 0,
            };
        }
        type Envelope { pub field item: Source; }
        fn twice(e: Envelope) -> Int { e.item.amount * 2 }
        fn apply(f: Envelope -> Int, e: Envelope) -> Int { f(e) }
        static main = apply(twice, Envelope { item: Row { data: [21] } });
        "#,
    );
    assert_eq!(output, "42\n");
}

#[test]
fn byte_array_updates_preserve_previous_values_and_mixed_compact_tails() {
    let output = compare(
        tempfile::tempdir().unwrap().path(),
        r#"
        import bytes;
        import numeric;
        static huge = 18446744073709551616;

        fn capacity(n: Int) -> Int {
            match ByteArray.new(n) {
                Option.None {} => -1,
                Option.Some { value: let b } => ByteArray.length(b),
            }
        }

        fn decode(result: Option[ByteArray]) -> Int {
            match result {
                Option.None {} => -1,
                Option.Some { value: let bytes } =>
                    List.fold_left[Byte, Int]((n, b) => 256 * n + numeric.U8.to_int(b), 0, ByteArray.to_list(bytes)),
            }
        }

        fn main() -> (: Int, : Int, : Int, : Int, : Bool, : Int, : Int, : Int, : Int, : Int) {
            match ByteArray.new(4) {
                Option.None {} => (-1, -1, -1, -1, false, -1, -1, -1, -1, -1),
                Option.Some { value: let b0 } => {
                    let original = ByteArray.slice(b0, 0, 4);
                    match bytes.write_u32_le(b0, 0, 67305985u32) {
                        Option.None {} => (-1, -1, -1, -1, false, -1, -1, -1, -1, -1),
                        Option.Some { value: let b1 } => {
                            let snapshot = ByteArray.slice(b1, 0, 4);
                            let get = match snapshot {
                                Option.Some { value: let bytes } => Array.from_list[Byte](ByteArray.to_list(bytes)).get_or,
                                _ => Array.from_list[Byte]([]).get_or,
                            };
                            let shifted = match ByteArray.slice(b1, 1, 3) {
                                Option.Some { value: let tail } =>
                                    ByteArray.write(b1, 0, tail),
                                _ => Option[ByteArray].None {},
                            };
                            match shifted {
                                Option.None {} => (-1, -1, -1, -1, false, -1, -1, -1, -1, -1),
                                Option.Some { value: let b2 } => {
                                    let first = decode(ByteArray.slice(b2, 0, 1));
                                    let replaced = match ByteArray.to_list(b1) {
                                        List.Item { rest: let tail, ... } =>
                                            ByteArray.write(b2, 0, ByteArray.from_list(List[Byte].Item { value: 9u8, rest: tail })),
                                        _ => Option[ByteArray].None {},
                                    };
                                    match replaced {
                                        Option.None {} => (-1, -1, -1, -1, false, -1, -1, -1, -1, -1),
                                        Option.Some { value: let b3 } => {
                                            let ok = if first == 2,
                                                numeric.U8.to_int(get(0, 0u8)) == 1,
                                                numeric.U8.to_int(get(huge, 7u8)) == 7 { true } else { false };
                                            (capacity(-1), capacity(huge), capacity(0), decode(original), ok,
                                             decode(snapshot), decode(ByteArray.slice(b3, 0, 4)),
                                             decode(ByteArray.slice(b3, 1, 2)), decode(ByteArray.slice(b3, 4, 0)),
                                             decode(ByteArray.slice(b3, 1, huge)))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        "#,
    );
    assert_eq!(
        output,
        "(-1, -1, 0, 0, true, 16909060, 151126788, 515, 0, -1)\n"
    );
}

#[test]
fn byte_array_cow_chain_preserves_aliases_and_roundtrips_codecs() {
    let output = compare(
        tempfile::tempdir().unwrap().path(),
        r#"
        import bytes;
        import numeric;

        fn step(arr: ByteArray, left: Nat, i: Int) -> ByteArray {
            match left {
                Nat.Zero {} => arr,
                Nat.Succ { previous: let prev } =>
                    match ByteArray.set(arr, i % 16, numeric.U8.from_int_wrap(i)) {
                        Option.Some { value: let next } => step(next, prev, i + 1),
                        Option.None {} => arr,
                    },
            }
        }

        fn main() -> (: Bool, : Int, : Int) {
            match (ByteArray.new(16), Int.to_nat(64)) {
                (Option.Some { value: let initial }, Option.Some { value: let n }) => {
                    let updated = step(initial, n, 0);
                    let pushed = ByteArray.push(updated, 0xffu8);
                    match bytes.write_f64_be(pushed, 0, 3.5f64) {
                        Option.None {} => (false, -1, -1),
                        Option.Some { value: let encoded } => match bytes.read_f64_be(encoded, 0) {
                            Option.Some { value: let d } => (
                                numeric.F64.same(d, 3.5f64),
                                ByteArray.length(initial),
                                ByteArray.length(encoded),
                            ),
                            Option.None {} => (false, -1, -1),
                        }
                    }
                },
                _ => (false, -1, -1),
            }
        }
        "#,
    );
    assert_eq!(output, "(true, 16, 17)\n");
}

#[test]
fn byte_array_slices_render_with_the_callers_byte_alias() {
    let output = compare(
        tempfile::tempdir().unwrap().path(),
        r#"
        import os;
        fn main() -> Option[List[os.Byte]] {
            let data = ByteArray.from_list([1u8, 0u8, 2u8]);
            match ByteArray.slice(data, 1, 1) {
                Option.None {} => Option[List[os.Byte]].None {},
                Option.Some { value: let b } => Option[List[os.Byte]].Some { value: ByteArray.to_list(b) },
            }
        }
        "#,
    );
    assert!(output.starts_with("Option[List[os.Byte]].Some { value: List[os.Byte].Item"));
}

#[test]
fn runtime_and_source_byte_lists_share_the_callers_alias_in_one_result() {
    let output = compare(
        tempfile::tempdir().unwrap().path(),
        r#"
        import os;
        fn main() -> (: Option[List[os.Byte]], : Option[List[os.Byte]]) {
            let actual = match ByteArray.new(1) {
                Option.None {} => Option[List[Byte]].None {},
                Option.Some { value: let b } => Option[List[Byte]].Some { value: ByteArray.to_list(b) },
            };
            let rebuilt = match actual {
                Option.Some { value: List.Item { value: let byte, ... } } =>
                    Option[List[Byte]].Some { value: [byte] },
                _ => Option[List[Byte]].Some { value: [] },
            };
            (actual, rebuilt)
        }
        "#,
    );
    let item = "Option[List[os.Byte]].Some { value: List[os.Byte].Item { value: 0u8, rest: List[os.Byte].Empty {} } }";
    assert_eq!(output, format!("({item}, {item})\n"));
}

#[test]
fn byte_array_field_updates_preserve_later_siblings_guards_and_captures() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        import bytes;
        type State { field data: ByteArray; field sum: Int; }
        fn original(s: State) -> Bool {
            ByteArray.same(s.data, ByteArray.from_list([1u8, 2u8]))
        }
        fn update(s: State) -> Int {
            let current = s.data;
            match bytes.write_u16_le(current, 0, 0x0403u16) {
                Option.Some { value: let next } => if Option.Some { value: 0x0304u16 } = bytes.read_u16_be(next, 0) {
                    s.sum + 1
                } else { -1 },
                _ => -2,
            }
        }
        fn guard(s: State) -> Bool {
            if Option.Some { value: let next } = ByteArray.set(s.data, 1, 5u8),
            Option.Some { value: 2u8 } = ByteArray.get(s.data, 1) {
                ByteArray.same(next, ByteArray.from_list([1u8, 5u8]))
            } else { false }
        }
        fn capture(s: State) -> Bool {
            let old = () => original(s);
            let next = ByteArray.push(s.data, 3u8);
            if ByteArray.length(next) == 3 { old() } else { false }
        }
        fn share(s: State) -> Bool {
            let n = update(s);
            if n == 42 { original(s) } else { false }
        }
        fn fresh() -> State { State { data: ByteArray.from_list([1u8, 2u8]), sum: 41 } }
        fn main() -> (: Int, : Bool, : Bool, : Bool) {
            (update(fresh()), guard(fresh()), capture(fresh()), share(fresh()))
        }
    "#,
    );
    assert_eq!(output, "(42, true, true, true)\n");
}

#[test]
fn byte_array_range_and_word_failures_return_none_without_mutating() {
    let output = compare(
        tempfile::tempdir().unwrap().path(),
        r#"
        import bytes;
        fn is_some(x: Option[ByteArray]) -> Bool {
            match x {
                Option.Some { ... } => true,
                Option.None {} => false,
            }
        }
        fn main() -> (: Bool, : Bool, : Bool, : Bool, : Bool, : Option[List[Byte]]) {
            match ByteArray.new(4) {
                Option.None {} =>
                    (false, false, false, false, false, Option[List[Byte]].None {}),
                Option.Some { value: let b0 } => match bytes.write_u32_le(b0, 0, 4294967295u32) {
                    Option.None {} =>
                        (false, false, false, false, false, Option[List[Byte]].None {}),
                    Option.Some { value: let b1 } => (
                        true,
                        is_some(ByteArray.write(b1, 3, ByteArray.from_list([0u8, 1u8]))),
                        is_some(ByteArray.write(b1, 4, ByteArray.from_list([]))),
                        is_some(ByteArray.write(b1, 5, ByteArray.from_list([]))),
                        is_some(bytes.write_u32_le(b1, 1, 0u32)),
                        match ByteArray.slice(b1, 3, 1) {
                            Option.None {} => Option[List[Byte]].None {},
                            Option.Some { value: let b } => Option[List[Byte]].Some { value: ByteArray.to_list(b) },
                        }
                    ),
                },
            }
        }
        "#,
    );
    assert_eq!(
        output,
        "(true, false, true, false, false, Option[List[Byte]].Some { value: List[Byte].Item { value: 255u8, rest: List[Byte].Empty {} } })\n"
    );
}

#[test]
fn left_fold_preserves_captures_empty_input_and_record_state() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type State { pub field n: Int; }
        fn scan(base: Int, xs: List[Int]) -> Int {
            let fold = List.fold_left[Int, State];
            fold((s, x) => State { n: base * s.n + x }, State { n: 4 }, xs).n
        }
        fn main() -> (: Int, : Int, : Int) {
            (scan(10, []), scan(10, [3, 2, 1]), List.length[Int]([1, 2]))
        }
    "#,
    );
    assert_eq!(output, "(4, 4321, 2)\n");
}

#[test]
fn string_scalar_tails_survive_mapping_to_integers_and_arrays() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn drop_first(xs: List[Scalar]) -> List[Scalar] {
            match xs {
                List.Item { rest: let tail, ... } => tail,
                _ => [],
            }
        }
        fn main() -> (: List[Scalar], : List[Scalar], : List[Int], : Int, : Int, : Int, : Int) {
            let xs = Str.scalars("é中🤖");
            let tail = drop_first(xs);
            let last = drop_first(tail);
            let prefixed = List[Int].Item { value: 7, rest: List.map[Scalar, Int](Scalar.to_int, tail) };
            let sum = List.fold_left[Int, Int]((acc, c) => acc + c, 0, prefixed);
            let suffixes = List.induct[Scalar](_ => Int, 0, (_, suffix, n) => n + List.length[Scalar](suffix), xs);
            let get = Array.from_list[Int](prefixed).get_or;
            (last, Str.scalars(""), prefixed, sum, suffixes, List.length[Scalar](tail), get(2, -1))
        }
        "#,
    );
    assert_eq!(
        output,
        "(List[Scalar].Item { value: Scalar(129302), rest: List[Scalar].Empty {} }, List[Scalar].Empty {}, List[Int].Item { value: 7, rest: List[Int].Item { value: 20013, rest: List[Int].Item { value: 129302, rest: List[Int].Empty {} } } }, 149322, 3, 2, 129302)\n"
    );
}

#[test]
fn arrays_preserve_order_captures_bounds_and_strict_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn shift(n: Int) -> (Int -> Int) { x => x + n }
        fn tick(r: Ref[Int]) ~> Int { Ref.set(r, Ref.get(r) + 1); Ref.get(r) }
        fn main() ~> (: Int, : Int, : Int, : Int, : Int, : Int, : Int, : Int) {
            let r = Ref.new(0);
            let xs = Array.from_list[Int]([tick(r), tick(r)]);
            let fs = Array.from_list[Int -> Int]([shift(11), shift(20)]);
            let get = xs.get_or;
            (xs.length, get(0, tick(r)), get(1, 0), get(-1, 7),
             get(18446744073709551616, 8), get(2, 9), fs.get_or(1, shift(0))(22), Ref.get(r))
        }
        "#,
    );
    assert_eq!(output, "(2, 1, 2, 7, 8, 9, 42, 3)\n");
}

#[test]
fn array_getters_preserve_aliases_and_user_defined_indexing() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type Shadow {
            pub fn index[A: Type](xs: List[A]) -> ((Int, A) -> A) {
                (i, d) => if i == 0 { d } else { List.fold_left[A, A]((_, x) => x, d, xs) }
            }
        }
        fn main() ~> (: Int, : Int, : Int, : Int) {
            let a = Ref.new(1);
            let b = Ref.new(2);
            let get = Array.from_list[Ref[Int]]([a, a, b]).get_or;
            Ref.set(get(0, b), 8);
            Ref.set(get(9, b), 13);
            let custom = Array[Int] { length: 2, get_or: Shadow.index[Int]([4, 9]) };
            (Ref.get(get(1, b)), Ref.get(get(2, a)), custom.get_or(0, 10), custom.get_or(2, 30))
        }
        "#,
    );
    assert_eq!(output, "(8, 13, 10, 9)\n");
}

#[test]
fn repeated_literal_globals_keep_fresh_references_independent() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type Key { pub field index: Int; pub field label: Str; }
        type Row { pub field key: Key; pub field enabled: Bool; }
        static initial = Row {
            key: Key { index: 18446744073709551616, label: "雪" },
            enabled: Bool.True {},
        };
        fn fresh() ~> Ref[Row] { Ref.new(initial) }
        fn main() ~> (: Int, : Str, : Bool, : Bool) {
            let a = fresh();
            let b = fresh();
            Ref.set(a, Row { key: initial.key, enabled: false });
            (Ref.get(b).key.index, initial.key.label, Ref.get(a).enabled, Ref.get(b).enabled)
        }
        "#,
    );
    assert_eq!(output, "(18446744073709551616, \"雪\", false, true)\n");
}

#[test]
fn global_functions_keep_calls_and_level_specializations_independent() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn fresh() ~> (() ~> Int) {
            let r = Ref.new(0);
            () => { Ref.set(r, Ref.get(r) + 1); Ref.get(r) }
        }
        fn@<i> level() -> Type@<i+1> { Type@<i> }
        fn main() ~> (: Int, : Int, : Int, : Type@<1>, : Type@<3>) {
            let a = fresh();
            let b = fresh();
            (a(), a(), b(), level@<0>(), level@<2>())
        }
        "#,
    );
    assert_eq!(output, "(1, 2, 1, Type@<0>, Type@<2>)\n");
}

#[test]
fn forwarded_levels_keep_shifts_joins_and_constant_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type@<u> Mark;
        fn@<u> mark() -> Mark@<u> { Mark@<u> {} }
        fn@<i, j> levels() -> (: Mark@<i>, : Mark@<i + 1>, : Mark@<i \/ j>, : Mark@<i \/ 3>) {
            (mark@<i>(), mark@<i + 1>(), mark@<i \/ j>(), mark@<i \/ 3>())
        }
        static main = (levels@<1, 4>(), levels@<5, 0>());
        "#,
    );
    assert_eq!(
        output,
        concat!(
            "((Mark@<1> {}, Mark@<2> {}, Mark@<4> {}, Mark@<3> {}), ",
            "(Mark@<5> {}, Mark@<6> {}, Mark@<5> {}, Mark@<5> {}))\n"
        )
    );
}

const NUMERIC_PROGRAM: &str = r#"
        import bytes;
        import numeric;
        static I = numeric.I8;
        static U = numeric.U32;
        static F = numeric.F32;
        static D = numeric.F64;
        fn decode(x: I) -> U {
            match I.to_unsigned_bits(x) { 128u8 => U.max, _ => 0u32 }
        }
        fn reads(b0: ByteArray) -> Bool {
            match bytes.write_u64_be(b0, 0, 0x3ff0000000000000u64) {
                Option.None {} => false,
                Option.Some { value: let b } =>
                    if Option.Some { value: 0x3ff0u16 } = bytes.read_u16_be(b, 0),
                       Option.Some { value: let word } = bytes.read_u32_be(b, 0),
                       Option.Some { ... } = bytes.read_u64_be(b, 0),
                       Option.None {} = bytes.read_f32_le(b, 5),
                       Option.Some { value: let d } = bytes.read_f64_be(b, 0) {
                        match U.from_le_bytes(U.to_le_bytes(word)) {
                            Option.Some { value: 0x3ff00000u32 } => D.same(d, 1.0f64),
                            _ => false,
                        }
                    } else { false },
            }
        }
        fn main() -> (: U, : I, : Rat, : F, : D, : Bool) {
            let ok = match ByteArray.new(8) {
                Option.Some { value: let b } => reads(b),
                Option.None {} => false,
            };
            (decode(I.min), I.min, 1.25, -0.0f32, 1.0f64, ok)
        }
        "#;

#[test]
fn numeric_constants_patterns_and_typed_reads_survive_standalone_linking() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(dir.path(), NUMERIC_PROGRAM);
    assert_eq!(
        output,
        "(4294967295u32, -128i8, Rat(5/4), numeric.F32.from_bits(2147483648u32), numeric.F64.from_bits(4607182418800017408u64), true)\n"
    );
}

#[test]
fn managed_key_tracks_numeric_values_and_patterns_independently_of_spelling() {
    use sporec_driver::{CheckedFiles, Host};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.sp");
    let key = |source: &str| {
        fs::write(&path, source).unwrap();
        let checked = CheckedFiles::check(&[path.to_str().unwrap()]).unwrap();
        checked.native(Host::Pure).unwrap().key().unwrap()
    };
    let original = key(NUMERIC_PROGRAM);
    assert!(original == key(&NUMERIC_PROGRAM.replace("1.25", "1.250")));
    for (from, to) in [
        ("-0.0f32", "0.0f32"),
        ("128u8", "127u8"),
        ("1.25", "1.5"),
        ("0x3ff0u16", "0x3fe0u16"),
    ] {
        assert!(
            original != key(&NUMERIC_PROGRAM.replace(from, to)),
            "{from}"
        );
    }
}

#[test]
fn integer_operations_preserve_order_refinements_and_function_values() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn mark(r: Ref[Int], n: Int) ~> Int {
            Ref.set(r, Ref.get(r) * 10 + n);
            n
        }
        fn apply(f: (Int, Int) -> Int, a: Int, b: Int) -> Int { f(a, b) }
        fn id[T: Type](x: T) -> T { x }
        fn quotient(x: Int, d: Int.NonZero) -> Int { x / d }
        fn main() ~> (: Int, : Int, : Int, : Int, : Int, : Int, : Bool, : Bool, : Bool, : Bool, : Bool, : Int) {
            let r = Ref.new(0);
            let x = mark(r, 1) - (mark(r, 2) * mark(r, 3));
            let y = id[Int](mark(r, 4)) + mark(r, 5);
            let n = 18446744073709551617;
            (x, y, apply(Int.subtract, 3, 7), n * n, quotient(-11, -3), -11 % -3,
             x < y, y <= y, x > y, x >= x, n == y, Ref.get(r))
        }
        "#,
    );
    assert_eq!(
        output,
        "(-5, 9, -4, 340282366920938463500268095579187314689, 4, 1, true, true, false, true, false, 12345)\n"
    );
}

#[test]
fn induction_preserves_predecessors_lazy_subtrees_and_path_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn parts(i: Int) -> Nat { Int.induct(_ => Nat, n => n, n => n, i) }
        fn pred(n: Nat) -> Nat {
            match n { Nat.Zero {} => n, Nat.Succ { previous: let k } => k }
        }
        fn Args(b: Bool) -> Type { when (b) }
        static Tree = WellFoundedTree[Bool, Args];
        static leaf: Tree = WellFoundedTree[Bool, Args].Node { label: false, children: e => match e {} };
        static root: Tree = WellFoundedTree[Bool, Args].Node { label: true, children: _ => leaf };
        fn size(b: Bool, children: Args(b) -> Tree, step: Args(b) -> Int) -> Int {
            if b { 1 + step(()) } else { 1 }
        }
        fn main() -> (: Nat, : Int, : Int, : Int, : Int, : Int, : Int) {
            let n = parts(-18446744073709551618);
            let digits = Nat.induct(_ => Int, 7, (k, v) => 10 * v + Int.of_nat(k), parts(3));
            let p = Path.transport_refl[Int, 0](_ => Int, digits);
            let q = Path.induct_refl[Int, 0]([x] => _ => Int, 9);
            let height = WellFoundedTree.induct[Bool, Args](_ => Int, size, root);
            (pred(parts(-3)), Int.neg_succ(pred(n)), Int.of_nat(n * parts(2)),
             p@0, q@1, height, Id.to_path(refl(digits))@1)
        }
        "#,
    );
    assert_eq!(
        output,
        "(Nat.Succ { previous: Nat.Zero {} }, -18446744073709551617, 36893488147419103234, 7012, 9, 2, 7012)\n"
    );
}

#[test]
fn erased_constructors_use_the_result_type_without_replaying_initializers() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type Box[A: Type] { pub field items: List[A]; }
        fn boxed[erased A: Type](x: A) -> Box[A] { Box[A] { items: [x] } }
        type@<u> M;
        fn@<u> marker() -> M@<u> { M@<u> {} }
        type Pack { cases { Make[A: Type@<0>] { pub field item: List[A]; } } }
        fn nil[erased A: Type]() -> List[A] { [] }
        fn@<u> make() -> Pack { Pack.Make[M@<u>] { item: nil() } }
        fn main() ~> (: Box[Int], : Box[Bool], : Type@<4>, : Type@<2>, : M@<2>, : Int, : Pack, : Type@<0>) {
            let r = Ref.new(0);
            let@<u> b = { Ref.set(r, Ref.get(r) + 1); Type@<u> };
            let@<v> later = () => M@<v+1>;
            (boxed(8), boxed(true), b@<3>, b@<1>, marker@<2>(), Ref.get(r), make@<2>(), later@<5>())
        }
        "#,
    );
    assert_eq!(
        output,
        concat!(
            "(Box[Int] { items: List[Int].Item { value: 8, rest: List[Int].Empty {} } }, ",
            "Box[Bool] { items: List[Bool].Item { value: true, rest: List[Bool].Empty {} } }, ",
            "Type@<3>, Type@<1>, M@<2> {}, 1, Pack.Make[M@<2>] { item: List[M@<2>].Empty {} }, M@<6>)\n"
        )
    );
}

#[test]
fn record_fields_keep_aliases_effects_and_the_specialized_label() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type@<u> Stamp {
            pub field first: Int;
            pub field again: Int;
            pub field last: Int;
        }
        fn tick(r: Ref[Int]) ~> Int { Ref.set(r, Ref.get(r) + 1); Ref.get(r) }
        fn@<u> stamp(r: Ref[Int]) ~> Stamp@<u> {
            let n = tick(r);
            Stamp@<u> { first: n, again: n, last: tick(r) }
        }
        fn main() ~> (: Stamp@<3>, : Int) {
            let r = Ref.new(0);
            (stamp@<3>(r), Ref.get(r))
        }
        "#,
    );
    assert_eq!(output, "(Stamp@<3> { first: 1, again: 1, last: 2 }, 2)\n");
}

#[test]
fn opened_indices_remain_computable_but_are_not_extra_fields() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type Token[n: Int];
        type Some { cases { Pack[n: Int] { pub field token: Token[n]; } } }
        fn index[n: Int](t: Token[n]) -> Int { n }
        fn read(v: Some) -> Int { match v { Some.Pack { token: let t } => index(t) } }
        static item = Some.Pack[7] { token: Token[7] {} };
        type Nest[A: Type] { cases { End; More { pub field inner: Nest[List[A]]; } } }
        fn wrap[erased A: Type](x: Nest[List[A]]) -> Nest[A] { Nest[A].More { inner: x } }
        static main = (read(item), item, wrap[Int](wrap[List[Int]](Nest[List[List[Int]]].End {})));
        "#,
    );
    assert_eq!(
        output,
        "(7, Some.Pack[7] { token: Token[7] {} }, Nest[Int].More { inner: Nest[List[Int]].More { inner: Nest[List[List[Int]]].End {} } })\n"
    );
}

#[test]
fn recursive_views_erase_only_the_forgotten_field() {
    let dir = tempfile::tempdir().unwrap();
    compare(
        dir.path(),
        include_str!("../../sporec-driver/tests/language/structural-map.sp"),
    );
}

#[test]
fn empty_matches_do_not_read_erased_branch_proofs() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn absurd(erased e: Empty) -> Int { match e {} }
        fn main() -> Int {
            if h: false { let e: Empty = _; match e {} }
            else { if h: 2 < 2 { absurd(h) } else { 7 } }
        }
        "#,
    );
    assert_eq!(output, "7\n");
}

#[test]
fn native_guards_keep_observations_but_discard_failed_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn read(log: Ref[Int], n: Int) ~> Int {
            Ref.set(log, Ref.get(log) * 10 + n);
            n
        }
        fn main() ~> (: Int, : Int, : Int) {
            let log = Ref.new(0);
            let x = match read(log, 1) {
                0 when read(log, 9) > 0 => 0,
                let n when (let k = read(log, 2), n < 1, read(log, 8) > 0) => k,
                let n when (let k = read(log, 3), n > 0) => n + k,
                _ => 0
            };
            let y = match (read(log, 4), read(log, 5)) {
                (0, _) => 0,
                _ when read(log, 6) > 0 => 1,
                _ => 2
            };
            (x, y, Ref.get(log))
        }
        "#,
    );
    assert_eq!(output, "(4, 1, 1283456)\n");
}

#[test]
fn native_driver_releases_before_continuing_and_builds_the_whole_product_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("driver.sp"),
        include_str!("../../../examples/driver.sp"),
    )
    .unwrap();
    let output = compare(
        root,
        r#"
        import driver;
        import task;
        fn probe(log: Ref[Int], n: Int) ~> Bool {
            Ref.set(log, Ref.get(log) * 10 + n);
            n > 1
        }
        fn main() ~> (: Int, : Int, : List[Int], : Int) {
            let log = Ref.new(0);
            let host = driver.sequential(log);
            let action = task.Task.with_resource[Int,driver.Reply,Int](
                1, _ => driver.issue(2), _ => task.Cleanup.request[Int,driver.Reply](3)
            );
            let total = task.run(host,task { let x = await action; x + await driver.issue(4) });
            let ordered = task.run(host,task.Task.all[Int,driver.Reply,Int]([
                task.Task.done[Int,driver.Reply,Int](total), driver.issue(5)
            ]));
            let trace = Ref.new(0);
            match (probe(trace,1), (probe(trace,2),probe(trace,3))) {
                (Bool.True {}, _) => (),
                (Bool.False {}, (Bool.False {}, _)) => (),
                _ => (),
            };
            (Ref.get(log), total, ordered, Ref.get(trace))
        }
    "#,
    );
    assert_eq!(
        output,
        "(12345, 6, List[Int].Item { value: 6, rest: List[Int].Item { value: 5, rest: List[Int].Empty {} } }, 123)\n"
    );
}

#[test]
fn list_length_preserves_strict_inputs_and_counts_compact_tails() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        fn mark(log: Ref[Int]) ~> Byte {
            Ref.set(log, Ref.get(log) + 1);
            9u8
        }
        fn main() ~> (: Int, : Int, : Int, : Int) {
            let log = Ref.new(0);
            let size = List.length[Byte];
            let input = match ByteArray.new(7) {
                Option.None {} => List[Byte].Empty {},
                Option.Some { value: let buffer } => match ByteArray.slice(buffer, 2, 5) {
                    Option.None {} => List[Byte].Empty {},
                    Option.Some { value: let xs } => ByteArray.to_list(xs),
                }
            };
            let n = size(List[Byte].Item { value: mark(log), rest: input });
            (n, Ref.get(log), List.length[Scalar](Str.scalars("a葉🤖")), size([]))
        }
        "#,
    );
    assert_eq!(output, "(6, 1, 3, 0)\n");
}

fn compare(root: &Path, source: &str) -> String {
    fs::write(root.join("input.sp"), source).unwrap();
    let reference = Command::new(COMPILER)
        .current_dir(root)
        .args(["run", "input.sp"])
        .output()
        .unwrap();
    assert!(reference.status.success(), "{reference:?}");
    let build = Command::new(COMPILER)
        .current_dir(root)
        .env_clear()
        .env("PATH", "")
        .args(["build", "--managed", "input.sp", "-o", "app"])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    for path in fs::read_dir(root).unwrap() {
        let path = path.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "sp") {
            fs::remove_file(path).unwrap();
        }
    }
    let result = Command::new(root.join("app"))
        .current_dir(root)
        .env_clear()
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, reference.stdout);
    assert!(result.stderr.is_empty());
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn concurrent_checkouts_share_one_link_but_not_the_executable_or_checks() {
    use std::process::Stdio;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let build = |tree: &str, source| {
        let work = root.join(tree);
        fs::create_dir(&work).unwrap();
        fs::write(work.join("main.sp"), source).unwrap();
        Command::new(COMPILER)
            .current_dir(work)
            .env("PATH", "")
            .envs(cache::env(root, "report = true"))
            .args(["build", "--managed", "main.sp", "-o", "app"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let source = "static main = 18446744073709551616;";
    let mut misses = 0;
    for child in [build("a", source), build("b", source)] {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        misses += usize::from(String::from_utf8_lossy(&out.stderr).contains("miss managed"));
    }
    assert_eq!(misses, 1);
    let a = root.join("a/app");
    let b = root.join("b/app");
    assert_eq!(
        fs::metadata(&a).unwrap().permissions(),
        fs::metadata(&b).unwrap().permissions()
    );
    fs::write(a, "edited").unwrap();
    let out = build("c", source).wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("hit managed"));
    for path in [b, root.join("c/app")] {
        let out = Command::new(path).env_clear().output().unwrap();
        assert_eq!(out.stdout, b"18446744073709551616\n");
    }
    let bad = build(
        "bad",
        "fn broken() -> Int { 1 / 0 } static main = 18446744073709551616;",
    )
    .wait_with_output()
    .unwrap();
    assert!(!bad.status.success() && !root.join("bad/app").exists());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("missing_evidence"));
    let changed = build("changed", "static main = 42;")
        .wait_with_output()
        .unwrap();
    assert!(
        changed.status.success()
            && String::from_utf8_lossy(&changed.stderr).contains("miss managed")
    );
    assert_eq!(
        Command::new(root.join("changed/app"))
            .output()
            .unwrap()
            .stdout,
        b"42\n"
    );
}

#[test]
fn sorting_preserves_arrival_order_across_runs_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let output = compare(
        dir.path(),
        r#"
        type Job { field id: Int; field rank: Int; }
        fn job(i: Int, rank: Int) -> Job { Job { id: i, rank: rank } }
        fn sequence(descending: Bool) -> Int {
            let pending = [job(1, 2), job(2, 1), job(3, 2), job(4, 1), job(5, 2), job(6, 3), job(7, 1)];
            let sorted = List.sort_by[Job](pending, (a, b) =>
                if descending { a.rank > b.rank } else { a.rank < b.rank });
            List.fold_left[Job, Int]((n, x) => n * 10 + x.id, 0, sorted)
        }
        static main = (sequence(false), sequence(true));
        "#,
    );
    assert_eq!(output, "(2471356, 6135247)\n");
}

#[test]
fn managed_build_requires_a_valid_entry_and_proofs() {
    let dir = tempfile::tempdir().unwrap();
    for (source, reason) in [
        (
            "fn main(x: Int) -> Int { x }",
            "entry must take no arguments",
        ),
        (
            "fn@<u> main() -> Type@<u+1> { Type@<u> }",
            "level arguments",
        ),
        ("static main = 1 / 0;", "missing_evidence"),
        (
            "axiom static n: Nat; static main = Int.of_nat(n);",
            "runtime axiom",
        ),
        (
            r#"
            axiom static n: Int;
            fn spin(x: Int) ~> Empty { Ref.new(x); spin(x) }
            fn main() ~> Int { match spin(n) {} }
            "#,
            "runtime axiom",
        ),
    ] {
        fs::write(dir.path().join("input.sp"), source).unwrap();
        let out = Command::new(COMPILER)
            .current_dir(dir.path())
            .args(["build", "--managed", "input.sp", "-o", "app"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{out:?}"
        );
        assert!(!dir.path().join("app").exists());
    }
}

#[test]
fn float_operations_preserve_encodings_and_canonicalize_numerical_nans() {
    for (width, fraction) in [(32, 23), (64, 52)] {
        let sign = 1u64 << (width - 1);
        let infinity = sign - (1 << fraction);
        let nan = infinity + (1 << (fraction - 1));
        let payload = infinity + 1;
        let source = format!(
            r#"
            import numeric;
            static F = numeric.F{width};
            static U = numeric.U{width};
            fn bits(x: F) -> Int {{ U.to_int(F.bits(x)) }}
            static zero = F.from_int(0);
            static neg_zero = F.negate(zero);
            static one = F.from_int(1);
            static inf = F.divide(one, zero);
            static snan = F.from_bits({payload}u{width});
            static sum = F.add(one, one);
            static square = F.multiply(sum, sum);
            static main = (
                (bits(snan), bits(F.negate(snan)), bits(F.from_bits(U.max))),
                (bits(F.add(snan, one)), bits(F.subtract(inf, inf)),
                 bits(F.sqrt(F.negate(one))), bits(F.next_up(snan))),
                (bits(inf), bits(F.next_down(inf)), bits(F.divide(one, neg_zero))),
                (bits(F.next_up(neg_zero)), bits(F.next_down(zero)),
                 bits(F.sqrt(neg_zero)), F.same(neg_zero, zero)),
                (F.is_finite(inf), F.is_finite(one), F.same(snan, snan),
                 F.lt(zero, snan), F.le(snan, inf)),
                F.same(F.subtract(F.sqrt(square), one), one)
            );
        "#
        );
        let output = compare(tempfile::tempdir().unwrap().path(), &source);
        assert_eq!(
            output,
            format!(
                "(({payload}, {}, {}), ({nan}, {nan}, {nan}, {nan}), ({infinity}, {}, {}), (1, {}, {sign}, true), (false, true, false, false, false), true)\n",
                sign | payload,
                sign | (sign - 1),
                infinity - 1,
                sign | infinity,
                sign | 1
            )
        );
    }
}

#[test]
fn float_conversions_round_large_integers_directly_to_the_target_width() {
    // One integer past the first midpoint and one before the second.
    // Both offsets disappear when the integer first rounds to binary64.
    let above = (1u128 << 100) + (1u128 << 76) + 1;
    let below = (1u128 << 100) + (3u128 << 76) - 1;
    let huge = "1".to_owned() + &"0".repeat(400);
    let source = format!(
        r#"
        import numeric;
        static F32 = numeric.F32;
        static F64 = numeric.F64;
        fn bits32(x: F32) -> Int {{ numeric.U32.to_int(F32.bits(x)) }}
        fn bits64(x: F64) -> Int {{ numeric.U64.to_int(F64.bits(x)) }}
        fn direct(x: Int) -> Int {{ bits32(F32.from_int(x)) }}
        fn twice(x: Int) -> Int {{ bits32(F32.from_f64(F64.from_int(x))) }}
        static main = (
            (direct({above}), direct(-{above}), direct({below}), direct(-{below})),
            (twice({above}), twice({below})),
            (bits64(F64.from_int(9007199254740993)), bits64(F64.from_int(9007199254740995))),
            (direct({huge}), bits64(F64.from_int(-{huge}))),
            (bits32(F32.from_f64(F64.from_bits(numeric.U64.max))), bits64(F64.from_f32(F32.from_bits(numeric.U32.max))))
        );
    "#
    );
    let output = compare(tempfile::tempdir().unwrap().path(), &source);
    let base = (127u32 + 100) << 23;
    let next = base + 1;
    let negative = next | (1 << 31);
    let wide = (1023u64 + 53) << 52;
    assert_eq!(
        output,
        format!(
            "(({next}, {negative}, {next}, {negative}), ({base}, {}), ({wide}, {}), ({}, {}), ({}, {}))\n",
            base + 2,
            wide + 2,
            f32::INFINITY.to_bits(),
            f64::NEG_INFINITY.to_bits(),
            0x7fc0_0000u32,
            0x7ff8_0000_0000_0000u64
        )
    );
}
