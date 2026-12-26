//! Standalone scalar modules and host-native output. The compiler, application
//! runtime and provider ABI are one distribution unit. A project cannot supply
//! a linker, library or grant.
mod cache;
use crate::{CheckedFiles, Host, cli};
pub use cache::Prepared;
pub use spore_rt::aot::Entry;
use spore_rt::aot::text::{self, CAPACITY};
use sporec_codegen::aot::{Object, Scalar};
pub use sporec_codegen::aot::{Program, Wasm};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Output},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
static RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime"));
const OFFSET: usize = include!(concat!(env!("OUT_DIR"), "/offset"));
const APP: &str = if cfg!(windows) { "app.exe" } else { "app" };

#[derive(Clone, Copy, Debug)]
pub enum Target {
    Executable,
    Object,
    Managed,
    Wasm(Wasm),
}

pub fn build(file: &str, output: &Path, target: Target) -> ExitCode {
    let checked = match CheckedFiles::check(&[file]) {
        Ok(checked) => checked,
        Err(err) => return cli::report_failure(err, false),
    };
    cli::report_warnings(&checked.sources, &checked.warnings, false);
    let result = publish(output, false, |dir| match target {
        Target::Managed => stage(dir, checked.native(Host::Pure)?),
        Target::Wasm(mode) => {
            fs::write(dir.join("program.wasm"), checked.wasm_module(mode)?)?;
            Ok("program.wasm")
        }
        Target::Executable | Target::Object => scalar(
            dir,
            cache::object(&checked)?,
            matches!(target, Target::Object),
        ),
    });
    report(
        if matches!(target, Target::Wasm(_)) {
            "wasm"
        } else {
            "native"
        },
        result,
    )
}

fn report(kind: &str, result: Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => sporec_diagnostics::exit_with_message_error(&format!("{kind} build: {e}"), false),
    }
}

pub fn inspect_cache(remove: bool) -> ExitCode {
    report("native", cache::inspect(remove))
}

pub fn executable(program: impl Into<Prepared>, output: &Path) -> Result<()> {
    publish(output, true, |dir| stage(dir, program))
}

enum Artifact {
    Cached {
        path: PathBuf,
        bytes: Vec<u8>,
        _lease: fs::File,
    },
    Staged(tempfile::TempDir),
}

fn stage(dir: &Path, program: impl Into<Prepared>) -> Result<&'static str> {
    match program.into().finish(dir)? {
        Artifact::Cached { bytes, .. } => cache::write_app(dir, &bytes)?,
        Artifact::Staged(temp) => fs::rename(temp.path().join(APP), dir.join(APP))?,
    }
    Ok(APP)
}

pub struct Runnable(Artifact);

pub fn runnable(program: impl Into<Prepared>) -> Result<Runnable> {
    program.into().finish(&std::env::temp_dir()).map(Runnable)
}

impl Runnable {
    pub fn run(self, command: impl Fn(&Path) -> Command) -> Result<Output> {
        let dir = match self.0 {
            Artifact::Staged(dir) => dir,
            Artifact::Cached {
                path,
                bytes,
                _lease,
            } => {
                // A trusted cache may be mounted noexec. Fall back only
                // before a child starts, never on a nonzero exit or wait error.
                if let Ok(child) = command(&path).spawn() {
                    drop(bytes);
                    return Ok(child.wait_with_output()?);
                }
                let dir = tempfile::tempdir()?;
                cache::write_app(dir.path(), &bytes)?;
                dir
            }
        };
        Ok(command(&dir.path().join(APP)).spawn()?.wait_with_output()?)
    }
}

fn publish(
    output: &Path,
    rebuild: bool,
    emit: impl FnOnce(&Path) -> Result<&'static str>,
) -> Result<()> {
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let stage = tempfile::tempdir_in(parent)?;
    let artifact = stage.path().join(emit(stage.path())?);
    if rebuild && output.try_exists()? {
        if !fs::symlink_metadata(output)?.is_file() || !previous(output)? {
            return Err(format!("refusing to overwrite {}", output.display()).into());
        }
        fs::rename(artifact, output)?;
    } else {
        fs::hard_link(artifact, output).map_err(|e| format!("{}: {e}", output.display()))?;
    }
    Ok(())
}

fn previous(path: &Path) -> Result<bool> {
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() < (OFFSET + CAPACITY) as u64 {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(OFFSET as u64))?;
    let mut slot = vec![0; CAPACITY];
    file.read_exact(&mut slot)?;
    Ok(text::metadata(&slot).is_ok())
}

fn link(dir: &Path, program: Program) -> Result<()> {
    let (code, data) = program.compile()?;
    let mut binary = RUNTIME.to_vec();
    text::install(&mut binary[OFFSET..OFFSET + CAPACITY], &code, &data)?;
    cache::write_app(dir, &binary)?;
    #[cfg(target_os = "macos")]
    for args in [
        &[
            "--force",
            "--sign",
            "-",
            "--identifier",
            "org.spore-lang.app",
        ][..],
        &["--verify", "--strict"],
    ] {
        let output = Command::new("/usr/bin/codesign")
            .args(args)
            .arg(dir.join(APP))
            .output()?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
        }
    }
    Ok(())
}

fn scalar(dir: &Path, code: Object, object: bool) -> Result<&'static str> {
    if !object && code.params != 0 {
        return Err(
            "executable entry must take no arguments; use --object or --wasm for Int parameters"
                .into(),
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
