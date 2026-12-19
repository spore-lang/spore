//! Explicit read-only directory capability on Unix.
//! Path operands never go through a string or a shell.
use super::*;
use std::{env, ffi::OsStr, fs, io, os::unix::ffi::OsStrExt, path::Path};

pub(super) fn capability() -> Value {
    let fields = ["current_dir", "canonicalize", "inspect_path"]
        .into_iter()
        .map(|name| {
            (
                name.into(),
                Data::Native(format!("#file.{name}"), vec![]).into(),
            )
        })
        .collect();
    Value::record(T::named("os.FileRead"), fields)
}

fn reply(ty: T, result: io::Result<Value>) -> Value {
    let (tag, field, value) = match result {
        Ok(v) => ("Ok", "value", v),
        Err(e) => {
            let reason = Data::Atom(Text(e.to_string()).into()).into();
            (
                "Err",
                "error",
                Value::record(T::named("os.Error"), vec![("reason".into(), reason)]),
            )
        }
    };
    Value::record(
        Nominal(format!("os.Result.{tag}"), vec![ty]).into(),
        vec![(field.into(), value)],
    )
}

fn inspect(path: &Path, index: T) -> io::Result<Value> {
    let meta = fs::metadata(path)?;
    let branch = |n: &str| T::from(Nominal(format!("os.PathInfo.{n}"), vec![index.clone()]));
    if !meta.is_dir() {
        return Ok(Value::record(branch("Other"), vec![]));
    }
    // Check the process's actual access to this directory. Permission
    // bits alone do not account for group membership or access controls.
    let flag = |b: bool| Value::from(Data::Atom(Bool(b).into()));
    let readable = fs::read_dir(path).is_ok();
    let searchable = fs::metadata(path.join(".")).is_ok();
    Ok(Value::record(
        branch("Directory"),
        vec![
            ("readable".into(), flag(readable)),
            ("searchable".into(), flag(searchable)),
        ],
    ))
}

pub(super) fn request(op: &str, values: &[Value]) -> Result<Value> {
    let encode = |p: std::path::PathBuf| native::path(p.as_os_str().as_bytes());
    let path = T::named("os.Path");
    match (op, values) {
        ("current_dir", []) => Ok(reply(path, env::current_dir().map(encode))),
        ("canonicalize" | "inspect_path", [value]) => {
            let raw = native::raw_path(value)?;
            let input = Path::new(OsStr::from_bytes(&raw));
            if op == "canonicalize" {
                return Ok(reply(path, fs::canonicalize(input).map(encode)));
            }
            let index = value.reflect().ok_or("invalid os.Path index")?;
            let ty = Nominal("os.PathInfo".into(), vec![index.clone()]).into();
            Ok(reply(ty, inspect(input, index)))
        }
        _ => Err(format!("unsupported os.FileRead operation '{op}'")),
    }
}
