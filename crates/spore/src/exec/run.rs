use crate::{
    cli::{Permissions, RunOptions},
    exec::console,
    native,
    util::fail_message,
};
use sporec_driver::{
    Host, cli,
    platform::{Checked, CheckedScript, Tool},
};
use std::ffi::OsString;
use std::process::ExitCode;

pub(crate) fn tool(
    target: &str,
    fetch: bool,
    permissions: Permissions,
    args: Vec<OsString>,
) -> ExitCode {
    if matches!(target, "." | ".." | "spore.toml")
        || target.contains(std::path::is_separator)
        || (!target.contains('@') && target.ends_with(".sp"))
    {
        if fetch {
            return fail_message(
                "--fetch requires a registry tool name; use `spore fetch` for a local project",
                false,
            );
        }
        return exec_run(target, RunOptions::default(), permissions, args);
    }
    match Checked::tool(target, fetch) {
        Ok((checked, tool)) => {
            let name = checked.name().to_owned();
            project(checked, &name, Some(tool), permissions, args)
        }
        Err(err) => cli::report_failure(err, false),
    }
}

fn project(
    checked: Checked,
    argv0: &str,
    tool: Option<Tool>,
    permissions: Permissions,
    args: Vec<OsString>,
) -> ExitCode {
    cli::report_warnings(&checked.sources, &checked.warnings, false);
    match console::compile(&checked, &permissions) {
        Ok(program) => native::run(program, argv0, args, false, tool),
        Err(message) => fail_message(&message, false),
    }
}

pub(crate) fn exec_run(
    file: &str,
    options: RunOptions,
    permissions: Permissions,
    args: Vec<OsString>,
) -> ExitCode {
    let RunOptions {
        script,
        json,
        allow_file_read,
        interpret,
    } = options;
    let inline = crate::target::script_mode(file, script);
    let target = match crate::target::checked(file, inline) {
        Ok(checked) => checked,
        Err(err) => return cli::report_failure(err, json),
    };
    let checked = match target {
        CheckedScript::Standalone(checked) => checked,
        CheckedScript::Application(checked) => {
            if allow_file_read || json {
                return fail_message(
                    "platform projects do not accept --json or --allow-file-read",
                    json,
                );
            }
            let argv0 = if inline { file } else { checked.name() }.to_owned();
            if !interpret {
                return project(checked, &argv0, None, permissions, args);
            }
            cli::report_warnings(&checked.sources, &checked.warnings, false);
            return match console::link(checked, &permissions) {
                Ok(program) => program.run(argv0, args, &permissions),
                Err(message) => fail_message(&message, false),
            };
        }
    };
    if permissions != Permissions::default() {
        return fail_message("basic-cli permissions require a platform project", json);
    }
    if !args.is_empty() {
        return fail_message(
            "extra runtime arguments are only supported for platform projects",
            json,
        );
    }
    if interpret {
        return cli::run_checked(&checked, allow_file_read, json);
    }
    let host = if allow_file_read {
        Host::FileRead
    } else {
        Host::Pure
    };
    match native::script(&checked, host, json) {
        Ok(program) => native::run(program, file, args, json, None),
        Err(code) => code,
    }
}
