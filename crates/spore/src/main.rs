//! `spore` — Spore language CLI.

mod cli;
mod exec;
mod native;
mod target;
mod util;

use cli::{Cmd, SelfCmd};
use sporec_driver::platform::{self, Packages, Resolution};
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

enum Inspection<'a> {
    Why(&'a str),
    Preview(Resolution),
}

fn inspect(file: &str, script: bool, query: Inspection<'_>, json: bool) -> ExitCode {
    let inline = target::script_mode(file, script);
    let root = if inline {
        file.as_ref()
    } else if let Some(root) = target::project(file) {
        root
    } else {
        return util::fail_message("expected a project directory or spore.toml", json);
    };
    match query {
        Inspection::Why(name) => {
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
        }
        Inspection::Preview(mode) => {
            let preview = if inline {
                mode.preview_script(root)
            } else {
                mode.preview(root)
            };
            let plan = match preview {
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
        #[cfg(unix)]
        Cmd::PackHost { dir, output } => host_result(platform::worker::pack(&dir, &output)),
        #[cfg(unix)]
        Cmd::InstallHost { source, sha256 } => {
            host_result(platform::worker::install(&source, &sha256))
        }
        #[cfg(not(unix))]
        Cmd::PackHost { .. } | Cmd::InstallHost { .. } => {
            util::fail_message("text workers require Unix", false)
        }
        Cmd::Install { target, host } => native::install(&target, host.as_deref()),
        Cmd::Uninstall { target } => match platform::Tool::uninstall(&target) {
            Ok(()) => {
                println!("uninstalled {target}");
                ExitCode::SUCCESS
            }
            Err(err) => util::fail_message(&format!("cannot uninstall '{target}': {err}"), false),
        },
        Cmd::Tool {
            host,
            target,
            fetch,
            permissions,
            args,
        } => exec::run::tool(&target, fetch, permissions, args, host),
        Cmd::Why {
            script,
            package,
            file,
            json,
        } => inspect(&file, script, Inspection::Why(&package), json),
        Cmd::Resolve {
            script,
            file,
            mode,
            dry_run: true,
            json,
        } => inspect(&file, script, Inspection::Preview(mode), json),
        Cmd::Resolve {
            mode, json: true, ..
        } => {
            let name = match mode {
                Resolution::Update => "update",
                Resolution::Sync { .. } => "sync",
            };
            util::fail_message(&format!("--json requires --dry-run for {name}"), true)
        }
        Cmd::Resolve {
            file, script, mode, ..
        } => packages(&file, script, mode.command()),
        Cmd::Add { package, file } => packages(&file, false, Packages::Add(&package)),
        Cmd::Remove { package, file } => packages(&file, false, Packages::Remove(&package)),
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
        Cmd::SelfCmd(sub) => match sub {
            SelfCmd::Info { json } => exec::self_cmd::info(json),
            SelfCmd::Update {
                version,
                check,
                json,
            } => exec::self_cmd::update(version.as_deref(), check, json),
            SelfCmd::Uninstall { purge_cache, json } => {
                exec::self_cmd::uninstall(purge_cache, json)
            }
        },
    }
}

#[cfg(unix)]
fn host_result(result: Result<String, String>) -> ExitCode {
    match result {
        Ok(msg) => {
            println!("{msg}");
            ExitCode::SUCCESS
        }
        Err(e) => util::fail_message(&e, false),
    }
}
