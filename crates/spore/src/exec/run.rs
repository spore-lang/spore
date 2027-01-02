use crate::{
    cli::{Permissions, RunOptions},
    exec::console,
    native,
    util::fail_message,
};
use sporec_driver::{
    Host,
    build::Prepared,
    cli,
    platform::{ResolvedScript, Snapshot, Tool},
};
use std::ffi::OsString;
use std::process::ExitCode;

pub(crate) fn tool(
    target: &str,
    fetch: bool,
    permissions: Permissions,
    args: Vec<OsString>,
    host: Option<std::path::PathBuf>,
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
        return exec_run(
            target,
            RunOptions {
                host,
                ..RunOptions::default()
            },
            permissions,
            args,
        );
    }
    match crate::target::tool(target, fetch, host.as_deref()) {
        Ok((snapshot, tool)) => {
            let name = snapshot.name().to_owned();
            project(snapshot, &name, Some(tool), permissions, args)
        }
        Err(err) => cli::report_failure(err, false),
    }
}

fn project(
    snapshot: Snapshot,
    argv0: &str,
    tool: Option<Tool>,
    permissions: Permissions,
    args: Vec<OsString>,
) -> ExitCode {
    match console::compile(snapshot, &permissions) {
        Ok(program) => native::run(program, argv0, args, false, tool),
        Err(err) => cli::report_failure(err, false),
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
        host,
    } = options;
    let inline = crate::target::script_mode(file, script);
    let files = match crate::target::resolve_with_host(file, inline, host.as_deref()) {
        Err(err) => return cli::report_failure(err, json),
        Ok(ResolvedScript::Standalone(files)) => files,
        Ok(ResolvedScript::Application(snapshot)) => {
            if snapshot.is_platform_only() {
                return fail_message(
                    "cannot run a standalone platform package without an application entry",
                    json,
                );
            }
            if snapshot.cabi_build().is_some() && host.is_none() {
                return fail_message(
                    &format!(
                        "application '{}' targets C ABI; run `spore build` and link it from a C host",
                        snapshot.name()
                    ),
                    json,
                );
            }
            if allow_file_read || json {
                return fail_message(
                    "platform projects do not accept --json or --allow-file-read",
                    json,
                );
            }
            let argv0 = if inline { file } else { snapshot.name() }.to_owned();
            if !interpret {
                return project(snapshot, &argv0, None, permissions, args);
            }
            let checked = match snapshot.check() {
                Ok(checked) => checked,
                Err(err) => return cli::report_failure(err, false),
            };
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
        return match files.check() {
            Ok(checked) => cli::run_checked(&checked, allow_file_read, json),
            Err(err) => cli::report_failure(err, json),
        };
    }
    let host = if allow_file_read {
        Host::FileRead
    } else {
        Host::Pure
    };
    match Prepared::standalone(files, host, json) {
        Ok(program) => native::run(program, file, args, json, None),
        Err(err) => cli::report_failure(err, json),
    }
}
