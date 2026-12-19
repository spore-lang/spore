//! Host-side compiler driver for Spore.

pub mod check;
pub mod diagnostics;
pub mod files;
pub mod platform;

pub use check::{CheckFailure, CheckReport, CheckedFiles, Host};
pub use diagnostics::{diagnostics_for_parse_errors, source_file};
pub use files::read_sources;
