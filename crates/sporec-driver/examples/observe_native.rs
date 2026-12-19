//! Observe each requested binding in a fresh managed executable, never the VM.
mod observation;

use sporec_typeck::core::Image;
use std::{env, fs, io, process::Command};

fn execute(image: &Image, name: &str) -> Result<String, Box<dyn std::error::Error>> {
    let source = sporec_codegen::aot::standalone(image, name)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(root.join("program.rs"), source)?;
    let exe = env::current_exe()?;
    let sdk = exe
        .ancestors()
        .nth(2)
        .ok_or("missing Cargo profile directory")?;
    let status = sporec_driver::managed_rustc(sdk, !cfg!(debug_assertions))?
        .current_dir(root)
        .args(["program.rs", "-o", "app"])
        .status()?;
    if !status.success() {
        return Err(format!("rustc failed: {status}").into());
    }
    let output = Command::new(root.join("app"))
        .current_dir(root)
        .env_clear()
        .output()?;
    if !output.stderr.is_empty() {
        let message = String::from_utf8(output.stderr)?;
        return Err(message.strip_suffix('\n').unwrap_or(&message).into());
    }
    if !output.status.success() {
        return Err(format!("native program failed: {}", output.status).into());
    }
    let text = String::from_utf8(output.stdout)?;
    Ok(text.strip_suffix('\n').ok_or("missing result line")?.into())
}

fn main() -> io::Result<()> {
    observation::run(|image, name| execute(image, name).map_err(|e| e.to_string()))
}
