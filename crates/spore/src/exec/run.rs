use crate::{exec::console, util::fail_message};
use std::ffi::OsString;
use std::process::ExitCode;

pub(crate) fn exec_run(
    file: &str,
    json: bool,
    allow_file_read: bool,
    args: Vec<OsString>,
) -> ExitCode {
    if let Some(project) = crate::target::project(file) {
        if allow_file_read || json {
            return fail_message(
                "console platform projects do not accept --json or --allow-file-read",
                json,
            );
        }
        return console::run(project, args);
    }
    if !args.is_empty() {
        return fail_message(
            "extra runtime arguments are only supported for console platform projects",
            json,
        );
    }
    sporec_driver::cli::run(file, allow_file_read, json)
}
