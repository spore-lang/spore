//! `spore` — Spore language CLI.

mod bundle;
mod cli;
mod exec;
mod native;
mod target;
mod util;

use cli::{Cmd, build_parser};
use std::process::ExitCode;

fn main() -> ExitCode {
    match bundle::launch() {
        Ok(Some(status)) => return status,
        Err(err) => return util::fail_message(&err.to_string(), false),
        Ok(None) => (),
    }
    let cmd = build_parser().run();
    match cmd {
        Cmd::Doc(options) => exec::doc::exec(options),
        Cmd::Check {
            files,
            verbose,
            json,
            deny_warnings,
        } => exec::check::exec_check(&files, verbose, json, deny_warnings),
        Cmd::Run {
            file,
            json,
            allow_file_read,
            permissions,
            args,
        } => exec::run::exec_run(&file, json, allow_file_read, permissions, args),
        Cmd::Build {
            file,
            output,
            permissions,
            native,
        } => {
            let result = match native {
                Some(sdk) => native::build(&file, output, permissions, &sdk),
                None => bundle::build(&file, output, permissions),
            };
            match result {
                Ok(path) => {
                    println!("built {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(err) => util::fail_message(&err.to_string(), false),
            }
        }
        Cmd::Fetch { file } => {
            let Some(root) = target::project(&file) else {
                return util::fail_message("expected a project directory or spore.toml", false);
            };
            match sporec_driver::platform::fetch(root) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => util::fail_message(&err, false),
            }
        }
        Cmd::Test { file } => exec::check::exec_test(&file),
        Cmd::New { name } => exec::scaffold::exec_new(&name),
        Cmd::Watch {
            files,
            json,
            deny_warnings,
        } => exec::watch::exec_watch(&files, json, deny_warnings),
        Cmd::Format { check, diff, files } => exec::format::exec_format(check, diff, &files),
    }
}
