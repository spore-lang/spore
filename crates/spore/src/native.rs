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
    host: Option<&Path>,
) -> ExitCode {
    let inline = target::script_mode(file, inline);
    let (package, program) = match target::resolve_with_host(file, inline, host) {
        Err(err) => return cli::report_failure(err, false),
        Ok(ResolvedScript::Application(snapshot)) => {
            if snapshot.cabi_build().is_some() {
                if permissions != Permissions::default() {
                    return fail_message(
                        "basic-cli permissions are unavailable for C ABI builds",
                        false,
                    );
                }
                if host.is_some() {
                    return fail_message("--host is unavailable for C ABI builds", false);
                }
                let checked = match snapshot.check() {
                    Ok(checked) => checked,
                    Err(err) => return cli::report_failure(err, false),
                };
                cli::report_warnings(&checked.sources, &checked.warnings, false);
                let artifacts = match checked.emit_cabi_artifacts(output.as_deref()) {
                    Ok(artifacts) => artifacts,
                    Err(err) => return fail_message(&err, false),
                };
                println!("built C ABI artifacts in {}:", artifacts.out_dir.display());
                for file in artifacts.files {
                    println!("  {}", file.display());
                }
                return ExitCode::SUCCESS;
            }
            if snapshot.is_platform_only() {
                return fail_message(
                    &format!(
                        "platform package '{}' requires [platform.c-abi] or [build.c-abi] to build C ABI artifacts",
                        snapshot.name()
                    ),
                    false,
                );
            }
            (
                (!inline).then(|| snapshot.name().to_owned()),
                console::compile(snapshot, &permissions),
            )
        }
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

pub(crate) fn install(target: &str, host: Option<&Path>) -> ExitCode {
    let (snapshot, tool) = match target::tool(target, true, host) {
        Ok(pair) => pair,
        Err(err) => return cli::report_failure(err, false),
    };
    let program = match console::compile(snapshot, &Permissions::default()) {
        Ok(program) => program,
        Err(err) => return cli::report_failure(err, false),
    };
    match prepare_tool(program, tool) {
        Ok((_, source)) => {
            println!("installed {source}");
            ExitCode::SUCCESS
        }
        Err(err) => fail_message(&err.to_string(), false),
    }
}

fn prepare_tool(
    program: Prepared,
    tool: Tool,
) -> Result<(build::Runnable, String), Box<dyn std::error::Error>> {
    let app = build::runnable(program)?;
    let source = tool
        .ready()
        .map_err(|e| format!("cannot save tool receipt: {e}"))?;
    Ok((app, source))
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
    let app = if let Some(tool) = tool {
        let (app, source) = prepare_tool(program, tool)?;
        eprintln!("running {source}");
        app
    } else {
        build::runnable(program)?
    };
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
