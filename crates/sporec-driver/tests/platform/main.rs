use sporec_driver::{CheckFailure, platform::*};
use std::{fs, task::Poll};

mod bytes;
mod cabi;
mod contract;
mod executor;
mod handles;

const APP: &str = r#"
[package]
name = "app"
version = "0.1"
type = "application"
[project]
platform = "device"
default-entry = "go"
[entries.go]
path = "main.sp"
binding = "main"
[dependencies]
device = { path = "third-party" }
"#;

const PLATFORM: &str = r#"
[package]
name = "device"
version = "1.2.3"
type = "platform"
[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "memory"
"#;

const API: &str = r#"import native;
pub open static App = Str ~> Int;
pub fn print(s: Str) ~> Int { native.write(s) }"#;

const BRIDGE: &str = r#"import api;
type Exports { pub field send: Str ~> Int; }
fn connect(app: api.App) -> Exports { Exports { send: app } }"#;

const MAIN: &str = "import api; fn main(text: Str) ~> Int { api.print(text) }";
const HOST: &str = "pub fn write(s: Str) ~> Int;";

struct Project(tempfile::TempDir);

impl Project {
    fn new() -> Self {
        let project = Self(tempfile::tempdir().unwrap());
        for (path, src) in [
            ("spore.toml", APP),
            ("src/main.sp", MAIN),
            ("third-party/spore.toml", PLATFORM),
            ("third-party/src/api.sp", API),
            ("third-party/src/bridge.sp", BRIDGE),
            ("third-party/src/native.sp", HOST),
        ] {
            project.write(path, src);
        }
        project
    }

    fn write(&self, path: &str, src: &str) {
        let file = self.0.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, src).unwrap();
    }

    fn origin(&self) -> Origin {
        Origin {
            root: self.0.path().join("third-party").canonicalize().unwrap(),
            package: "device".into(),
            version: "1.2.3".into(),
            target: "memory".into(),
            module: "native".into(),
        }
    }

    fn link<S>(&self, bindings: Bindings<S>) -> Result<Program<S>, CheckFailure> {
        Checked::load(self.0.path())?.link(&self.origin(), bindings)
    }

    fn reject(&self, expected: &str) {
        let Err(error) = self.link(bindings()) else {
            panic!("expected {expected}")
        };
        assert!(
            error.to_string().contains(expected) || format!("{error:?}").contains(expected),
            "{expected}: {error}"
        );
    }
}

fn number(n: i32) -> DataValue {
    DataValue::Int(n.into())
}

fn text(s: &str) -> DataValue {
    DataValue::Str(s.into())
}

#[derive(Default)]
struct Output {
    buffer: String,
    deny: bool,
}

fn write(out: &mut Output, args: Vec<DataValue>, _: Wake) -> Result<Poll<DataValue>, String> {
    let [DataValue::Str(s)] = &args[..] else {
        panic!()
    };
    if out.deny {
        return Ok(Poll::Ready(number(13)));
    }
    out.buffer.push_str(s);
    Ok(Poll::Ready(number(0)))
}

fn message() -> Signature {
    Signature::runtime([Abi::Str], Abi::Int)
}

fn bindings() -> Bindings<Output> {
    let mut host = Bindings::new();
    host.operation("write", message(), write).unwrap();
    host.export("send", message()).unwrap();
    host
}
