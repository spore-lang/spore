//! Host-side compiler driver for Spore.

pub mod check;
pub mod cli;
pub mod diagnostics;
pub mod files;
pub mod platform;

pub use check::{CheckFailure, CheckedFiles, Host};
pub use diagnostics::{diagnostics_for_parse_errors, source_file};
pub use files::read_sources;

/// Configure rustc for generated functions and a trusted Cargo profile directory.
#[cfg(feature = "native")]
pub fn managed_rustc(
    sdk: &std::path::Path,
    release: bool,
) -> Result<std::process::Command, Box<dyn std::error::Error>> {
    let sdk = sdk.canonicalize()?;
    let library = sdk.join("libspore_rt.rlib");
    if !library.is_file() {
        return Err(format!(
            "missing {}; build spore-rt or pass --runtime DIR",
            library.display()
        )
        .into());
    }
    let mut rustc = std::process::Command::new("rustc");
    rustc
        .args(["--edition=2024", "--extern"])
        .arg(format!("spore_rt={}", library.display()))
        .arg("-L")
        .arg(format!("dependency={}", sdk.join("deps").display()));
    // Release rlibs contain LLVM bitcode. Let the matching rustc consume
    // it, not the system linker. Debug rlibs contain only machine code.
    if release {
        rustc.args(["-O", "-Clto=thin"]);
    }
    Ok(rustc)
}
