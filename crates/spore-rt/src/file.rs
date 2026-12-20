//! A script can receive this record only through the explicitly granted
//! Unix entry point. Paths preserve the original OS byte sequence.
use crate::Value as V;
use std::{
    ffi::OsStr,
    fs, io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

fn path(value: PathBuf) -> V {
    V::record(
        "os.Path",
        "os.Path",
        vec![("bytes", V::bytes(value.into_os_string().into_vec()))],
    )
}

fn reply(result: io::Result<V>, ty: &str) -> V {
    match result {
        Ok(v) => V::record(
            "os.Result.Ok",
            format!("os.Result[{ty}].Ok"),
            vec![("value", v)],
        ),
        Err(e) => V::record(
            "os.Result.Err",
            format!("os.Result[{ty}].Err"),
            vec![(
                "error",
                V::record(
                    "os.Error",
                    "os.Error",
                    vec![("reason", V::text(e.to_string()))],
                ),
            )],
        ),
    }
}

pub(super) fn capability() -> V {
    use crate::Next::Done;
    V::record(
        "os.FileRead",
        "os.FileRead",
        vec![
            (
                "current_dir",
                V::closure(
                    |_, _, _| Ok(Done(reply(std::env::current_dir().map(path), "os.Path"))),
                    vec![],
                ),
            ),
            (
                "canonicalize",
                V::closure(
                    |_, _, args| {
                        let bytes = args[0].required("bytes")?.raw_bytes()?;
                        Ok(Done(reply(
                            fs::canonicalize(OsStr::from_bytes(&bytes)).map(path),
                            "os.Path",
                        )))
                    },
                    vec![],
                ),
            ),
            (
                "inspect_path",
                V::closure(
                    |_, _, args| {
                        let bytes = args[0].required("bytes")?.raw_bytes()?;
                        let input = Path::new(OsStr::from_bytes(&bytes));
                        let ty = format!("os.PathInfo[{}]", args[0].render()?);
                        let result = fs::metadata(input).map(|meta| {
                            if meta.is_dir() {
                                V::record(
                                    "os.PathInfo.Directory",
                                    format!("{ty}.Directory"),
                                    vec![
                                        ("readable", V::boolean(fs::read_dir(input).is_ok())),
                                        (
                                            "searchable",
                                            V::boolean(fs::metadata(input.join(".")).is_ok()),
                                        ),
                                    ],
                                )
                            } else {
                                V::record("os.PathInfo.Other", format!("{ty}.Other"), vec![])
                            }
                        });
                        Ok(Done(reply(result, &ty)))
                    },
                    vec![],
                ),
            ),
        ],
    )
}
