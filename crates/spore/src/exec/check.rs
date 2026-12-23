use crate::{
    target::{checked, project, resolve, resolve_sp_targets, script_mode},
    util::fail_message,
};
use sporec_driver::{CheckFailure, Fill, cli, platform::CheckedScript};
use std::{fs, io::Write, path::Path, process::ExitCode};

pub(crate) fn exec_check(
    files: &[String],
    script: bool,
    verbose: bool,
    json: bool,
    deny: bool,
) -> ExitCode {
    let single = match files {
        [] => Some("."),
        [file] => Some(file.as_str()),
        _ => None,
    };
    let inline = single.is_some_and(|file| script_mode(file, script));
    if script || inline || single.and_then(project).is_some() {
        let Some(file) = single else {
            return fail_message("expected one script path", json);
        };
        let checked = match checked(file, inline) {
            Ok(CheckedScript::Application(app)) => app,
            Ok(CheckedScript::Standalone(plain)) => {
                return cli::report_files(&plain, verbose, json, deny);
            }
            Err(err) => return cli::report_failure(err, json),
        };
        if verbose && !json {
            println!(
                "checked platform {} ({})",
                checked.origin().package,
                checked.origin().target
            );
        }
        return cli::report_check(&checked.sources, &checked.warnings, json, deny);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let paths = match resolve_sp_targets(files, &cwd) {
        Ok(paths) => paths,
        Err(message) => return fail_message(&message, json),
    };
    let path_strings: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let path_refs: Vec<&str> = path_strings.iter().map(String::as_str).collect();
    cli::check(&path_refs, verbose, json, deny)
}

fn apply_fill(
    edit: &Fill,
    verify: impl FnOnce() -> Result<Fill, CheckFailure>,
) -> Result<(), CheckFailure> {
    let path = Path::new(&edit.file);
    let io = |e: std::io::Error| {
        CheckFailure::Message(format!("cannot apply fill to '{}': {e}", edit.file))
    };
    if !fs::symlink_metadata(path).map_err(io)?.is_file() {
        return Err(CheckFailure::Message(
            "fill target must be a regular file, not a link".into(),
        ));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(io)?;
    file.try_lock().map_err(|e| io(e.into()))?;
    let original = fs::read_to_string(path).map_err(io)?;
    let stale = || CheckFailure::Message("fill target changed; check the original again".into());
    if original.get(edit.byte_start..edit.byte_end) != Some("@{}") {
        return Err(stale());
    }
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(io)?;
    temp.write_all(&original.as_bytes()[..edit.byte_start])
        .map_err(io)?;
    temp.write_all(edit.replacement.as_bytes()).map_err(io)?;
    temp.write_all(&original.as_bytes()[edit.byte_end..])
        .map_err(io)?;
    temp.as_file()
        .set_permissions(file.metadata().map_err(io)?.permissions())
        .map_err(io)?;
    // Re-resolve the entire dependency graph, not just the edited token.
    if &verify()? != edit || fs::read_to_string(path).map_err(io)? != original {
        return Err(stale());
    }
    temp.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}

pub(crate) fn exec_check_fill(
    file: &str,
    script: bool,
    id: &str,
    expression: &str,
    apply: bool,
) -> ExitCode {
    let verify = || resolve(file, script_mode(file, script))?.check_fill(id, expression);
    let result = verify().and_then(|edit| {
        if apply {
            apply_fill(&edit, verify)?;
        }
        Ok(edit)
    });
    match result {
        Ok(edit) => {
            sporec_diagnostics::print_json(&edit);
            ExitCode::SUCCESS
        }
        Err(err) => cli::report_failure(err, true),
    }
}

pub(crate) fn exec_test(file: &str, script: bool) -> ExitCode {
    let result = checked(file, script).map(|target| match target {
        CheckedScript::Application(app) => app.tests(),
        CheckedScript::Standalone(plain) => plain.tests(),
    });
    let tests = match result {
        Ok(tests) if tests.is_empty() => return fail_message("no test_ functions found", false),
        Ok(tests) => tests,
        Err(err) => return cli::report_failure(err, false),
    };
    let mut status = ExitCode::SUCCESS;
    for (name, test) in tests {
        match test {
            Ok(true) => println!("ok {name}"),
            other => {
                status = ExitCode::FAILURE;
                eprintln!(
                    "FAILED {name}: {}",
                    other.err().as_deref().unwrap_or("returned false")
                );
            }
        }
    }
    status
}
