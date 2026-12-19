use crate::{cli::Permissions, exec::console, native, util::fail_message};
use sporec_driver::{Host, cli, platform::Checked};
use std::ffi::OsString;
use std::process::ExitCode;

pub(crate) fn exec_run(
    file: &str,
    json: bool,
    allow_file_read: bool,
    interpret: bool,
    permissions: Permissions,
    args: Vec<OsString>,
) -> ExitCode {
    if let Some(project) = crate::target::project(file) {
        if allow_file_read || json {
            return fail_message(
                "platform projects do not accept --json or --allow-file-read",
                json,
            );
        }
        let checked = match Checked::load(project) {
            Ok(checked) => checked,
            Err(err) => return cli::report_failure(err, false),
        };
        cli::report_warnings(&checked.sources, &checked.warnings, false);
        if !interpret {
            return match console::compile(&checked, &permissions) {
                Ok(program) => native::run(program, checked.name(), args, false),
                Err(message) => fail_message(&message, false),
            };
        }
        return match console::link(checked, &permissions) {
            Ok(program) => program.run(args, &permissions),
            Err(message) => fail_message(&message, false),
        };
    }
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
        return cli::run(file, allow_file_read, json);
    }
    let host = if allow_file_read {
        Host::FileRead
    } else {
        Host::Pure
    };
    match native::script(file, host, json) {
        Ok(program) => native::run(program, file, args, json),
        Err(code) => code,
    }
}
