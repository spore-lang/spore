//! Ordered return blocks. Each request belongs to the original data
//! context. Its answer can be used by later expressions and matches,
//! but cannot supply another request's structural descent.
mod checked;
mod replay;
pub(in super::super) use replay::select;
pub(super) use replay::tagged;
mod syntax;

use super::super::{instances::Instance, project, returns::OperandSite};
use super::{Form, Operand, T, Transfer, seq};
use sporec_parser::{Expr, Span};
pub(super) use syntax::siblings;
mod sum;
pub(in super::super) use sum::Sum;

#[derive(Clone)]
pub(in super::super) struct Request {
    pub(in super::super) transfer: Transfer,
    pub(in super::super) previous: Option<usize>,
    pub(in super::super) data: Vec<Expr>,
    pub(in super::super) hidden: Vec<Span>,
    pub(in super::super) inputs: Vec<OperandSite>,
    pub(in super::super) span: Span,
}

#[derive(Clone)]
pub(in super::super) struct Row<B> {
    pub(in super::super) binder: Option<String>,
    pub(in super::super) body: B,
}

#[derive(Clone)]
pub(in super::super) struct Split<B> {
    pub(in super::super) index: usize,
    pub(in super::super) opened_as: usize,
    pub(in super::super) span: Span,
    pub(in super::super) subject: Option<Span>,
    pub(in super::super) rows: [Row<B>; 2],
}

impl<B> Split<B> {
    fn head(&self, bind: bool) -> String {
        let first = self.rows[0].binder.is_some();
        if self.index == self.opened_as {
            let op = if bind { "bind-match" } else { "inspect" };
            format!("Branch.{op} {} {first}", self.index)
        } else {
            let op = if bind { "bind-from" } else { "inspect-from" };
            format!("Branch.{op} {} {} {first}", self.index, self.opened_as)
        }
    }
}

#[derive(Clone)]
pub(in super::super) struct Line {
    pub(in super::super) expr: Expr,
    pub(in super::super) value: Operand,
    pub(in super::super) embedded: Vec<(usize, Request)>,
}

#[derive(Clone)]
pub(in super::super) enum Block {
    Give(Line, Option<Span>),
    Nothing(Span),
    Define(String, Line, Box<Self>),
    // Unnamed requests are matched or returned immediately.
    Ask(Option<String>, Box<Request>, Box<Self>),
    GiveSum(usize, Option<Span>),
    Inspect(Box<Split<Self>>),
    BindMatch(String, Box<Split<Line>>, Box<Self>),
}

impl Block {
    fn immediate<'t>(&self, t: &'t T) -> Option<&'t T> {
        let cases = match (self, &**t) {
            (Self::GiveSum(_, None), _) => return Some(t),
            (Self::Inspect(_), _) => t,
            (Self::BindMatch(..), Form::Let(_, value, _)) => value,
            _ => return None,
        };
        let Form::Match(call, _) = &**cases else {
            return None;
        };
        Some(call)
    }

    pub(in super::super) fn span(&self) -> Option<Span> {
        match self {
            Self::Give(l, outer) => Some(outer.unwrap_or(l.expr.span)),
            Self::GiveSum(_, s) => *s,
            Self::Nothing(span) => Some(*span),
            Self::Define(_, line, _) => Some(line.expr.span),
            Self::Ask(_, r, _) => Some(r.span),
            Self::Inspect(branch) => Some(branch.span),
            Self::BindMatch(_, branch, _) => Some(branch.span),
        }
    }

    pub(in super::super) fn recursive(&self) -> bool {
        match self {
            Self::Ask(..) => true,
            Self::Give(line, _) => !line.embedded.is_empty(),
            Self::Define(_, line, tail) => !line.embedded.is_empty() || tail.recursive(),
            Self::Inspect(branch) => branch.rows.iter().any(|row| row.body.recursive()),
            Self::BindMatch(_, _, tail) => tail.recursive(),
            _ => false,
        }
    }

    pub(in super::super) fn code(
        &self,
        scope: &project::Scope<'_>,
        names: &[Instance],
        inputs: &[T],
        stopped: Option<usize>,
    ) -> Option<String> {
        // A missing value is addressed by leaf and original argument
        // position. A client can fill it from the concrete text.
        let mut missing = inputs.len();
        let mut inputs = inputs.iter();
        let result = self.print(&mut |request| {
            seq(request.data.iter().map(|x| match inputs.next() {
                Some(t) => scope.term(names, x, t),
                // Only negative proofs abstract over data that inference
                // has not reached. Each position gets its own variable.
                None => {
                    let term = format!("(unseen {} {missing})", stopped?);
                    missing += 1;
                    Some(term)
                }
            }))
        })?;
        inputs.next().is_none().then_some(result)
    }

    fn print(&self, data: &mut impl FnMut(&Request) -> Option<String>) -> Option<String> {
        let mut start = String::new();
        let mut end = String::new();
        if let Self::Give(line, _) | Self::Define(_, line, _) = self {
            for (_, r) in &line.embedded {
                start.push_str(&format!(
                    "(Branch.embedded {} {} ",
                    data(r)?,
                    r.transfer.change()?
                ));
                end.push(')');
            }
        }
        let code = match self {
            Self::Give(line, _) => format!("(Branch.give {})", line.value.code()?),
            Self::Nothing(_) => "Branch.nothing".to_owned(),
            Self::Define(_, line, next) => format!(
                "(Branch.define {} {})",
                line.value.code()?,
                next.print(data)?
            ),
            Self::Ask(_, request, next) => {
                let form = if let Some(i) = request.previous {
                    format!("repeat-at {i}")
                } else if matches!(next.as_ref(), Self::GiveSum(_, None)) {
                    "embedded".into()
                } else {
                    "ask".into()
                };
                format!(
                    "(Branch.{form} {} {} {})",
                    data(request)?,
                    request.transfer.change()?,
                    next.print(data)?
                )
            }
            Self::GiveSum(j, _) => format!("(Branch.give-sum {j})"),
            Self::Inspect(branch) => format!(
                "({} {} {})",
                branch.head(false),
                branch.rows[0].body.print(data)?,
                branch.rows[1].body.print(data)?
            ),
            Self::BindMatch(_, branch, tail) => format!(
                "({} {} {} {})",
                branch.head(true),
                branch.rows[0].body.value.code()?,
                branch.rows[1].body.value.code()?,
                tail.print(data)?
            ),
        };
        Some(format!("{start}{code}{end}"))
    }
}
