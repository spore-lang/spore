//! `spore` — Spore language CLI.

mod cli;
mod exec;
mod target;
mod util;

use cli::{Cmd, build_parser};
use std::process::ExitCode;

fn main() -> ExitCode {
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
