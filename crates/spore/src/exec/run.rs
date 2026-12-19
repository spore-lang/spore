use crate::{cli::Permissions, exec::console, util::fail_message};
use sporec_driver::{cli, platform::Checked};
use std::ffi::OsString;
use std::process::ExitCode;

pub(crate) fn exec_run(
    file: &str,
    json: bool,
    allow_file_read: bool,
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
        return match console::link(checked, &permissions) {
            Ok(program) => program.run(None, args, &permissions),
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
    cli::run(file, allow_file_read, json)
}
