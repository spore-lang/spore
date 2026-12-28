//! One call owns all handles, arguments, input and output. No file, process,
//! terminal, clock or network operation is delegated to the browser.
use spore_rt::{Result, Runtime, Value};
use std::collections::BTreeSet;

const STREAM_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct Streams {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Default)]
pub struct Host {
    argv: Vec<String>,
    stdin: Vec<u8>,
    offset: usize,
    next: u64,
    open: BTreeSet<u64>,
    pub streams: Streams,
}

impl Host {
    pub fn parse(argc: u32, packet: &[u8]) -> Result<Self> {
        if argc > 4096 {
            return Err("too many arguments".into());
        }
        let mut parts = packet.splitn(argc as usize + 1, |&b| b == 0);
        let mut argv = vec!["spore-app".to_owned()];
        for _ in 0..argc {
            let arg = parts.next().ok_or("missing argument")?;
            argv.push(std::str::from_utf8(arg).map_err(|e| e.to_string())?.into());
        }
        let stdin = parts.next().ok_or("unterminated arguments")?.to_vec();
        Ok(Self {
            argv,
            stdin,
            ..Self::default()
        })
    }

    fn send(&mut self, err: bool, bytes: &[u8]) -> Result<Value> {
        let out = if err {
            &mut self.streams.stderr
        } else {
            &mut self.streams.stdout
        };
        if bytes.len() > STREAM_LIMIT - out.len() {
            return Err("output exceeds 64 MiB".into());
        }
        out.extend_from_slice(bytes);
        Ok(Value::boolean(true))
    }
}

fn success(value: Value) -> Value {
    Value::record(
        "builtin.HandleResult.Ok",
        "HandleResult.Ok",
        vec![("value", value)],
    )
}

fn stale() -> Value {
    Value::record(
        "builtin.HandleResult.StaleHandle",
        "HandleResult.StaleHandle",
        vec![],
    )
}

pub fn request(vm: &mut Runtime, name: &str, args: Vec<Value>) -> Result<Value> {
    let host = vm.host::<Host>()?;
    match (name, args.as_slice()) {
        ("argv", []) => Ok(Value::list(
            "List[Str].Empty",
            "List[Str].Item",
            host.argv.iter().cloned().map(Value::text),
        )),
        ("text", [err, s]) => host.send(err.as_bool()?, s.as_str()?.as_bytes()),
        ("write", [err, bytes]) => host.send(err.as_bool()?, &bytes.raw_bytes()?),
        ("integer", [err, n]) => host.send(err.as_bool()?, n.integer()?.to_string().as_bytes()),
        ("open", [path]) => {
            if path.as_str()? != "-" {
                return Err("only standard input is available".into());
            }
            host.next += 1;
            host.open.insert(host.next);
            Ok(Value::handle(host.next))
        }
        ("read", [handle]) => {
            if !host.open.contains(handle.as_handle::<u64>()?) {
                return Ok(stale());
            }
            let end = host.stdin.len().min(host.offset + 4096);
            let bytes = Value::bytes(host.stdin[host.offset..end].to_vec());
            host.offset = end;
            Ok(success(bytes))
        }
        ("close", [handle]) => Ok(if host.open.remove(handle.as_handle::<u64>()?) {
            success(Value::unit())
        } else {
            stale()
        }),
        _ => Err(format!("unsupported browser operation: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_binary_stdin_and_preserves_empty_arguments() {
        let host = Host::parse(2, b"\0echo\0\0\xff").unwrap();
        assert_eq!(host.argv, ["spore-app", "", "echo"]);
        assert_eq!(host.stdin, [0, 255]);
        assert!(Host::parse(1, b"unfinished").is_err());
        assert!(Host::parse(1, b"\xff\0").is_err());
        assert!(Host::parse(4097, b"").is_err());
    }

    #[test]
    fn input_handles_share_a_cursor_and_never_revive() {
        let mut vm = Runtime::default();
        vm.connect(Host::parse(0, &[17; 4097]).unwrap());
        let mut call = |name: &str, arg: Value| request(&mut vm, name, vec![arg]).unwrap();
        let input = call("open", Value::text("-"));
        let chunk = call("read", input.clone()).required("value").unwrap();
        assert_eq!(chunk.raw_bytes().unwrap(), vec![17; 4096]);
        assert!(call("close", input.clone()).required("value").is_ok());
        let another = call("open", Value::text("-"));
        for op in ["read", "close"] {
            assert_eq!(
                call(op, input.clone()).tag(),
                Some("builtin.HandleResult.StaleHandle")
            );
        }
        for remaining in [vec![17], vec![]] {
            let chunk = call("read", another.clone()).required("value").unwrap();
            assert_eq!(chunk.raw_bytes().unwrap(), remaining);
        }
    }

    #[test]
    fn only_stdin_can_be_opened_even_if_the_path_is_an_argument() {
        let mut vm = Runtime::default();
        vm.connect(Host::parse(1, b"filename\0").unwrap());
        assert!(request(&mut vm, "open", vec![Value::text("filename")]).is_err());
        assert!(request(&mut vm, "capture", vec![]).is_err());
        request(
            &mut vm,
            "write",
            vec![Value::boolean(false), Value::bytes(vec![0, 255])],
        )
        .unwrap();
        request(
            &mut vm,
            "integer",
            vec![Value::boolean(true), Value::int(-12)],
        )
        .unwrap();
        let out = &vm.host::<Host>().unwrap().streams;
        assert_eq!(out.stdout, [0, 255]);
        assert_eq!(out.stderr, b"-12");
    }
}
