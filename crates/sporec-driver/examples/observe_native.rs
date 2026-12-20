//! Observe each requested binding in a fresh managed executable, never the VM.
mod observation;

use sporec_typeck::core::Image;
use std::{env, io, process::Command};

fn execute(image: &Image, name: &str) -> Result<String, Box<dyn std::error::Error>> {
    let program = sporec_codegen::aot::standalone(image, name, sporec_driver::Host::Pure)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let app = root.join(format!("app{}", env::consts::EXE_SUFFIX));
    sporec_driver::build::executable(program, &app)?;
    let output = Command::new(app).current_dir(root).env_clear().output()?;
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
