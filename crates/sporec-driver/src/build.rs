use sporec_codegen::aot::{Object, Scalar};
use sporec_driver::{CheckedFiles, cli};
use std::{
    env, fs,
    path::Path,
    process::{Command, ExitCode},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) fn build(
    file: &str,
    output: &Path,
    object: bool,
    managed: bool,
    runtime: Option<&Path>,
) -> ExitCode {
    let checked = match CheckedFiles::check(&[file]) {
        Ok(checked) => checked,
        Err(err) => return cli::report_failure(err, false),
    };
    cli::report_warnings(&checked.sources, &checked.warnings, false);
    let result = publish(output, |dir| {
        if managed {
            if object {
                return Err("--object requires the scalar backend".into());
            }
            link_managed(dir, &checked.native_source()?, runtime, None)?;
            Ok("app")
        } else {
            if runtime.is_some() {
                return Err("--runtime requires --managed".into());
            }
            scalar(dir, checked.native_object()?, object)
        }
    });
    report(result)
}

fn report(result: Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => sporec_diagnostics::exit_with_message_error(&format!("native build: {e}"), false),
    }
}

fn publish(output: &Path, emit: impl FnOnce(&Path) -> Result<&'static str>) -> Result<()> {
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let stage = tempfile::tempdir_in(parent)?;
    let artifact = emit(stage.path())?;
    // Publish only completed output, without following or replacing an existing path.
    fs::hard_link(stage.path().join(artifact), output)
        .map_err(|e| format!("{}: {e}", output.display()))?;
    Ok(())
}

fn scalar(dir: &Path, code: Object, object: bool) -> Result<&'static str> {
    if !object && code.params != 0 {
        return Err(
            "executable entry must take no arguments; use --object for Int parameters".into(),
        );
    }
    fs::write(dir.join("program.o"), code.bytes)?;
    if object {
        return Ok("program.o");
    }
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
    Ok("app")
}

pub(super) fn link(host: &Path, policy: Option<&str>, output: &Path) -> ExitCode {
    report(publish(output, |dir| {
        let project: project::Project = serde_json::from_reader(std::io::stdin().lock())?;
        let permissions = policy
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        let source = project.compile(permissions)?;
        link_managed(dir, &source, None, Some(host))?;
        Ok("app")
    }))
}

mod project;

fn link_managed(
    dir: &Path,
    source: &str,
    runtime: Option<&Path>,
    host: Option<&Path>,
) -> Result<()> {
    let exe = env::current_exe()?;
    let sdk = runtime
        .unwrap_or_else(|| exe.parent().unwrap())
        .canonicalize()?;
    let library = sdk.join("libspore_rt.rlib");
    if !library.is_file() {
        return Err(format!(
            "missing {}; build spore-rt or pass --runtime DIR",
            library.display()
        )
        .into());
    }
    fs::write(dir.join("program.rs"), source)?;
    let mut rustc = Command::new("rustc");
    if let Some(host) = host {
        let host = host.canonicalize()?;
        let deps = host.parent().ok_or("missing library parent")?.join("deps");
        rustc
            .arg("--extern")
            .arg(format!("spore_batch={}", host.display()))
            .arg("-L")
            .arg(format!("dependency={}", deps.display()));
    }
    let status = rustc
        .current_dir(dir)
        // The workspace's release rlibs contain LLVM bitcode. Let the same
        // rustc consume it rather than the system linker (often older LLVM).
        .args(["--edition=2024", "-O", "-Clto=thin", "--extern"])
        .arg(format!("spore_rt={}", library.display()))
        .arg("-L")
        .arg(format!("dependency={}", sdk.join("deps").display()))
        .args(["program.rs", "-o", "app"])
        .status()
        .map_err(|e| format!("could not start rustc: {e}"))?;
    if !status.success() {
        return Err(format!("rustc failed: {status}").into());
    }
    Ok(())
}
