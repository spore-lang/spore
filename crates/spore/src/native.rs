//! A prepared native application is either published as an independent file
//! or run under a lease on its verified executable.
use crate::{cli::Permissions, exec::console, target, util::fail_message};
use sporec_driver::{
    Host,
    build::{self, Prepared},
    cli,
    platform::{ResolvedScript, Tool},
};
use std::{
    env::consts::EXE_SUFFIX,
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

pub(crate) fn build(
    file: &str,
    inline: bool,
    output: Option<PathBuf>,
    permissions: Permissions,
) -> ExitCode {
    let inline = target::script_mode(file, inline);
    let (package, program) = match target::resolve(file, inline) {
        Err(err) => return cli::report_failure(err, false),
        Ok(ResolvedScript::Application(snapshot)) => (
            (!inline).then(|| snapshot.name().to_owned()),
            console::compile(snapshot, &permissions),
        ),
        Ok(ResolvedScript::Standalone(files)) => {
            if permissions != Permissions::default() {
                return fail_message("basic-cli permissions require a platform project", false);
            }
            (None, Prepared::standalone(files, Host::Pure, false))
        }
    };
    let Some(name) = package
        .as_deref()
        .or_else(|| Path::new(file).file_stem()?.to_str())
    else {
        return fail_message("missing script name", false);
    };
    let path = output.unwrap_or_else(|| Path::new("target").join(format!("{name}{EXE_SUFFIX}")));
    let program = match program {
        Ok(p) => p,
        Err(err) => return cli::report_failure(err, false),
    };
    if let Err(error) = build::executable(program, &path) {
        return fail_message(&error.to_string(), false);
    }
    println!("built {}", path.display());
    ExitCode::SUCCESS
}

pub(crate) fn run(
    program: Prepared,
    name: &str,
    args: Vec<OsString>,
    json: bool,
    tool: Option<Tool>,
) -> ExitCode {
    execute(program, name, args, json, tool).unwrap_or_else(|e| fail_message(&e.to_string(), json))
}

fn execute(
    program: Prepared,
    name: &str,
    args: Vec<OsString>,
    json: bool,
    tool: Option<Tool>,
) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let app = build::runnable(program)?;
    if let Some(tool) = tool {
        let source = tool
            .ready()
            .map_err(|e| format!("cannot save tool receipt: {e}"))?;
        eprintln!("running {source}");
    }
    let output = app.run(|path| {
        let mut cmd = Command::new(path);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::arg0(&mut cmd, name);
        #[cfg(not(unix))]
        let _ = name;
        cmd.args(&args);
        if json {
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        }
        cmd
    })?;
    if json {
        if !output.status.success() {
            return Err(String::from_utf8(output.stderr)?.trim_end().into());
        }
        let text = String::from_utf8(output.stdout)?;
        let value = text.strip_suffix('\n').ok_or("missing native result")?;
        sporec_diagnostics::print_json(&serde_json::json!({ "status":"ok", "value":value }));
        return Ok(ExitCode::SUCCESS);
    }
    let status = output.status;
    let Some(code) = status.code() else {
        return Err(format!("native program failed: {status}").into());
    };
    Ok(ExitCode::from(u8::try_from(code)?))
}
