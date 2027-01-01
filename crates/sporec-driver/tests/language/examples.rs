use super::*;

const EXPRC: &str = include_str!("../../../../examples/exprc.sp");
const UTF8: &str = include_str!("../../../../examples/utf8check/src/decoder.sp");
const SEMVER: &str = include_str!("../../../../examples/semver/src/precedence.sp");

#[test]
fn float_bounds_require_evidence_for_the_stored_endpoints() {
    let source = include_str!("../../../../examples/float_bounds.sp");
    check(source);
    let reversed = source.replace("lower: lo, upper: hi", "lower: hi, upper: lo");
    reject(&reversed, "missing_evidence");
}

#[test]
fn compiler_proof_allows_sharing_but_rejects_a_stack_order_bug() {
    let shared = EXPRC.replace(
        "compile(a, compile(b, Code.Apply { op: op, next: k }))",
        "{ let next = Code.Apply { op: op, next: k }; compile(a, compile(b, next)) }",
    );
    let result = "(-41, List[Int].Item { value: -41, rest: List[Int].Empty {} })";
    assert_eq!(run(EXPRC), result);
    assert_eq!(run(&shared), result);
    let reversed = EXPRC.replace("apply(op, x, y), tail", "apply(op, y, x), tail");
    reject(&reversed, "type_mismatch");
    let off_by_one = EXPRC.replace("value: x, next: k", "value: x + 1, next: k");
    reject(&off_by_one, "type_mismatch");
}

#[test]
fn chunk_law_rejects_reversing_the_input_within_each_chunk() {
    check(UTF8);
    check(&UTF8.replace("rest(step(s, b))", "{ let next = step(s, b); rest(next) }"));
    reject(
        &UTF8.replace("rest(step(s, b))", "step(rest(s), b)"),
        "type_mismatch",
    );
}

#[test]
fn semver_round_trips_identifiers_including_build_metadata() {
    let cases = r#"
        fn roundtrip(text: Str) -> Bool {
            match parse(text) {
                Parsed.Valid { version: let v } => {
                    lex[Int](render(v), List.map[Scalar, Int](Scalar.to_int, Str.scalars(text)), scalar) == 0
                },
                Parsed.Invalid {} => false,
            }
        }
        fn main() -> Bool {
            if roundtrip("0.0.0"), roundtrip("1.0.2-0.1+01.ab--"),
            roundtrip("1.2.3-alpha"), roundtrip("123.45.6+build.4") { true } else { false }
        }
    "#;
    assert_eq!(run(&format!("{SEMVER}\n{cases}")), "true");
}

#[test]
fn a_semver_witness_cannot_be_reused_for_another_core() {
    check(SEMVER);
    check(&SEMVER.replace(
        "core: core, pre: pre",
        "core: identifiers(release.first), pre: pre",
    ));
    reject(
        &SEMVER.replace("core: core, pre: pre", "core: [], pre: pre"),
        "type_mismatch",
    );
}
