//! Surface syntax for the next language edition. The bootstrap AST attaches
//! effects to declarations and cannot represent a row on each nested arrow.
mod parse;
pub use parse::parse;

use crate::lexer::{Span, Spanned};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Label {
    pub name: String,
    pub args: Vec<Index>,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Index {
    Name(String),
    Call(String),
}
impl std::fmt::Display for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(n) => f.write_str(n),
            Self::Call(n) => write!(f, "{n}()"),
        }
    }
}
impl Label {
    pub fn plain(name: &str) -> Self {
        Self {
            name: name.into(),
            args: vec![],
        }
    }
}
impl std::fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)?;
        if !self.args.is_empty() {
            write!(
                f,
                "[{}]",
                self.args
                    .iter()
                    .map(Index::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )?;
        }
        Ok(())
    }
}
pub type Row = BTreeSet<Label>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Named(Label),
    Arrow(Vec<Ty>, Row, Box<Ty>),
}
impl Ty {
    pub fn named(name: &str) -> Self {
        Self::Named(Label::plain(name))
    }
}
impl std::fmt::Display for Ty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Named(n) => write!(f, "{n}"),
            Self::Arrow(inputs, row, out) => {
                let wrap = !matches!(inputs.as_slice(), [Ty::Named(_)]);
                if wrap {
                    f.write_str("(")?;
                }
                for (i, t) in inputs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{t}")?;
                }
                if wrap {
                    f.write_str(")")?;
                }
                if row.is_empty() {
                    f.write_str(" -> ")?;
                } else {
                    let labels = row.iter().map(Label::to_string).collect::<Vec<_>>();
                    write!(f, " -[{}]-> ", labels.join(", "))?;
                }
                if matches!(out.as_ref(), Ty::Arrow(..)) {
                    write!(f, "({out})")
                } else {
                    write!(f, "{out}")
                }
            }
        }
    }
}

pub type Params = Vec<(String, Ty)>;
#[derive(Debug)]
pub enum Source {
    Ordinary,
    Axiom,
    Primitive,
}
#[derive(Debug)]
pub struct Function {
    pub public: bool,
    pub source: Source,
    pub name: String,
    pub span: Span,
    pub variables: Vec<String>,
    pub params: Params,
    /// Keep the source order and duplicate spans for diagnostics.
    pub labels: Vec<Spanned<Label>>,
    pub result: Option<Ty>,
    pub decreases: Vec<String>,
    pub body: Option<Expr>,
    pub is_static: bool,
}
impl Function {
    pub fn is_declaration(&self) -> bool {
        matches!(self.source, Source::Ordinary) && self.body.is_none()
    }
    pub fn row(&self) -> Row {
        self.labels.iter().map(|s| s.node.clone()).collect()
    }
}
#[derive(Debug)]
pub struct Interface {
    pub name: String,
    pub span: Span,
    pub parameters: Vec<String>,
    pub operations: Vec<Operation>,
}
#[derive(Debug)]
pub struct Operation {
    pub name: String,
    pub params: Params,
    pub reply: Ty,
}
#[derive(Debug, Default)]
pub struct Module {
    pub functions: Vec<Function>,
    pub interfaces: Vec<Interface>,
    pub aliases: Vec<(Spanned<String>, Ty)>,
    pub fields: Vec<Spanned<Ty>>,
    pub types: Vec<(Spanned<String>, usize)>,
}
pub type Expr = Spanned<Term>;
#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    Int(i64),
    Bool(bool),
    Str(String),
    Unit,
    Nat(Option<Box<Expr>>),
    Var(String),
    Let(String, Box<Expr>, Box<Expr>),
    Lambda(Vec<String>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    MatchNat {
        value: Box<Expr>,
        zero: Box<Expr>,
        previous: String,
        succ: Box<Expr>,
    },
    Perform(Label, String, Vec<Expr>),
    Handle(Box<Expr>, Handler),
}
#[derive(Debug, Clone, PartialEq)]
pub struct Handler {
    pub arms: Vec<Arm>,
    pub returned: Option<(String, Box<Expr>)>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Arm {
    pub label: Label,
    pub operation: String,
    pub args: Vec<String>,
    /// None replies implicitly. Some("_") discards the continuation.
    pub resume: Option<String>,
    pub body: Expr,
}
