//! Unix provider for the basic-cli package. Only invocation policy, never
//! platform metadata or a Spore request, can authorize an OS operation.
mod output;

use super::{Grant, Host, Limits, bindings, worker::Job};
use output::Output;
use sporec_driver::platform::{Abi, Origin, Resources, Signature};
pub use sporec_driver::platform::{Bindings, DataValue as Value, Handle};
use std::{
    cell::RefCell,
    fs::File,
    io::{self, BufRead, Read, Write},
    path::Path,
    task::Poll,
    time::Duration,
};

/// Supported package identities. The checker validates operation signatures
/// against the bindings separately before any provider can run.
pub fn supports(origin: &Origin) -> bool {
    origin.target == "spore-basic-cli-v1"
        && origin.module == "native"
        && origin.package == "basic-cli"
        && matches!(
            origin.version.as_str(),
            "0.0.1-alpha.4" | "0.0.1-alpha.3" | "0.0.1-alpha.2" | "0.0.1-alpha.1" | "0.2.0"
        )
}

#[derive(Default)]
pub(super) struct Io {
    argv: Vec<String>,
    inputs: Resources<RefCell<Box<dyn Read>>>,
    output: Option<Output>,
    read: bool,
    terminal: bool,
}

/// Process the caller's prefix before argv can grant file or command access.
pub fn launch(
    mut argv: Vec<String>,
    read: bool,
    terminal: bool,
    commands: Option<(usize, &str)>,
    output_file: bool,
) -> Result<Host, String> {
    let output = if output_file {
        Output::take(&mut argv)?
    } else {
        None
    };
    let mut host = instance(argv, read, terminal, commands);
    host.cli.output = output;
    Ok(host)
}

/// Called once the platform has returned its exit status and finished all work.
pub fn finish(host: &mut Host, success: bool) -> Result<(), String> {
    if host.outstanding() != 0 {
        return Err("unfinished platform work".into());
    }
    if let Some(output) = host.cli.output.take()
        && success
    {
        output
            .publish()
            .map_err(|e| format!("cannot publish output: {e}"))?;
    }
    Ok(())
}

/// The caller supplies the entire argv and, optionally, the exact portion
/// containing command vectors. Duplicate occurrences grant distinct uses.
pub fn instance(
    argv: Vec<String>,
    read: bool,
    terminal: bool,
    commands: Option<(usize, &str)>,
) -> Host {
    let mut grants = Vec::new();
    if let Some((skip, separator)) = commands {
        let args = argv.get(1..).unwrap_or_default();
        for command in args
            .get(skip..)
            .unwrap_or_default()
            .split(|s| s == separator)
        {
            if command.first().is_some_and(|s| Path::new(s).is_absolute()) {
                grants.push(command.to_vec());
            }
        }
    }
    let grants = RefCell::new(grants);
    let mut host = Host::new(
        Limits {
            workers: 9,
            ..Limits::default()
        },
        move |request| {
            let mut allowed = grants.borrow_mut();
            let index = allowed.iter().position(|cmd| {
                cmd[0] == request.tool && cmd[1..] == request.args && request.input.is_empty()
            })?;
            allowed.swap_remove(index);
            Some(Grant {
                program: request.tool.clone().into(),
                directory: std::env::current_dir().ok()?,
                environment: Default::default(),
            })
        },
    );
    host.cli = Io {
        argv,
        read,
        terminal,
        ..Io::default()
    };
    host
}

impl Io {
    fn open(&mut self, path: &str) -> Result<Value, String> {
        if !self.read || (path != "-" && !self.argv.iter().skip(1).any(|arg| arg == path)) {
            return Err(format!("input not authorized: {path}"));
        }
        let input: Box<dyn Read> = if path == "-" {
            Box::new(io::stdin())
        } else {
            Box::new(File::open(path).map_err(|e| format!("{path}: {e}"))?)
        };
        Ok(Value::Handle(self.inputs.insert(RefCell::new(input))))
    }

    fn read(&mut self, handle: &sporec_driver::platform::Handle) -> Result<Value, String> {
        let Ok(input) = self.inputs.acquire(handle) else {
            return Ok(Value::StaleHandle(Abi::Bytes));
        };
        let mut bytes = vec![0; 4096];
        loop {
            match input.borrow_mut().read(&mut bytes) {
                Ok(n) => {
                    bytes.truncate(n);
                    return Ok(Value::HandleOk(Box::new(Value::Bytes(bytes))));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

fn send(mut stream: impl Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

fn line(mut input: impl BufRead) -> Vec<String> {
    let mut text = String::new();
    match input.read_line(&mut text) {
        Err(_) => vec![],
        Ok(_) if !text.ends_with('\n') => vec!["end".into()],
        Ok(_) => {
            text.pop();
            vec!["line".into(), text]
        }
    }
}

pub fn operations() -> Result<Bindings<Host>, String> {
    let mut host = Bindings::<Host>::new();
    host.export("run", Signature::runtime([], Abi::Int))?;
    bindings::jobs(&mut host)?;
    host.operation(
        "argv",
        Signature::runtime([], Abi::Strings),
        |host, _, _| Ok(Poll::Ready(Value::Strings(host.cli.argv.clone()))),
    )?;
    host.operation(
        "terminal",
        Signature::runtime([Abi::Str], Abi::Strings),
        |host, args, _| {
            let [Value::Str(label)] = args.as_slice() else {
                return Err("expected prompt label".into());
            };
            let result = if host.cli.terminal
                && let Ok(tty) = File::open("/dev/tty")
                && send(io::stderr().lock(), label.as_bytes()).is_ok()
            {
                line(io::BufReader::new(tty))
            } else {
                vec![]
            };
            Ok(Poll::Ready(Value::Strings(result)))
        },
    )?;
    for (name, ty) in [
        ("text", Abi::Str),
        ("integer", Abi::Int),
        ("write", Abi::Bytes),
    ] {
        host.operation(
            name,
            Signature::runtime([Abi::Bool, ty], Abi::Bool),
            |host, args, _| {
                let [Value::Bool(stderr), data] = args.as_slice() else {
                    return Err("expected output channel and data".into());
                };
                let digits;
                let bytes = match data {
                    Value::Str(text) => text.as_bytes(),
                    Value::Bytes(bytes) => bytes,
                    Value::Int(n) => {
                        digits = n.to_string();
                        digits.as_bytes()
                    }
                    _ => return Err("expected text, bytes or an integer".into()),
                };
                let ok = if *stderr {
                    send(io::stderr().lock(), bytes).is_ok()
                } else if let Some(output) = &mut host.cli.output {
                    output.write(bytes)
                } else {
                    send(io::stdout().lock(), bytes).is_ok()
                };
                Ok(Poll::Ready(Value::Bool(ok)))
            },
        )?;
    }
    host.operation(
        "open",
        Signature::runtime([Abi::Str], Abi::Handle),
        |host, args, _| {
            let [Value::Str(path)] = args.as_slice() else {
                return Err("expected input path".into());
            };
            host.cli.open(path).map(Poll::Ready)
        },
    )?;
    host.operation(
        "read",
        Signature::runtime([Abi::Handle], Abi::HandleResult(Box::new(Abi::Bytes))),
        |host, args, _| {
            let [Value::Handle(input)] = args.as_slice() else {
                return Err("expected input handle".into());
            };
            host.cli.read(input).map(Poll::Ready)
        },
    )?;
    host.operation(
        "close",
        Signature::runtime([Abi::Handle], Abi::HandleResult(Box::new(Abi::Unit))),
        |host, args, _| {
            let [Value::Handle(input)] = args.as_slice() else {
                return Err("expected input handle".into());
            };
            let table = &mut host.cli.inputs;
            let Ok(close) = table.begin_close(input) else {
                return Ok(Poll::Ready(Value::StaleHandle(Abi::Unit)));
            };
            if !matches!(table.finish_close(&close), Ok(Poll::Ready(()))) {
                return Err("input still in use".into());
            }
            Ok(Poll::Ready(Value::HandleOk(Box::new(Value::Unit))))
        },
    )?;
    host.operation(
        "sleep",
        Signature::runtime([Abi::Int], Abi::Int),
        |host, args, _| {
            let [Value::Int(ms)] = args.as_slice() else {
                return Err("expected delay".into());
            };
            let millis = u64::try_from(ms).map_err(|_| "delay out of range")?;
            let key = host.submit(Some(Job::Delay(Duration::from_millis(millis))))?;
            Ok(Poll::Ready(Value::Int(key.into())))
        },
    )?;
    Ok(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Request;

    #[test]
    fn destination_does_not_enter_argv_or_input_and_command_grants() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("result");
        let path = target.to_str().unwrap();
        let args = ["app", "--output-file", path, "--"].map(String::from);
        let mut host = launch(args.to_vec(), true, false, Some((1, "--")), true).unwrap();
        assert_eq!(host.cli.argv, ["app"]);
        assert!(host.cli.open(path).unwrap_err().contains("not authorized"));
        let request = Request {
            tool: path.into(),
            args: vec![],
            input: vec![],
        };
        assert!((host.policy)(&request).is_none());
        host.submit(Some(Job::Delay(Duration::ZERO))).unwrap();
        assert!(finish(&mut host, true).is_err());
        drop(host);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn grants_are_scoped_to_arguments_input_and_instance() {
        let argv = [
            "/fake",
            "5",
            "/bin/echo",
            "hello",
            ":::",
            "/bin/echo",
            "hello",
        ]
        .map(String::from)
        .to_vec();
        let mut denied = instance(argv.clone(), false, false, None);
        let mut host = instance(argv, true, false, Some((1, ":::")));
        assert!(denied.cli.open("-").is_err());
        assert!(host.cli.open("/fake").is_err());
        let Value::Handle(input) = host.cli.open("-").unwrap() else {
            panic!()
        };
        assert!(matches!(denied.cli.read(&input), Ok(Value::StaleHandle(_))));
        let mut req = Request {
            tool: "/bin/echo".into(),
            args: vec!["hello".into()],
            input: vec![1],
        };
        assert!((host.policy)(&req).is_none());
        req.input.clear();
        assert!((denied.policy)(&req).is_none());
        assert!((host.policy)(&req).is_some());
        assert!((host.policy)(&req).is_some());
        assert!((host.policy)(&req).is_none());
    }

    #[test]
    fn compiled_calls_check_inputs_and_do_not_revive_closed_handles() {
        let mut host = instance(vec![], true, false, None);
        let bindings = operations().unwrap();
        let mut call = |name: &str, input| bindings.call(&mut host, name, vec![input], Host::wait);
        assert!(call("open", Value::Unit).is_err());
        let handle = call("open", Value::Str("-".into())).unwrap();
        assert_eq!(
            call("close", handle.clone()).unwrap(),
            Value::HandleOk(Box::new(Value::Unit))
        );
        let _new = call("open", Value::Str("-".into())).unwrap();
        assert_eq!(
            call("read", handle).unwrap(),
            Value::StaleHandle(Abi::Bytes)
        );
    }

    #[test]
    fn short_writes_resume_at_the_first_missing_byte_and_flush_errors_propagate() {
        #[derive(Default)]
        struct Sink(Vec<u8>);
        impl Write for Sink {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.push(buf[0]);
                Ok(1)
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        let mut stream = Sink::default();
        assert!(send(&mut stream, b"abc").is_err());
        assert_eq!(stream.0, b"abc");
    }

    #[test]
    fn only_submitted_lines_count_as_input() {
        assert_eq!(line(&b"\n"[..]), ["line", ""]);
        assert_eq!(line(&b" a \nb"[..]), ["line", " a "]);
        assert_eq!(line(&b"partial"[..]), ["end"]);
        assert!(line(&b"\xff\n"[..]).is_empty());
    }
}
