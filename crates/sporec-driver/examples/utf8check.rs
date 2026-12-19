//! The host chooses the input, not whether its bytes are valid UTF-8.
use sporec_driver::platform::{Abi, Bindings, Checked, DataValue, Origin, Program, Signature};
use std::{
    env, fs,
    io::{self, Read},
    path::Path,
    process::ExitCode,
    task::Poll,
};

type Input = Box<dyn Read>;

fn link() -> Result<Program<Input>, String> {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/utf8check");
    let origin = Origin {
        root: app
            .join("input")
            .canonicalize()
            .map_err(|e| e.to_string())?,
        package: "input".into(),
        version: "0.1.0".into(),
        module: "native".into(),
        target: "byte-input-v1".into(),
    };
    let mut bindings = Bindings::<Input>::new();
    bindings.export("run", Signature::runtime([], Abi::Int))?;
    bindings.operation("read", Signature::runtime([], Abi::Bytes), |input, _, _| {
        let mut bytes = vec![0; 4096];
        loop {
            match input.read(&mut bytes) {
                Ok(n) => {
                    bytes.truncate(n);
                    return Ok(Poll::Ready(DataValue::Bytes(bytes)));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
    })?;
    Checked::load(&app)
        .and_then(|checked| checked.link(&origin, bindings))
        .map_err(|e| e.to_string())
}

fn check(program: &Program<Input>, input: Input) -> Result<Option<u64>, String> {
    let mut instance = program.instantiate(input)?;
    let result = instance.run("run", vec![], |_, _| Err("unexpected suspension".into()))?;
    instance.close()?;
    let DataValue::Int(offset) = result else {
        return Err("expected an offset".into());
    };
    if offset == (-1).into() {
        Ok(None)
    } else {
        Ok(Some(offset.try_into().map_err(|_| "invalid byte offset")?))
    }
}

fn visit(program: &Program<Input>, path: &Path) -> Result<bool, String> {
    let input: Input = if path == Path::new("-") {
        Box::new(io::stdin())
    } else {
        Box::new(fs::File::open(path).map_err(|e| e.to_string())?)
    };
    if let Some(at) = check(program, input)? {
        eprintln!("{}: invalid UTF-8 at byte {at}", path.display());
        return Ok(false);
    }
    Ok(true)
}

fn run() -> Result<bool, String> {
    let mut paths = env::args_os().skip(1).peekable();
    paths.next_if(|a| a == "--");
    let program = link()?;
    if paths.peek().is_none() {
        return visit(&program, Path::new("-"));
    }
    let mut valid = true;
    for path in paths {
        let path = Path::new(&path);
        valid &= visit(&program, path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(valid)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("utf8check: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scalar_can_cross_the_host_buffer_boundary() {
        let mut bytes = vec![b'a'; 4095];
        bytes.extend_from_slice(b"\xf0\x90\x80\x80\xc2");
        assert_eq!(
            check(&link().unwrap(), Box::new(io::Cursor::new(bytes))).unwrap(),
            Some(4099)
        );
    }

    #[test]
    fn every_split_agrees_with_the_standard_decoder() {
        let program = link().unwrap();
        for &bytes in &[
            &b""[..],
            b"\0\x7f",
            "Aé中𠮷".as_bytes(),
            b"\xc2\x80\xdf\xbf",
            b"\xe0\xa0\x80\xed\x9f\xbf\xee\x80\x80",
            b"\xf0\x90\x80\x80\xf4\x8f\xbf\xbf",
            b"\x80",
            b"\xc0\x80",
            b"\xc1\xbf",
            b"\xe0\x9f\xbf",
            b"\xed\xa0\x80",
            b"\xf0\x8f\xbf\xbf",
            b"\xf4\x90\x80\x80",
            b"\xf5\x80\x80\x80",
            b"\xff",
            b"ok\xc2",
            b"ok\xe1\x80",
            b"ok\xf0\x90\x80",
            b"x\xe1\x80\x7f\xff",
            b"\xc3\xa9\xf0\x90\xc0",
        ] {
            let expected = std::str::from_utf8(bytes)
                .err()
                .map(|e| e.valid_up_to() as u64);
            for split in 0..=bytes.len() {
                let (left, right) = bytes.split_at(split);
                let got = check(&program, Box::new(left.chain(right))).unwrap();
                assert_eq!(got, expected, "{bytes:?} split at {split}");
            }
        }
    }
}
