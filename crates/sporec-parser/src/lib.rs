//! Spore language frontend: lexer, syntax tree, and parser.

pub mod ast;
pub mod error;
mod lex;
pub mod parse;
pub mod span;

pub use ast::*;
pub use error::ParseError;
pub use parse::parse;
pub use span::Span;
