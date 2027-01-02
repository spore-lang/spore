//! Exercise numeric primitives through checked Spore programs, including the
//! conversions between Core, runtime values and host representations.
use sporec_parser::parse;
use sporec_typeck::check;

fn expect(source: &str, expected: &str) {
    let module = parse(source).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    let checked = check(&[module]).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    let actual = sporec_interp::run(&checked.image, "#root.main").unwrap();
    assert_eq!(actual, expected, "{source}");
}

#[test]
fn float_neighbors_preserve_sign_and_nan_payloads_until_arithmetic() {
    for (width, payload, quiet) in [
        (32, 0x7f80_0042_u64, 0x7fc0_0000_u64),
        (64, 0x7ff0_0000_0000_0042, 0x7ff8_0000_0000_0000),
    ] {
        let aliases = format!(
            "import numeric; static F = numeric.F{width}; static U = numeric.U{width};
             fn bits(x: F) -> Int {{ U.to_int(F.bits(x)) }}
             static nan = F.from_bits({payload}u{width});
             static zero = F.from_int(0);
             static below = F.negate(zero);
             static one = F.from_int(1);
             static inf = F.divide(one, zero);"
        );
        expect(
            &format!(
                "{aliases} fn main() -> (: Int, : Int, : Int, : Int, : Int) {{
                (bits(F.abs(F.copysign(nan, below))), bits(F.multiply(nan, one)),
                 bits(F.sqrt(F.negate(one))), bits(F.next_down(nan)), bits(F.next_up(nan)))
            }}"
            ),
            &format!("({payload}, {quiet}, {quiet}, {quiet}, {quiet})"),
        );
        expect(
            &format!(
                "{aliases} fn main() -> (: Int, : Int, : Int, : Int) {{
                (bits(F.min_num(zero, below)), bits(F.max_num(below, zero)),
                 bits(F.next_up(below)), bits(F.next_down(zero)))
            }}"
            ),
            &format!(
                "({}, 0, 1, {})",
                1u64 << (width - 1),
                (1u64 << (width - 1)) + 1
            ),
        );
        expect(
            &(aliases
                + r#"
            fn main() -> Bool {
                if F.is_infinite(F.next_up(inf)), F.is_nan(F.add(inf, F.negate(inf))),
                   F.is_finite(F.next_down(inf)), F.same(below, zero),
                   F.lt(F.next_down(one), one), F.le(one, F.next_up(one)),
                   F.same(F.min_num(nan, one), F.max_num(one, nan)),
                   F.same(F.max_num(nan, one), F.min_num(one, nan)),
                   F.is_nan(F.min_num(nan, nan)), F.is_nan(F.max_num(nan, nan)),
                   F.same(F.min_num(inf, one), F.min_num(one, inf)),
                   F.same(F.max_num(inf, one), F.max_num(one, inf)),
                   F.same(F.subtract(one, one), zero) { true } else { false }
            }"#),
            "true",
        );
    }
}

#[test]
fn directed_conversions_bracket_exact_values_on_both_sides_of_zero() {
    for width in [32, 64] {
        let aliases = format!("import numeric; static F = numeric.F{width};");
        expect(
            &(aliases.clone()
                + r#"
            fn main() -> Bool {
                let zero = F.from_int(0);
                let least = F.next_up(zero);
                let largest = F.from_rat_down(1e400);
                if F.is_finite(largest), F.is_infinite(F.next_up(largest)),
                   F.is_infinite(F.from_rat_up(1e400)), F.is_infinite(F.from_rat_down(-1e400)),
                   F.same(F.negate(largest), F.from_rat_up(-1e400)),
                   F.same(least, F.from_rat_up(1e-400)), F.same(zero, F.from_rat_down(1e-400)),
                   F.same(F.negate(least), F.from_rat_down(-1e-400)),
                   F.same(zero, F.from_rat_up(-1e-400)), F.same(F.from_rat(1e-400), zero),
                   Option.Some { ... } = F.to_rat(least), Option.Some { ... } = F.to_rat(zero),
                   Option.Some { ... } = F.to_rat(largest) { true } else { false }
            }"#),
            "true",
        );
        expect(
            &(aliases
                + r#"
            fn main() -> Bool {
                let x = Rat.of_pair(-7, 10);
                let low = F.from_rat_down(x);
                let high = F.from_rat_up(x);
                match (F.to_rat(low), F.to_rat(high), F.to_int_trunc(F.from_rat(-3.75)),
                       F.to_rat(F.from_rat(1e400))) {
                    (Option.Some { value: let a }, Option.Some { value: let b },
                     Option.Some { value: let n }, Option.None {}) =>
                        if a < x, x < b, F.same(F.next_up(low), high),
                           F.same(F.next_down(high), low), n == -3,
                           F.le(low, F.from_rat(x)), F.le(F.from_rat(x), high) {
                            true
                        } else { false },
                    _ => false,
                }
            }"#),
            "true",
        );
    }
    expect(
        r#"import numeric;
        static F = numeric.F32;
        static D = numeric.F64;
        fn main() -> Bool {
            let x = 1.000000059604644775390625f64;
            let y = F.from_f64(x);
            if F.same(y, 1.0f32), F.same(y, F.from_f64_down(x)),
               F.same(F.next_up(y), F.from_f64_up(x)),
               D.lt(D.from_f32(y), x), D.lt(x, D.from_f32(F.next_up(y))),
               F.same(F.from_f64_up(-1e-300f64), -0.0f32) { true } else { false }
        }"#,
        "true",
    );
}

#[test]
fn typed_buffers_agree_on_wire_order_and_do_not_partially_write() {
    // A NaN payload must survive storage without arithmetic canonicalization.
    for (ty, width, raw) in [
        ("U16", 16, 0x1234_u64),
        ("U32", 32, 0x1234_5678),
        ("U64", 64, 0x1234_5678_9abc_def0),
        ("F32", 32, 0x7f80_0042),
        ("F64", 64, 0x7ff0_0000_0000_0042),
    ] {
        let kind = ty.to_lowercase();
        let size = width / 8;
        let value = if ty.starts_with('F') {
            "N.from_bits(raw)"
        } else {
            "raw"
        };
        let bits = if ty.starts_with('F') {
            "N.bits(n)"
        } else {
            "n"
        };
        let reversed = raw.swap_bytes() >> (64 - width);
        expect(
            &format!(
                r#"import bytes;
                import numeric;
                static N = numeric.{ty};
                static raw = {raw}u{width};
                fn number(n: N) -> Int {{ numeric.U{width}.to_int({bits}) }}
                fn main() -> (: Int, : Int, : Int) {{
                    if Option.Some {{ value: let b0 }} = ByteArray.new(1 + 2 * {size}) {{
                        let x = {value};
                        let offset = 1 + {size};
                        match ByteArray.set(b0, 0, 42u8) {{
                            Option.Some {{ value: let b1 }} => match bytes.write_{kind}_le(b1, 1, x) {{
                                Option.Some {{ value: let b2 }} => match bytes.write_{kind}_be(b2, offset, x) {{
                                    Option.Some {{ value: let b3 }} =>
                                        if Option.None {{}} = bytes.write_{kind}_le(b3, offset + 1, x),
                                           Option.None {{}} = bytes.read_{kind}_be(b3, -1) {{
                                            match (ByteArray.get(b3, 0), bytes.read_{kind}_be(b3, 1), bytes.read_{kind}_le(b3, offset)) {{
                                                (Option.Some {{ value: let a }}, Option.Some {{ value: let l }},
                                                 Option.Some {{ value: let r }}) => (numeric.U8.to_int(a), number(l), number(r)),
                                                _ => (-1, -1, -1),
                                            }}
                                        }} else {{ (-2, -2, -2) }},
                                    Option.None {{}} => (-2, -2, -2),
                                }},
                                Option.None {{}} => (-2, -2, -2),
                            }},
                            Option.None {{}} => (-2, -2, -2),
                        }}
                    }} else {{ (-3, -3, -3) }}
                }}"#
            ),
            &format!("(42, {reversed}, {reversed})"),
        );
    }
}

#[test]
fn rational_normalization_and_signed_rounding_agree_with_reduction() {
    expect(
        r#"
        fn main() -> Bool {
            let q = Rat.of_pair(30, -12);
            let x = Rat.divide(q - 0.25, 1.5);
            if Rat.numerator(x) == -11, Rat.denominator(x) == 6,
               Rat.trunc(x) == -1, Rat.ceil(x) == -1, Rat.floor(x) == -2,
               x * 1.5 + 0.25 == q, -q == 2.5, x <= Rat.of_int(-1) {
                true
            } else { false }
        }
        static exact: main() ~= true = refl(true);"#,
        "true",
    );
}

#[test]
fn signed_boundaries_and_overshifts_at_every_width() {
    for width in [8, 16, 32, 64] {
        let aliases = format!(
            "import numeric; static I = numeric.I{width}; static U = numeric.U{width};
             static W = {width}u8; static top = {};",
            1u128 << (width - 1)
        );
        expect(
            &(aliases
                + r#"
            fn main() -> Bool {
                let high = U.from_signed_bits(I.min);
                let one = U.from_int_wrap(1);
                let minus = I.from_int_wrap(-1);
                if U.to_int(high) == top, I.to_int(I.from_unsigned_bits(high)) == -top,
                   I.same(U.to_signed_bits(I.to_unsigned_bits(minus)), minus),
                   I.same(I.divide_wrap(I.min, minus), I.min),
                   I.same(I.divide_sat(I.min, minus), I.max),
                   Option.None {} = I.divide_checked(I.min, minus),
                   Option.None {} = I.negate_checked(I.min),
                   I.same(I.negate_sat(I.min), I.max), I.same(I.negate_wrap(I.min), I.min),
                   U.same(U.add_sat(U.max, one), U.max), U.same(U.add_wrap(U.max, one), U.min),
                   Option.None {} = U.add_checked(U.max, one),
                   I.same(I.shr(I.min, W), minus), U.same(U.shr(high, W), U.min),
                   I.to_int(I.shl(minus, W)) == 0, U.to_int(U.rotate_left(high, 1u8)) == 1,
                   U.same(U.rotate_right(one, 1u8), high),
                   numeric.U8.same(U.count_ones(U.max), W), numeric.U8.same(I.count_ones(minus), W),
                   numeric.U8.same(U.leading_zeros(U.min), W),
                   numeric.U8.same(I.leading_zeros(I.min), 0u8),
                   numeric.U8.same(U.trailing_zeros(high), I.trailing_zeros(I.min)),
                   U.same(U.from_int_sat(-1), U.min), Option.None {} = I.try_from_int(top) {
                    true
                } else { false }
            }
            static verified: main() ~= true = refl(true);"#),
            "true",
        );
    }
}

#[test]
fn machine_words_require_the_exact_number_of_bytes() {
    for width in [16, 32, 64] {
        let aliases = format!("import numeric; static U = numeric.U{width};");
        expect(
            &(aliases
                + r#"
            fn main() -> Bool {
                let x = U.from_u8(173u8);
                let bytes = U.to_be_bytes(x);
                match (U.from_be_bytes(bytes), U.from_le_bytes(U.to_le_bytes(x)),
                       U.from_be_bytes(List[Byte].Item { value: 1u8, rest: bytes }),
                       U.from_le_bytes([1u8])) {
                    (Option.Some { value: let a }, Option.Some { value: let b },
                     Option.None {}, Option.None {}) =>
                        if U.same(a, b), U.to_int(a) == 173 { true } else { false },
                    _ => false,
                }
            }
            static verified: main() ~= true = refl(true);"#),
            "true",
        );
    }
}

#[test]
fn scalar_sequences_cross_the_surrogate_gap_without_losing_nul() {
    expect(
        r#"import numeric;
        fn main() -> Bool {
            match (Scalar.try_from_int(0xD7FF), Scalar.try_from_int(0xD800),
                   Scalar.try_from_u32(0xDFFFu32), Scalar.try_from_u32(0xE000u32)) {
                (Option.Some { value: let a }, Option.None {}, Option.None {},
                 Option.Some { value: let b }) =>
                    if a < b, a != b, Scalar.to_int(a) == 0xD7FF,
                       numeric.U32.to_int(Scalar.to_u32(b)) == 0xE000,
                       Str.from_scalars(Str.scalars("A\0合🪴")) == "A\0合🪴" {
                        true
                    } else { false },
                _ => false,
            }
        }
        static verified: main() ~= true = refl(true);"#,
        "true",
    );
}

#[test]
fn the_zero_arm_and_the_divisor_proof_use_the_same_byte_pattern() {
    expect(
        r#"import numeric;
        static U = numeric.U8;
        fn quotient(x: U) -> U {
            match x { 0u8 => U.max, _ => U.divide(18u8, x) }
        }
        fn swapped(x: U) -> U {
            if U.same(0u8, x) { U.max } else { U.divide(18u8, x) }
        }
        fn direct(x: U) -> U {
            if numeric.U8.same(x, 0u8) { U.max } else { U.divide(18u8, x) }
        }
        fn main() -> Bool {
            if U.same(quotient(0u8), 255u8), U.same(swapped(0u8), 255u8),
               U.same(direct(3u8), swapped(3u8)), U.same(quotient(3u8), 6u8),
               U.same(swapped(3u8), 6u8) { true } else { false }
        }
        static verified: main() ~= true = refl(true);"#,
        "true",
    );
    for test in ["U.same(1u8, x)", "U.same(0u8, y)", "U.same(x, y)"] {
        let source = format!(
            "import numeric; static U = numeric.U8;
             fn bad(x: U, y: U) -> U {{
                 if {test} {{ U.max }} else {{ U.divide(18u8, x) }}
             }}"
        );
        let err = check(&[parse(&source).unwrap()]).expect_err("unsafe divisor");
        assert_eq!(err.code, "missing_evidence", "{source}");
    }
}

#[test]
fn integer_patterns_require_the_scrutinees_width_and_sign() {
    for (ty, zero) in [
        ("Int", "0u8"),
        ("numeric.U8", "0"),
        ("numeric.U8", "0u16"),
        ("numeric.I8", "0u8"),
    ] {
        let source = format!(
            "import numeric;
             fn is_zero(x: {ty}) -> Bool {{ match x {{ {zero} => true, _ => false }} }}"
        );
        let err = check(&[parse(&source).unwrap()]).expect_err("mismatched integer pattern");
        assert_eq!(err.code, "pattern_type", "{source}");
    }
}

#[test]
fn byte_array_and_bytes_codecs_agree_at_compile_time_and_in_interpreter() {
    expect(
        r#"import bytes;
        import numeric;
        fn static_roundtrip() -> Bool {
            match ByteArray.new(14) {
                Option.None {} => false,
                Option.Some { value: let a0 } => match bytes.write_u16_le(a0, 0, 0xabcd_u16) {
                    Option.None {} => false,
                    Option.Some { value: let a1 } => match bytes.write_u32_be(a1, 2, 0x01020304_u32) {
                        Option.None {} => false,
                        Option.Some { value: let a2 } => match bytes.write_u64_le(a2, 6, 0x0102030405060708_u64) {
                            Option.None {} => false,
                            Option.Some { value: let a3 } =>
                                match (bytes.read_u16_le(a3, 0), bytes.read_u32_be(a3, 2),
                                       bytes.read_u64_le(a3, 6)) {
                                    (Option.Some { value: 0xabcd_u16 },
                                     Option.Some { value: 0x01020304_u32 },
                                     Option.Some { value: 0x0102030405060708_u64 }) => true,
                                    _ => false,
                                }
                        }
                    }
                }
            }
        }
        fn float_roundtrip() -> Bool {
            match ByteArray.new(12) {
                Option.None {} => false,
                Option.Some { value: let a0 } => match bytes.write_f32_le(a0, 0, -0.25f32) {
                    Option.None {} => false,
                    Option.Some { value: let a1 } => match bytes.write_f64_be(a1, 4, 1.5f64) {
                        Option.None {} => false,
                        Option.Some { value: let a2 } =>
                            match (bytes.read_f32_le(a2, 0), bytes.read_f64_be(a2, 4)) {
                                (Option.Some { value: let f }, Option.Some { value: let d }) =>
                                    if numeric.F32.same(f, -0.25f32), numeric.F64.same(d, 1.5f64) {
                                        true
                                    } else { false },
                                _ => false,
                            }
                    }
                }
            }
        }
        fn main() -> Bool { if static_roundtrip(), float_roundtrip() { true } else { false } }
        static verified: static_roundtrip() ~= true = refl(true);"#,
        "true",
    );
}
