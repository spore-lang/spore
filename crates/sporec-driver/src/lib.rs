//! Host-side compiler driver for Spore.

#[cfg(feature = "native")]
pub mod build;
#[cfg(feature = "native")]
mod cache;
pub mod check;
pub mod cli;
pub mod diagnostics;
pub mod files;
mod holes;
pub mod platform;
pub mod self_manage;
pub use holes::Fill;
pub use sporec_typeck::CheckSession;

pub use check::{CheckFailure, CheckedFiles, Host};
pub use diagnostics::{diagnostics_for_parse_errors, source_file};
pub use files::read_sources;
