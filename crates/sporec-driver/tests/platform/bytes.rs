use super::*;

fn bytes_project() -> Project {
    let p = Project::new();
    p.write("src/main.sp", "import api; static main = api.exchange;");
    p.write(
        "third-party/src/api.sp",
        r#"import os;
import native;
pub fn exchange(data: List[os.Byte]) ~> List[os.Byte] { native.echo(data) }"#,
    );
    p.write(
        "third-party/src/native.sp",
        "pub fn echo(data: List[Byte]) ~> List[Byte];",
    );
    p.write(
        "third-party/src/bridge.sp",
        r#"import numeric;
import os;
static Bytes = List[os.Byte];
type Exports {
    pub field transfer: Bytes ~> Bytes;
    pub field encode: Str -> Bytes;
    pub field replace_head: Bytes -> Bytes;
    pub field sum: Bytes -> Int;
}
fn connect(app: Bytes ~> Bytes) -> Exports {
    Exports { transfer: app, encode: s => os.Path.from_text(s).bytes,
        sum: xs => List.induct[os.Byte](_ => Int, 0, (b,_,tail) => numeric.U8.to_int(b) + tail, xs),
        replace_head: xs => match xs {
            List[os.Byte].Empty {} => [],
            List[os.Byte].Item { value: let b, rest: let tail } =>
                if 255u8 = b { List[os.Byte].Item { value: 0u8, rest: tail } } else { xs },
        },
    }
}"#,
    );
    p
}

fn program(p: &Project) -> Program<bool> {
    let signature = Signature::runtime([Abi::Bytes], Abi::Bytes);
    let mut b = Bindings::new();
    b.export("transfer", signature.clone()).unwrap();
    b.export(
        "sum",
        Signature {
            inputs: vec![Abi::Bytes],
            result: Abi::Int,
            runtime: false,
        },
    )
    .unwrap();
    b.export(
        "replace_head",
        Signature {
            inputs: vec![Abi::Bytes],
            result: Abi::Bytes,
            runtime: false,
        },
    )
    .unwrap();
    b.export(
        "encode",
        Signature {
            inputs: vec![Abi::Str],
            result: Abi::Bytes,
            runtime: false,
        },
    )
    .unwrap();
    b.operation("echo", signature, |pause: &mut bool, mut args, _| {
        assert!(matches!(&args[0], DataValue::Bytes(_)));
        Ok(if *pause {
            Poll::Pending
        } else {
            Poll::Ready(args.pop().unwrap())
        })
    })
    .unwrap();
    p.link(b).unwrap()
}

#[test]
fn byte_lists_round_trip_even_when_the_bytes_are_not_text() {
    let program = program(&bytes_project());
    let mut vm = program.instantiate(false).unwrap();
    for (bytes, sum) in [(vec![], 0), ((0..=255).collect(), 32640)] {
        assert_eq!(
            vm.start("sum", vec![DataValue::Bytes(bytes)]).unwrap(),
            Progress::Returned(number(sum)),
        );
    }
    assert!(vm.start("transfer", vec![text("abc")]).is_err());
    for bytes in [
        vec![],
        vec![0, 255, 65],
        (0..=255).collect(),
        vec![255; 1 << 20],
    ] {
        let input = DataValue::Bytes(bytes);
        assert_eq!(
            vm.start("transfer", vec![input.clone()]).unwrap(),
            Progress::Returned(input)
        );
    }
    assert_eq!(
        vm.start(
            "replace_head",
            vec![DataValue::Bytes(vec![255, 128, 0, 255])]
        )
        .unwrap(),
        Progress::Returned(DataValue::Bytes(vec![0, 128, 0, 255]))
    );
    *vm.state_mut() = true;
    let Progress::Waiting(wake) = vm
        .start("transfer", vec![DataValue::Bytes(vec![0])])
        .unwrap()
    else {
        panic!()
    };
    assert!(vm.resume(&wake, text("wrong")).is_err());
    let raw = DataValue::Bytes(vec![255, 0, 128]);
    assert_eq!(
        vm.resume(&wake, raw.clone()).unwrap(),
        Progress::Returned(raw)
    );
}

#[test]
fn spore_encodes_scalar_sequences_independently_of_the_host() {
    let program = program(&bytes_project());
    let mut vm = program.instantiate(true).unwrap();
    // Adjacent encodings straddle the width, surrogate and Unicode boundaries.
    let long = "🪴".repeat(8192);
    let samples = [
        long.as_str(),
        "",
        "A\0B",
        "中",
        "é",
        "e\u{301}",
        "🪴",
        "\u{7f}\u{80}\u{7ff}\u{800}",
        "\u{d7ff}\u{e000}\u{ffff}\u{10000}\u{10ffff}",
    ];
    for s in samples {
        assert_eq!(
            vm.start("encode", vec![text(s)]).unwrap(),
            Progress::Returned(DataValue::Bytes(s.as_bytes().to_vec())),
            "{s:?}"
        );
    }
}

#[test]
fn a_byte_buffer_cannot_be_an_integer_list_or_a_lookalike() {
    for ty in ["List[Int]", "List[Byte]", "List[Ref[Int]]", "List[Small]"] {
        let p = bytes_project();
        p.write(
            "third-party/src/bridge.sp",
            &format!(
                r#"import os;
type Byte {{ pub field value: Int; }}
static Small = Int when self >= 0;
static Bytes = List[os.Byte];
type Exports {{ pub field output: () -> {ty}; }}
fn connect(app: Bytes ~> Bytes) -> Exports {{ Exports {{ output: () => [] }} }}"#
            ),
        );
        p.reject("platform_abi");
    }
}
