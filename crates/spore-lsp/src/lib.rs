//! Spore Language Server Protocol shell (full server rebuilt in Layer 6).

use std::process::ExitCode;

pub fn lsp_main() -> ExitCode {
    let _ = std::any::type_name::<sporec_driver::CheckedFiles>();
    eprintln!("spore-lsp is being rebuilt for the new Spore language");
    ExitCode::from(2)
}
