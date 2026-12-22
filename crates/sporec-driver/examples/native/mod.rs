use sporec_driver::build::{Program, executable};
use std::{env, process::Command};

pub fn execute(program: Program) -> Result<String, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let app = root.join(format!("app{}", env::consts::EXE_SUFFIX));
    executable(program, &app)?;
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
