//! The CLI lowers the checked snapshot in-process. The same native application
//! is either published to the output directory or run from a private one.
use crate::{cli::Permissions, exec::console, target::project, util::fail_message};
use sporec_driver::{
    CheckedFiles, Host,
    build::{self, Program},
    cli,
    platform::{Checked, Tool},
};
use std::{
    env::consts::EXE_SUFFIX,
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

pub(crate) fn build(file: &str, output: Option<PathBuf>, permissions: Permissions) -> ExitCode {
    let (name, program) = if let Some(root) = project(file) {
        let checked = match Checked::load(root) {
            Ok(checked) => checked,
            Err(err) => return cli::report_failure(err, false),
        };
        cli::report_warnings(&checked.sources, &checked.warnings, false);
        (
            checked.name().to_owned(),
            console::compile(&checked, &permissions),
        )
    } else {
        if permissions != Permissions::default() {
            return fail_message("basic-cli permissions require a platform project", false);
        }
        let Some(name) = Path::new(file).file_stem() else {
            return fail_message("missing script name", false);
        };
        let program = match script(file, Host::Pure, false) {
            Ok(p) => p,
            Err(code) => return code,
        };
        (name.to_string_lossy().into_owned(), Ok(program))
    };
    let path = output.unwrap_or_else(|| Path::new("target").join(format!("{name}{EXE_SUFFIX}")));
    let program = match program {
        Ok(p) => p,
        Err(msg) => return fail_message(&msg, false),
    };
    if let Err(error) = build::executable(program, &path) {
        return fail_message(&error.to_string(), false);
    }
    println!("built {}", path.display());
    ExitCode::SUCCESS
}

pub(crate) fn script(file: &str, host: Host, json: bool) -> Result<Program, ExitCode> {
    let checked = CheckedFiles::check(&[file]).map_err(|e| cli::report_failure(e, json))?;
    cli::report_warnings(&checked.sources, &checked.warnings, json);
    checked.native(host).map_err(|msg| fail_message(&msg, json))
}

pub(crate) fn run(
    program: Program,
    name: &str,
    args: Vec<OsString>,
    json: bool,
    tool: Option<Tool>,
) -> ExitCode {
    execute(program, name, args, json, tool).unwrap_or_else(|e| fail_message(&e.to_string(), json))
}

fn execute(
    program: Program,
    name: &str,
    args: Vec<OsString>,
    json: bool,
    tool: Option<Tool>,
) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(format!("app{EXE_SUFFIX}"));
    build::executable(program, &path)?;
    if let Some(tool) = tool {
        let source = tool
            .ready()
            .map_err(|e| format!("cannot save tool receipt: {e}"))?;
        eprintln!("running {source}");
    }
    let mut cmd = Command::new(path);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::arg0(&mut cmd, name);
    #[cfg(not(unix))]
    let _ = name;
    cmd.args(args);
    if json {
        let output = cmd.output()?;
        if !output.status.success() {
            return Err(String::from_utf8(output.stderr)?.trim_end().into());
        }
        let text = String::from_utf8(output.stdout)?;
        let value = text.strip_suffix('\n').ok_or("missing native result")?;
        sporec_diagnostics::print_json(&serde_json::json!({ "status":"ok", "value":value }));
        return Ok(ExitCode::SUCCESS);
    }
    let status = cmd.status()?;
    let Some(code) = status.code() else {
        return Err(format!("native program failed: {status}").into());
    };
    Ok(ExitCode::from(u8::try_from(code)?))
}
