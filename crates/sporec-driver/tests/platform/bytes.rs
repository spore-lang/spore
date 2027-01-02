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
fn a_unique_host_buffer_can_be_updated_and_returned_without_copying() {
    let p = bytes_project();
    p.write(
        "third-party/src/api.sp",
        r#"import bytes;
import native;
pub fn exchange(data: List[Byte]) ~> List[Byte] {
    let packet = ByteArray.from_list(data);
    match bytes.write_u16_be(packet, 1, 0x80ffu16) {
        Option.Some { value: let next } => native.echo(ByteArray.to_list(next)),
        _ => [],
    }
}"#,
    );
    let program = program(&p);
    let mut vm = program.instantiate(false).unwrap();
    let mut payload = Vec::with_capacity(73);
    payload.extend([0, 1, 2, 255]);
    let capacity = payload.capacity();
    let storage = payload.as_ptr();
    let input = DataValue::Bytes(payload);
    let Progress::Returned(DataValue::Bytes(output)) = vm.start("transfer", vec![input]).unwrap()
    else {
        panic!("expected the updated packet");
    };
    assert_eq!(output, [0, 128, 255, 255]);
    assert_eq!(output.as_ptr(), storage);
    assert_eq!(output.capacity(), capacity);
}

#[test]
fn platform_writes_only_the_requested_window_even_when_the_provider_suspends() {
    let p = bytes_project();
    p.write(
        "third-party/src/api.sp",
        r#"import bytes;
import native;
pub fn exchange(data: List[Byte]) ~> List[Byte] {
    let packet = ByteArray.from_list(data);
    match ByteArray.slice(packet, 1, 4) {
        Option.Some { value: let part } => match bytes.write_u16_be(part, 1, 0x80ffu16) {
            Option.Some { value: let updated } => native.echo(ByteArray.to_list(updated)),
            _ => [],
        },
        _ => [],
    }
}"#,
    );
    let program = program(&p);
    let mut vm = program.instantiate(false).unwrap();
    let input = DataValue::Bytes(vec![11, 0, 1, 2, 255, 22]);
    assert_eq!(
        vm.start("transfer", vec![input.clone()]).unwrap(),
        Progress::Returned(DataValue::Bytes(vec![0, 128, 255, 255]))
    );
    *vm.state_mut() = true;
    let Progress::Waiting(wake) = vm.start("transfer", vec![input]).unwrap() else {
        panic!("expected a suspended byte transfer");
    };
    let response = DataValue::Bytes(vec![255, 0]);
    assert_eq!(
        vm.resume(&wake, response.clone()).unwrap(),
        Progress::Returned(response)
    );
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
fn a_byte_channel_rejects_arrays_and_lookalike_lists() {
    for (ty, value) in [
        ("ByteArray", "ByteArray.from_list([])"),
        ("List[Int]", "[]"),
        ("List[Byte]", "[]"),
        ("List[Ref[Int]]", "[]"),
        ("List[Small]", "[]"),
    ] {
        let p = bytes_project();
        p.write(
            "third-party/src/bridge.sp",
            &format!(
                r#"import os;
type Byte {{ pub field value: Int; }}
static Small = Int when self >= 0;
static Bytes = List[os.Byte];
type Exports {{ pub field output: () -> {ty}; }}
fn connect(app: Bytes ~> Bytes) -> Exports {{ Exports {{ output: () => {value} }} }}"#
            ),
        );
        p.reject("platform_abi");
    }
}
