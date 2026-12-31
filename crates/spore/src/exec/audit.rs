use super::console;
use crate::target;
use sporec_driver::{
    CheckFailure, cli,
    platform::{
        CheckedScript,
        audit::{Audit, Declaration},
    },
};
use std::{path::Path, process::ExitCode};

pub(crate) fn run(file: &str, host: Option<&Path>, json: bool) -> ExitCode {
    let checked = target::resolve_with_host(file, target::script_mode(file, false), host)
        .and_then(|target| target.check());
    let report = match checked {
        Err(e) => return cli::report_failure(e, json),
        Ok(CheckedScript::Standalone(files)) => files.audit(),
        Ok(CheckedScript::Application(app)) => match console::audit(&app) {
            Ok(report) => report,
            Err(message) if !app.has_provider() => {
                // A mismatched launcher cannot vouch for any binding.
                let audit = app.audit();
                if json {
                    sporec_diagnostics::print_json(&serde_json::json!({
                        "status": "error", "message": message, "audit": audit,
                    }));
                    return ExitCode::FAILURE;
                }
                display(&audit);
                return cli::report_failure(CheckFailure::Message(message), false);
            }
            Err(message) => return cli::report_failure(CheckFailure::Message(message), json),
        },
    };
    if json {
        sporec_diagnostics::print_json(&report);
    } else {
        display(&report);
    }
    ExitCode::SUCCESS
}

fn display(report: &Audit) {
    println!(
        "Entry  {}",
        report.entry.as_deref().map(label).unwrap_or("unknown")
    );
    if let (Some(platform), Some(target)) = (&report.platform, &report.target) {
        println!("Platform  {platform} ({target})");
    }
    if let Some(source) = &report.provider_source {
        println!("Provider  {source}");
    }
    println!(
        "{:20} {:>10} {:>10}",
        "Trust boundary", "Declared", "Reachable"
    );
    let groups = [
        ("Axioms", &report.axioms, true),
        ("Extern functions", &report.externs, false),
        ("Host I/O", &report.host_operations, false),
    ];
    for (title, declarations, logical) in groups {
        if title == "Host I/O" && report.provider_source.is_none() {
            continue;
        }
        let count = if report.entry.is_some() {
            declarations
                .iter()
                .filter(|d| if logical { d.logical } else { d.runtime } == Some(true))
                .count()
                .to_string()
        } else {
            "unknown".into()
        };
        println!("{title:20} {:>10} {count:>10}", declarations.len());
    }
    for (_, declarations, _) in groups {
        for d in declarations {
            display_declaration(d);
        }
    }
    if !report.required_capabilities.is_empty() {
        println!(
            "Required capabilities  {}",
            report.required_capabilities.join(", ")
        );
    }
    if !report.primitives.is_empty() {
        println!("Referenced primitives  {}", report.primitives.join(", "));
    }
    println!("Unresolved bindings  {}", report.unresolved);
}

fn label(name: &str) -> &str {
    match name {
        "#platform-connect" => "connect(app)",
        "#provider::link.instance" => "provider instance",
        "#provider::stdout.write_some" => "stdout.write_some",
        _ => name.strip_prefix("#root.").unwrap_or(name),
    }
}

fn display_declaration(d: &Declaration) {
    let location = &d.location;
    let kind = if d.implicit { " (implicit extern)" } else { "" };
    println!("\n{}{} : {}", label(&d.name), kind, d.signature);
    if let (Some(logical), Some(runtime)) = (d.logical, d.runtime) {
        println!("  logical {logical}   runtime {runtime}");
    }
    println!("  {}:{}", location.file, location.range.start.line);
    if let Some(p) = &d.provider {
        println!("  bound to {p}");
    }
    if !d.path.is_empty() {
        println!(
            "  {}",
            d.path
                .iter()
                .map(|s| label(s))
                .collect::<Vec<_>>()
                .join(" -> ")
        );
    }
}
