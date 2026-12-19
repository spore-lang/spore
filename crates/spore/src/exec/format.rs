use crate::{target::resolve_sp_targets, util::fail_message};
use sporec_diagnostics::{SourceFile, render_diagnostics_human_with_sources};
use sporec_driver::diagnostics_for_parse_errors;
use std::path::Path;
use std::process::ExitCode;

pub(crate) fn exec_format(check: bool, diff: bool, files: &[String]) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let paths = match resolve_sp_targets(files, &cwd) {
        Ok(paths) => paths,
        Err(message) => return fail_message(&message, false),
    };

    let mut unformatted = Vec::new();
    let mut had_error = false;

    for path in &paths {
        let display = path.display().to_string();
        let source = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                eprintln!("error: failed to read `{display}`: {err}");
                had_error = true;
                continue;
            }
        };

        let formatted = match sporec_parser::format(&source) {
            Ok(text) => text,
            Err(err) => {
                let sf = SourceFile::new(display, source);
                let diags = diagnostics_for_parse_errors(&sf, &[err]);
                render_diagnostics_human_with_sources(&[sf], &diags);
                had_error = true;
                continue;
            }
        };

        if formatted == source {
            continue;
        }

        if diff {
            print_diff(path, &source, &formatted);
            unformatted.push(display);
        } else if check {
            eprintln!("unformatted: {display}");
            unformatted.push(display);
        } else if let Err(err) = std::fs::write(path, &formatted) {
            eprintln!("error: failed to write `{display}`: {err}");
            had_error = true;
        }
    }

    if had_error {
        return ExitCode::from(1);
    }
    if (check || diff) && !unformatted.is_empty() {
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn print_diff(path: &Path, original: &str, formatted: &str) {
    println!("--- {}", path.display());
    println!("+++ {}", path.display());
    let old_lines: Vec<&str> = original.lines().collect();
    let new_lines: Vec<&str> = formatted.lines().collect();
    let max = old_lines.len().max(new_lines.len());
    for i in 0..max {
        match (old_lines.get(i), new_lines.get(i)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => {
                println!("@@ line {} @@", i + 1);
                println!("-{a}");
                println!("+{b}");
            }
            (Some(a), None) => {
                println!("@@ line {} @@", i + 1);
                println!("-{a}");
            }
            (None, Some(b)) => {
                println!("@@ line {} @@", i + 1);
                println!("+{b}");
            }
            (None, None) => {}
        }
    }
}
