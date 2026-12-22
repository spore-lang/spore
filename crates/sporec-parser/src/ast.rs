//! Concrete syntax tree for Spore. Terms, types and proofs share the same
//! expression grammar; dots are resolved during name collection.

use crate::span::Span;
use std::rc::Rc;

/// Source offsets are diagnostic metadata, not part of structural equality.
#[derive(Debug, Clone)]
pub struct Located<T> {
    pub node: T,
    pub span: Span,
}
impl<T: PartialEq> PartialEq for Located<T> {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Module {
    pub items: Vec<Item>,
    /// Recognition can succeed even if an operator chain has no grouping.
    pub conflict: Option<Located<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Module,
    Type,
    Case,
    Cases,
    Fn,
    Static,
    Method,
    Field,
    Property,
    AsType,
    AsFn,
    AsSuper,
    Refines,
    DefaultMatch,
    Import,
    Assertion,
    Overload,
    Operator,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Ordinary,
    Axiom,
    Primitive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixity {
    Prefix,
    Left,
    Right,
    NonAssoc,
}

/// Priorities are unbounded decimal naturals. Comparing canonical digit
/// counts first avoids both overflow and doing arithmetic on priorities.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Priority(usize, String);
impl Priority {
    pub(crate) fn new(digits: &str) -> Self {
        let n = digits.trim_start_matches('0');
        Self(n.len(), n.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub name: Located<String>,
    pub public: Option<String>,
    pub source: Source,
    pub erased: bool,
    pub levels: Vec<String>,
    pub generics: Vec<Param>,
    pub params: Vec<Param>,
    pub purity: ArrowPurity,
    pub annotation: Option<Expr>,
    pub parent: Option<Expr>,
    pub constraints: Vec<(Expr, bool, Expr)>,
    pub decreases: Option<Expr>,
    pub body: Option<Expr>,
    pub members: Vec<Item>,
    pub pattern: Option<Pattern>,
    pub fixity: Option<(Fixity, Priority)>,
    pub candidates: Vec<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: Located<String>,
    pub erased: bool,
    pub upper: bool,
    pub variance: i8,
    pub generics: Vec<Param>,
    pub ty: Option<Expr>,
}
impl Param {
    pub fn bare(name: String, ty: Option<Expr>) -> Self {
        let span = ty.as_ref().map_or(Span::new(0, 0), |t| t.span);
        Self {
            name: Located { node: name, span },
            erased: false,
            upper: false,
            variance: 0,
            generics: vec![],
            ty,
        }
    }
}

/// Level joins preserve the original atoms, including unsolved underscores.
#[derive(Debug, Clone, PartialEq)]
pub enum Level {
    Var(String),
    Number(String),
    Add(Box<Level>, String),
    Join(Vec<Level>),
}
#[derive(Debug, Clone, PartialEq)]
pub enum Face {
    Constant(bool),
    End(String, bool),
    And(Box<Face>, Box<Face>),
    Or(Box<Face>, Box<Face>),
}

pub type Expr = Rc<Located<Term>>;
pub fn expr(node: Term, span: Span) -> Expr {
    Rc::new(Located { node, span })
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArrowPurity {
    Pure,
    Runtime,
    Explicit(Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Term {
    Number(String),
    Str(String),
    Hole(bool),
    Name(String, Vec<Level>),
    Member(Expr, String, Vec<Level>),
    Apply(Expr, Vec<Expr>),
    Specialize(Expr, Vec<Expr>),
    Record(Expr, Vec<(String, Expr)>),
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    TupleType(Vec<Param>),
    Lambda {
        implicit: bool,
        params: Vec<Param>,
        body: Expr,
    },
    Arrow {
        implicit: bool,
        params: Vec<Param>,
        purity: ArrowPurity,
        result: Expr,
    },
    Dimension {
        params: Vec<String>,
        lambda: bool,
        body: Expr,
        boundary: Vec<(Face, Expr)>,
    },
    Project(Expr, Vec<String>),
    Operator(String, Vec<Expr>),
    Refine(Expr, Test),
    Evidence(Test),
    Block(Vec<Statement>, Option<Expr>),
    If(Option<String>, Test, Expr, Expr),
    Match(Expr, Vec<Branch>),
    PurityJoin(Vec<Expr>),
    Task(Expr),
    Await(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Statement {
    Let {
        levels: Vec<String>,
        pattern: Pattern,
        annotation: Option<Expr>,
        initializer: Option<Expr>,
    },
    Decl(Box<Item>),
    Do(Expr),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    pub pattern: Pattern,
    pub subject: Expr,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub pattern: Pattern,
    pub guard: Option<Test>,
    pub body: Expr,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    /// Omitted only at a test position, including inside a tuple.
    Default,
    Bind(String),
    Any,
    Number(String),
    Tuple(Vec<Pattern>),
    Record(Expr, Vec<(String, Pattern)>, bool),
}
impl Test {
    pub fn tuple(items: Vec<Self>, span: Span) -> Self {
        let (patterns, values) = items.into_iter().map(|t| (t.pattern, t.subject)).unzip();
        Self {
            pattern: Pattern::Tuple(patterns),
            subject: expr(Term::Tuple(values), span),
        }
    }

    /// Follow the pattern tree only while its subject is a direct product.
    /// Stored pairs and arbitrary computations each remain one observation.
    pub fn components(&self) -> Vec<(&Pattern, &Expr)> {
        fn visit<'a>(p: &'a Pattern, x: &'a Expr, out: &mut Vec<(&'a Pattern, &'a Expr)>) {
            if let (Pattern::Tuple(ps), Term::Tuple(xs)) = (p, &x.node)
                && ps.len() == xs.len()
                && !ps.is_empty()
            {
                for (field, value) in ps.iter().zip(xs) {
                    visit(field, value, out);
                }
            } else {
                out.push((p, x));
            }
        }
        let mut out = Vec::new();
        visit(&self.pattern, &self.subject, &mut out);
        out
    }
}

impl Located<Term> {
    /// This is only a syntactic path. A local binding can still shadow its root.
    pub fn path(&self) -> Option<String> {
        match &self.node {
            Term::Name(n, _) => Some(n.clone()),
            Term::Member(e, n, _) => Some(format!("{}.{n}", e.path()?)),
            _ => None,
        }
    }
    pub fn name(&self) -> Option<&str> {
        match &self.node {
            Term::Name(n, _) => Some(n),
            _ => None,
        }
    }
}
