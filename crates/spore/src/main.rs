//! `spore` — Spore language CLI.

mod cli;
mod exec;
mod native;
mod target;
mod util;

use cli::Cmd;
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

fn inspect(file: &str, package: Option<&str>, json: bool) -> ExitCode {
    let Some(root) = target::project(file) else {
        return util::fail_message("expected a project directory or spore.toml", json);
    };
    if let Some(name) = package {
        let report = match platform::why(root, name) {
            Ok(report) => report,
            Err(e) => return util::fail_message(&e, json),
        };
        if json {
            sporec_diagnostics::print_json(&report);
        } else {
            println!("{}@{}", report.name, report.version);
            for edge in report.edges {
                println!("  {} -> {} ({})", edge.from, edge.to, edge.requirement);
            }
        }
    } else {
        let plan = match platform::preview(root) {
            Ok(plan) => plan,
            Err(e) => return util::fail_message(&e, json),
        };
        if json {
            sporec_diagnostics::print_json(&plan);
        } else if !plan.lock_changed {
            println!("No dependency changes");
        } else if plan.changes.is_empty() {
            println!("Would update spore.lock without changing registry versions");
        } else {
            println!("Would update spore.lock:");
            for change in plan.changes {
                println!(
                    "  {}: {} -> {}",
                    change.name,
                    change.from.as_deref().unwrap_or("-"),
                    change.to.as_deref().unwrap_or("-")
                );
            }
        }
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    match cli::parse() {
        Cmd::Cache(remove) => sporec_driver::build::inspect_cache(remove),
        Cmd::Doc(options) => exec::doc::exec(options),
        Cmd::CheckFill {
            file,
            hole,
            expr,
            apply,
        } => exec::check::exec_check_fill(&file, &hole, &expr, apply),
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
        Cmd::Tool {
            target,
            fetch,
            permissions,
            args,
        } => exec::run::tool(&target, fetch, permissions, args),
        Cmd::Why {
            package,
            file,
            json,
        } => inspect(&file, Some(&package), json),
        Cmd::Update {
            file,
            dry_run: true,
            json,
        } => inspect(&file, None, json),
        Cmd::Update { json: true, .. } => {
            util::fail_message("--json requires --dry-run for update", true)
        }
        Cmd::Update { file, .. } => packages(&file, Packages::Update),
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
