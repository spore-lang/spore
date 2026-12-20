//! `spore` — Spore language CLI.

mod cli;
mod exec;
mod native;
mod target;
mod util;

use cli::{Cmd, build_parser};
use sporec_driver::platform::{self, Packages};
use std::process::ExitCode;

fn packages(file: &str, command: Packages<'_>) -> ExitCode {
    let Some(root) = target::project(file) else {
        return util::fail_message("expected a project directory or spore.toml", false);
    };
    match platform::packages(root, command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => util::fail_message(&err, false),
    }
}

fn main() -> ExitCode {
    match build_parser().run() {
        Cmd::Cache(remove) => sporec_driver::build::inspect_cache(remove),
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
            interpret,
            permissions,
            args,
        } => exec::run::exec_run(&file, json, allow_file_read, interpret, permissions, args),
        Cmd::Build {
            file,
            output,
            permissions,
        } => native::build(&file, output, permissions),
        Cmd::Fetch { file, locked } => packages(&file, Packages::Fetch { locked }),
        Cmd::Update { file } => packages(&file, Packages::Update),
        Cmd::Add { package, file } => packages(&file, Packages::Add(&package)),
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
