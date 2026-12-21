use std::{env, io, process::Command};

// Resolve the companion beside this installation, never via PATH or the caller's project.
pub fn run(binary: &str, prefix: &[&str]) -> io::Result<()> {
    let path = env::current_exe()?
        .canonicalize()?
        .with_file_name(format!("{binary}{}", env::consts::EXE_SUFFIX));
    let mut command = Command::new(&path);
    command.args(prefix).args(env::args_os().skip(1));
    #[cfg(unix)]
    let error = std::os::unix::process::CommandExt::exec(&mut command);
    #[cfg(not(unix))]
    let error = match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => error,
    };
    Err(io::Error::new(
        error.kind(),
        format!(
            "cannot launch {}: {error}; install all Spore binaries together",
            path.display()
        ),
    ))
}
