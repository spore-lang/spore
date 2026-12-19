//! Language Server Protocol implementation built directly on the Spore
//! parser, type checker, diagnostics, stdlib, and formatter.

pub mod server;

use std::io;
use std::process::ExitCode;

pub fn lsp_main() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = io::BufWriter::new(stdout.lock());
    match server::run_stdio(&mut reader, &mut writer) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("spore-lsp error: {err}");
            ExitCode::from(1)
        }
    }
}
