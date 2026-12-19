use crate::{
    exec::console,
    report::{report_batch_failure, report_warnings},
    util::fail_message,
};
use sporec_driver::{CheckedFiles, Host};
use std::ffi::OsString;
use std::process::ExitCode;

pub(crate) fn exec_run(
    file: &str,
    json: bool,
    allow_file_read: bool,
    args: Vec<OsString>,
) -> ExitCode {
    if let Some(project) = console::project(file) {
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
    let checked = match CheckedFiles::check(&[file]) {
        Ok(checked) => checked,
        Err(err) => return report_batch_failure(err, json),
    };
    report_warnings(&checked.sources, &checked.warnings, json, false);
    let host = if allow_file_read {
        Host::FileRead
    } else {
        Host::Pure
    };
    match checked.run_with(host) {
        Ok(value) => {
            if json {
                println!("{}", serde_json::json!({ "status": "ok", "value": value }));
            } else {
                println!("{value}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => fail_message(&message, json),
    }
}
