//! The SDK is a builder choice, never a path from an application manifest.
use crate::{cli::Permissions, exec::console, target::project};
use sporec_driver::{cli::report_warnings, platform::Checked};
use std::{
    env,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(crate) fn build(
    file: &str,
    output: Option<PathBuf>,
    permissions: Permissions,
    sdk: &Path,
) -> Result<PathBuf> {
    let mut compiler = Command::new(sdk.canonicalize()?.join("sporec"));
    let (name, request) = if let Some(root) = project(file) {
        let (checked, inputs) = Checked::native_inputs(root).map_err(|e| e.to_string())?;
        report_warnings(&checked.sources, &checked.warnings, false);
        let name = checked.name().to_owned();
        if checked.origin().target != "spore-basic-cli-v1" {
            return Err("native projects require basic-cli".into());
        }
        console::link(checked, &permissions)?;
        let host = env::current_exe()?.with_file_name("libspore_batch.rlib");
        if !host.is_file() {
            return Err("build the spore-batch release library beside spore".into());
        }
        compiler
            .arg("link")
            .arg("--host")
            .arg(host)
            .arg("--policy")
            .arg(serde_json::to_string(&permissions)?)
            .stdin(Stdio::piped());
        (name, Some(serde_json::to_vec(&inputs)?))
    } else {
        if permissions != Permissions::default() {
            return Err("basic-cli permissions require a platform project".into());
        }
        let name = Path::new(file)
            .file_stem()
            .ok_or("missing script name")?
            .to_string_lossy()
            .into_owned();
        compiler
            .args(["build", "--managed"])
            .arg(std::path::absolute(file)?);
        (name, None)
    };
    let path = output.unwrap_or_else(|| Path::new("target").join(name));
    let mut child = compiler.arg("-o").arg(&path).spawn()?;
    let sent = request.map(|bytes| child.stdin.take().unwrap().write_all(&bytes));
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("native compiler failed: {status}").into());
    }
    sent.transpose()?;
    Ok(path)
}
