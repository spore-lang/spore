use sporec_codegen::aot::{Object, Scalar};
use sporec_driver::{CheckedFiles, cli};
use std::{
    fs,
    path::Path,
    process::{Command, ExitCode},
};

pub(super) fn build(file: &str, output: &Path, object: bool) -> ExitCode {
    let checked = match CheckedFiles::check(&[file]) {
        Ok(checked) => checked,
        Err(err) => return cli::report_failure(err, false),
    };
    cli::report_warnings(&checked.sources, &checked.warnings, false);
    let result = checked
        .native_object()
        .and_then(|code| publish(code, output, object).map_err(|e| e.to_string()));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => sporec_diagnostics::exit_with_message_error(&format!("native build: {e}"), false),
    }
}

fn publish(code: Object, output: &Path, object: bool) -> Result<(), Box<dyn std::error::Error>> {
    if !object && code.params != 0 {
        return Err(
            "executable entry must take no arguments; use --object for Int parameters".into(),
        );
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let stage = tempfile::tempdir_in(parent)?;
    let dir = stage.path();
    fs::write(dir.join("program.o"), code.bytes)?;
    let artifact = if object {
        "program.o"
    } else {
        fs::write(dir.join("entry.c"), include_bytes!("entry.c"))?;
        let kind = match code.result {
            Scalar::Int => "-DSPORE_INT",
            Scalar::Bool => "-DSPORE_BOOL",
            Scalar::Unit => "-DSPORE_UNIT",
        };
        let status = Command::new("cc")
            .current_dir(dir)
            .args([kind, "entry.c", "program.o", "-o", "app"])
            .status()
            .map_err(|e| format!("could not start cc: {e}"))?;
        if !status.success() {
            return Err(format!("cc failed: {status}").into());
        }
        "app"
    };
    // Publish only completed output, without following or replacing an existing path.
    fs::hard_link(dir.join(artifact), output).map_err(|e| format!("{}: {e}", output.display()))?;
    Ok(())
}
