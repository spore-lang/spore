//! Host-side compiler driver for Spore.

#[cfg(feature = "native")]
pub mod build;
pub mod check;
pub mod cli;
pub mod diagnostics;
pub mod files;
pub mod platform;

pub use check::{CheckFailure, CheckedFiles, Host};
pub use diagnostics::{diagnostics_for_parse_errors, source_file};
pub use files::read_sources;
