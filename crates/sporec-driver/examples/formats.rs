//! The caller supplies input bytes and optional translation files. Only Spore parses them.
use sporec_driver::platform::{Abi, Bindings, Checked, DataValue, Origin, Program, Signature};
use std::{
    io::{self, Read, Write},
    path::Path,
    task::Poll,
};

fn program() -> Result<Program<Option<String>>, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/formats");
    let provider = Origin {
        root: root
            .join("filter")
            .canonicalize()
            .map_err(|e| e.to_string())?,
        package: "filter".into(),
        version: "0.0.1-alpha.1".into(),
        target: "byte-filter-v1".into(),
        module: "native".into(),
    };
    let mut host = Bindings::<Option<String>>::new();
    host.export(
        "convert",
        Signature::runtime([Abi::Str, Abi::Bytes, Abi::Strings], Abi::Bytes),
    )?;
    host.operation(
        "reject",
        Signature::runtime([Abi::Int, Abi::Int, Abi::Str], Abi::Unit),
        |failure, args, _| {
            let [
                DataValue::Int(start),
                DataValue::Int(end),
                DataValue::Str(reason),
            ] = args.as_slice()
            else {
                return Err("expected an input span and reason".into());
            };
            *failure = Some(format!("bytes {start}..{end}: {reason}"));
            Ok(Poll::Ready(DataValue::Unit))
        },
    )?;
    Checked::load(&root)
        .and_then(|app| app.link(&provider, host))
        .map_err(|e| e.to_string())
}

fn convert(
    program: &Program<Option<String>>,
    mode: &str,
    input: Vec<u8>,
    files: Vec<String>,
) -> Result<Vec<u8>, String> {
    let mut vm = program.instantiate(None)?;
    let args = vec![
        DataValue::Str(mode.into()),
        DataValue::Bytes(input),
        DataValue::Strings(files),
    ];
    let output = vm.run("convert", args, |_, _| Err("unexpected suspension".into()))?;
    vm.close()?;
    if let Some(reason) = vm.state_mut().take() {
        return Err(reason);
    }
    let DataValue::Bytes(bytes) = output else {
        return Err("expected output bytes".into());
    };
    Ok(bytes)
}

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let mode = args
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or("usage: formats utf8|toml|json|sorted|audit [translations...]")?;
    if mode != "audit" && args.len() != 0 {
        return Err("only audit accepts translation paths".into());
    }
    let files = args
        .map(|path| std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}")))
        .collect::<Result<_, _>>()?;
    let app = program()?;
    let mut input = Vec::new();
    io::stdin()
        .read_to_end(&mut input)
        .map_err(|e| e.to_string())?;
    let output = convert(&app, &mode, input, files)?;
    io::stdout().write_all(&output).map_err(|e| e.to_string())
}

#[test]
fn chunks_retain_the_scalar_and_the_lead_offset_until_finish() {
    use sporec_driver::{CheckedFiles, source_file};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/formats/text/src");
    let source = r#"
        import text;
        import utf8;
        fn main() -> (: Int, : Int, : Int) {
            let first = utf8.feed(utf8.initial, [65u8, 240u8, 159u8]);
            let next = utf8.feed(utf8.feed(first, []), [152u8]);
            let decoded = match utf8.finish(utf8.feed(next, [128u8])) {
                text.Result.Ok { value: let s } => text.compare(s, text.of_str("A😀")),
                _ => -1,
            };
            match utf8.finish(utf8.feed(next, [65u8, 255u8])) {
                text.Result.Err { error: let e } => (decoded, e.span.start, e.span.end),
                _ => (-1, -1, -1),
            }
        }
    "#;
    let mut files = vec![source_file("main.sp", source)];
    for name in ["text.sp", "utf8.sp"] {
        files.push(source_file(
            name,
            std::fs::read_to_string(root.join(name)).unwrap(),
        ));
    }
    let checked = CheckedFiles::from_sources(files).unwrap();
    assert_eq!(checked.run().unwrap(), "(0, 1, 4)");
}

#[test]
fn toml_preserves_scope_order_and_multiline_text() {
    let program = program().unwrap();
    let input = r#"format = +1_000
[groups.z]
members = ["中", # keep order
    "\U0001F600",]
[groups.a]
info = { path = '../text', visible = true }
[[entry]]
name = '''
first
line'''
[entry.detail]
"x.y" = -2
[[entry]]
name = "second""#;
    let bytes = convert(&program, "toml", input.as_bytes().to_vec(), vec![]).unwrap();
    let expected = r#"{"format":1000,"groups":{"z":{"members":["中","😀"]},"a":{"info":{"path":"../text","visible":true}}},"entry":[{"name":"first\nline","detail":{"x.y":-2}},{"name":"second"}]}"#;
    assert_eq!(bytes, expected.as_bytes());
}

#[test]
fn reports_conflicts_and_unsupported_values_at_utf8_byte_offsets() {
    let app = program().unwrap();
    for (input, span) in [
        ("[a]\n\"葉\" = 3\n\"葉\" = 1", "14..19"),
        ("a=1\n[a]", "5..6"),
        ("a={b=1}\n[a.c]", "9..10"),
        ("v=\"葉", "2..6"),
        (r#"v="\U0000D800""#, "3..13"),
        ("x=1.5", "3..4"),
        ("x=01", "2..4"),
        ("x=1979-05-27", "2..12"),
    ] {
        let reason = convert(&app, "toml", input.into(), vec![]).unwrap_err();
        assert!(
            reason.starts_with(&format!("bytes {span}:")),
            "{input}: {reason}"
        );
    }
}

#[test]
fn json_order_and_repeated_members_are_distinct_from_sorted_review_input() {
    let app = program().unwrap();
    let input = r#"{"z":[null,true,1.40e-5],"a":{"y":"\uD83D\uDE00","x":"\u0000"}}"#;
    let expected = r#"{"a":{"x":"\u0000","y":"😀"},"z":[null,true,1.40e-5]}"#;
    assert_eq!(
        convert(&app, "sorted", input.into(), vec![]).unwrap(),
        expected.as_bytes()
    );
    let repeated = r#"{"b":0,"a":1,"\u0061":2}"#;
    assert_eq!(
        convert(&app, "json", repeated.into(), vec![]).unwrap(),
        br#"{"b":0,"a":1,"a":2}"#
    );
    for bad in [repeated, "[1,]", "1e+", "\"\\udc00\"", "null false", "[01]"] {
        assert!(
            convert(&app, "sorted", bad.into(), vec![]).is_err(),
            "{bad}"
        );
    }
    let deep = "[".repeat(129);
    assert_eq!(
        convert(&app, "json", deep.into(), vec![]).unwrap_err(),
        "bytes 128..129: nesting limit exceeded"
    );
}

#[test]
fn catalogue_reports_missing_duplicate_and_orphaned_identities_across_files() {
    let app = program().unwrap();
    let report =
        r#"{"zh-Hans":{"entries":{"fn:x":"current","type:x":"missing","fn:old":"orphaned"}}}"#;
    let bad = r#"{"zh-Hans":{"entries":{"fn:x":false}}}"#;
    assert!(convert(&app, "audit", bad.into(), vec![]).is_err());
    let file = "language='zh-Hans'\n[[entry]]\nkind='fn'\nname='x'";
    let other = format!("{file}\n[[entry]]\nkind='fn'\nname='old'");
    let result = convert(&app, "audit", report.into(), vec![file.into(), other]).unwrap();
    assert_eq!(
        result,
        br#"{"missing":["type:x"],"orphaned":["fn:old"],"duplicates":["fn:x"]}"#
    );
}

#[test]
fn preserves_scalars_and_rejects_non_shortest_surrogates_and_truncation() {
    let app = program().unwrap();
    let valid =
        "\0\u{7f}\u{80}\u{7ff}\u{800}\u{d7ff}\u{e000}\u{ffff}\u{10000}\u{10ffff}".as_bytes();
    assert_eq!(
        convert(&app, "utf8", valid.to_vec(), vec![]).unwrap(),
        valid
    );
    for bytes in [
        &[192, 128][..],
        &[224, 159, 128],
        &[237, 160, 128],
        &[244, 144, 128, 128],
        &[240, 144, 128],
        &[194, 65],
    ] {
        let input = ["葉".as_bytes(), bytes].concat();
        let e = std::str::from_utf8(&input).unwrap_err();
        let start = e.valid_up_to();
        let end = e.error_len().map_or(input.len(), |n| start + n);
        let error = convert(&app, "utf8", input, vec![]).unwrap_err();
        assert!(
            error.starts_with(&format!("bytes {start}..{end}:")),
            "{error}"
        );
    }
}
