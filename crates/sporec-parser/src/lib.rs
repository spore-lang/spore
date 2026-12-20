//! Spore language frontend: lexer, syntax tree, and parser.

pub mod ast;
pub mod error;
pub mod formatter;
mod lex;
pub mod parse;
pub mod span;

pub use ast::*;
pub use error::ParseError;
pub use formatter::format;
pub use lex::{block_string, is_identifier_part};
pub use parse::parse;
pub use span::Span;
