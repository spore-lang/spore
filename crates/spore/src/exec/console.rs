//! The console target is one provider of the public platform API.
use crate::{
    report::{report_batch_check, report_batch_failure, report_warnings},
    util::fail_message,
};
use sporec_driver::{
    CheckFailure, CheckReport,
    platform::{Abi, Bindings, Checked, DataValue, Program, Signature},
};
use std::{
    ffi::OsString,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    task::Poll,
};

pub(crate) fn project(file: &str) -> Option<&Path> {
    let path = Path::new(file);
    if path.file_name()? != "spore.toml" {
        return None;
    }
    Some(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new(".")),
    )
}

struct Console {
    args: Vec<String>,
}

fn bindings() -> Result<Bindings<Console>, String> {
    let mut bindings = Bindings::<Console>::new();
    bindings.export("run", Signature::runtime([], Abi::Int))?;
    bindings.operation(
        "argv",
        Signature::runtime([], Abi::Strings),
        |state, _, _| Ok(Poll::Ready(DataValue::Strings(state.args.clone()))),
    )?;
    bindings.operation(
        "stdout_write",
        Signature::runtime([Abi::Str], Abi::Int),
        |_, args, _| {
            let [DataValue::Str(text)] = args.as_slice() else {
                return Err("expected a string".into());
            };
            let mut out = io::stdout().lock();
            let status = match out.write_all(text.as_bytes()).and_then(|_| out.flush()) {
                Ok(()) => 0,
                Err(err) => err.raw_os_error().unwrap_or(1),
            };
            Ok(Poll::Ready(DataValue::Int(status.into())))
        },
    )?;
    Ok(bindings)
}

fn load(root: &Path) -> Result<Program<Console>, CheckFailure> {
    let checked = Checked::load(root)?;
    let mut provider = checked.origin().clone();
    provider.target = "spore-console-v1".into();
    provider.module = "native".into();
    checked.link(&provider, bindings().map_err(CheckFailure::Message)?)
}

pub(crate) fn check(root: &Path, verbose: bool, json: bool, deny: bool) -> ExitCode {
    let program = match load(root) {
        Ok(checked) => checked,
        Err(e) => return report_batch_failure(e, json),
    };
    if verbose && !json {
        println!("{} linked to spore-console-v1", program.name);
    }
    let count = program.sources.len();
    report_batch_check(
        CheckReport::Success {
            sources: program.sources,
            warnings: program.warnings,
        },
        json,
        deny,
        &format!("no errors ({count} files)"),
    )
}

pub(crate) fn run(root: &Path, arguments: Vec<OsString>) -> ExitCode {
    let program = match load(root) {
        Ok(checked) => checked,
        Err(e) => return report_batch_failure(e, false),
    };
    report_warnings(&program.sources, &program.warnings, false, false);
    let mut args = vec![program.name.clone()];
    for arg in arguments {
        let Ok(text) = arg.into_string() else {
            eprintln!("console arguments must be valid UTF-8");
            return ExitCode::from(2);
        };
        args.push(text);
    }
    let result = program
        .instantiate(Console { args })
        .and_then(|mut instance| {
            let code = instance.run("run", vec![], |_, _| {
                Err("unexpected pending console operation".into())
            })?;
            instance.close()?;
            let DataValue::Int(n) = code else {
                return Err("expected an integer exit code".into());
            };
            u8::try_from(n).map_err(|_| "platform exit code outside 0..255".into())
        });
    match result {
        Ok(code) => ExitCode::from(code),
        Err(message) => fail_message(&message, false),
    }
}
