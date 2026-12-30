//! `spore` — Spore language CLI.

mod cli;
mod exec;
mod native;
mod target;
mod util;

use cli::Cmd;
use sporec_driver::platform::{self, Packages};
use std::process::ExitCode;

fn packages(file: &str, script: bool, command: Packages<'_>) -> ExitCode {
    let result = if target::script_mode(file, script) {
        platform::script_packages(file.as_ref(), command)
    } else if let Some(root) = target::project(file) {
        platform::packages(root, command)
    } else {
        return util::fail_message("expected a project directory or spore.toml", false);
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => util::fail_message(&err, false),
    }
}

fn inspect(file: &str, script: bool, package: Option<&str>, json: bool) -> ExitCode {
    let inline = target::script_mode(file, script);
    let root = if inline {
        file.as_ref()
    } else if let Some(root) = target::project(file) {
        root
    } else {
        return util::fail_message("expected a project directory or spore.toml", json);
    };
    if let Some(name) = package {
        let explain = if inline {
            platform::why_script
        } else {
            platform::why
        };
        let report = match explain(root, name) {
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
        let preview = if inline {
            platform::preview_script
        } else {
            platform::preview
        };
        let plan = match preview(root) {
            Ok(plan) => plan,
            Err(e) => return util::fail_message(&e, json),
        };
        if json {
            sporec_diagnostics::print_json(&plan);
        } else if !plan.lock_changed {
            println!("No dependency changes");
        } else {
            let lock = if inline {
                format!("{file}.lock")
            } else {
                "spore.lock".to_owned()
            };
            if plan.changes.is_empty() {
                println!("Would update {lock} without changing registry versions");
                return ExitCode::SUCCESS;
            }
            println!("Would update {lock}:");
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
        Cmd::Audit { file, host, json } => exec::audit::run(&file, host.as_deref(), json),
        Cmd::Cache(remove) => sporec_driver::build::inspect_cache(remove),
        Cmd::Doc(options) => exec::doc::exec(options),
        Cmd::CheckFill {
            script,
            file,
            hole,
            expr,
            apply,
        } => exec::check::exec_check_fill(&file, script, &hole, &expr, apply),
        Cmd::Check {
            host,
            script,
            files,
            verbose,
            json,
            deny_warnings,
        } => exec::check::exec_check(
            &files,
            script,
            verbose,
            json,
            deny_warnings,
            host.as_deref(),
        ),
        Cmd::Run {
            options,
            file,
            permissions,
            args,
        } => exec::run::exec_run(&file, options, permissions, args),
        Cmd::Build {
            host,
            script,
            file,
            output,
            permissions,
        } => native::build(&file, script, output, permissions, host.as_deref()),
        Cmd::Fetch {
            script,
            file,
            locked,
        } => packages(&file, script, Packages::Fetch { locked }),
        Cmd::Search { query, json } => {
            let results = match platform::search(&query) {
                Ok(results) => results,
                Err(err) => return util::fail_message(&err, json),
            };
            if json {
                sporec_diagnostics::print_json(&results);
            } else if results.is_empty() {
                println!("No matching packages or tools");
            } else {
                for result in results {
                    println!("{result}");
                }
            }
            ExitCode::SUCCESS
        }
        Cmd::Install { target } => native::install(&target),
        Cmd::Tool {
            target,
            fetch,
            permissions,
            args,
        } => exec::run::tool(&target, fetch, permissions, args),
        Cmd::Why {
            script,
            package,
            file,
            json,
        } => inspect(&file, script, Some(&package), json),
        Cmd::Update {
            script,
            file,
            dry_run: true,
            json,
        } => inspect(&file, script, None, json),
        Cmd::Update { json: true, .. } => {
            util::fail_message("--json requires --dry-run for update", true)
        }
        Cmd::Update { file, script, .. } => packages(&file, script, Packages::Update),
        Cmd::Add { package, file } => packages(&file, false, Packages::Add(&package)),
        Cmd::Publish { mode, file, json } => {
            let Some(root) = target::project(&file) else {
                return util::fail_message("expected a project directory or spore.toml", json);
            };
            let report = match platform::publish(root, mode) {
                Ok(report) => report,
                Err(err) => return util::fail_message(&err, json),
            };
            if json {
                sporec_diagnostics::print_json(&report);
            } else if let Some(message) = &report.message {
                eprintln!("error: {message}");
            } else {
                println!(
                    "{} ({}): {}\n{}@{}\nSHA-256: {}",
                    report.status,
                    report.registry,
                    report.tag,
                    report.git,
                    report.rev,
                    report.sha256
                );
                if report.status == "pending" {
                    println!("Local tag only; nothing was pushed.");
                } else if report.status == "accepted" {
                    println!(
                        "Not yet indexed. Check again with `spore publish --status` at this commit."
                    );
                }
            }
            match report.status {
                "published" | "preview" => ExitCode::SUCCESS,
                "accepted" | "pending" | "unpublished" => ExitCode::from(3),
                _ => ExitCode::FAILURE,
            }
        }
        Cmd::Test {
            file,
            script,
            native,
        } => exec::check::exec_test(&file, script, native),
        Cmd::New { name } => exec::scaffold::exec_new(&name),
        Cmd::Watch {
            files,
            json,
            deny_warnings,
        } => exec::watch::exec_watch(&files, json, deny_warnings),
        Cmd::Format { check, diff, files } => exec::format::exec_format(check, diff, &files),
    }
}
