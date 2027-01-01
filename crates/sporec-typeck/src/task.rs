//! Lower task blocks before checking. Only executable children participate.
//! Unconsumed awaits are diagnosed by ordinary expression checking.
use super::*;
use ast::{Test, expr};

type Binds = Vec<(String, Expr)>;

fn variable(name: &str, span: Span) -> Expr {
    expr(Term::Name(name.into(), vec![]), span)
}

fn combinator(name: &str, args: Vec<Expr>, span: Span) -> Expr {
    expr(Term::Apply(variable(name, span), args), span)
}

fn wrap(binds: Binds, tail: Expr) -> Expr {
    binds.into_iter().rev().fold(tail, |body, (name, task)| {
        let span = task.span;
        let continuation = expr(
            Term::Lambda {
                implicit: false,
                params: vec![Param::bare(name, None)],
                body,
            },
            span,
        );
        combinator("#Task.bind", vec![task, continuation], span)
    })
}

const AWAIT: &str = "#await";

pub(super) fn suspends(x: &Expr) -> bool {
    match &x.node {
        Term::Await(_) => true,
        // The condition lint runs after lifting, when the original suspension
        // is represented by its fresh continuation parameter.
        Term::Name(name, _) => name.starts_with(AWAIT),
        Term::Member(v, ..) | Term::Project(v, _) | Term::Specialize(v, _) => suspends(v),
        Term::Return(v) => v.as_ref().is_some_and(suspends),
        Term::Apply(f, xs) => suspends(f) || xs.iter().any(suspends),
        Term::Tuple(xs) | Term::List(xs) | Term::Operator(_, xs) => xs.iter().any(suspends),
        Term::Record(_, fields) => fields.iter().any(|(_, v)| suspends(v)),
        Term::If(_, t, a, b) => suspends(&t.subject) || suspends(a) || suspends(b),
        Term::Match(v, arms) => suspends(v) || arms.iter().any(|arm| suspends(&arm.body)),
        Term::Block(items, tail) => {
            tail.as_ref().is_some_and(suspends)
                || items.iter().any(|item| match item {
                    Statement::Do(x)
                    | Statement::Let {
                        initializer: Some(x),
                        ..
                    } => suspends(x),
                    Statement::Guard {
                        test, otherwise, ..
                    } => suspends(&test.subject) || suspends(otherwise),
                    _ => false,
                })
        }
        _ => false,
    }
}

#[derive(Default)]
struct Lower {
    next: usize,
}

impl Lower {
    fn bind(&mut self, binds: &mut Binds, task: Expr, span: Span) -> Expr {
        self.next += 1;
        let name = format!("{AWAIT}{}", self.next);
        let result = variable(&name, span);
        binds.push((name, task));
        result
    }

    fn lift(&mut self, x: &Expr, binds: &mut Binds) -> Expr {
        if !suspends(x) {
            return x.clone();
        }
        let node = match &x.node {
            Term::Await(t) => {
                let task = self.lift(t, binds);
                return self.bind(binds, task, x.span);
            }
            Term::If(..) | Term::Match(..) | Term::Block(..) => {
                let task = self.tail(x);
                return self.bind(binds, task, x.span);
            }
            Term::Member(v, n, ls) => Term::Member(self.lift(v, binds), n.clone(), ls.clone()),
            Term::Project(v, cs) => Term::Project(self.lift(v, binds), cs.clone()),
            Term::Specialize(f, xs) => Term::Specialize(self.lift(f, binds), xs.clone()),
            Term::Apply(f, xs) => Term::Apply(self.lift(f, binds), self.args(xs, binds)),
            Term::Operator(op, xs) => Term::Operator(op.clone(), self.args(xs, binds)),
            Term::Tuple(xs) => Term::Tuple(self.args(xs, binds)),
            Term::List(xs) => Term::List(self.args(xs, binds)),
            Term::Record(ty, fields) => Term::Record(
                ty.clone(),
                fields
                    .iter()
                    .map(|(k, v)| (k.clone(), self.lift(v, binds)))
                    .collect(),
            ),
            _ => return x.clone(),
        };
        expr(node, x.span)
    }

    fn args(&mut self, args: &[Expr], binds: &mut Binds) -> Vec<Expr> {
        args.iter().map(|x| self.lift(x, binds)).collect()
    }

    fn tail(&mut self, x: &Expr) -> Expr {
        let mut binds = vec![];
        let span = x.span;
        let result = match &x.node {
            Term::Await(t) => self.lift(t, &mut binds),
            Term::Block(items, tail) => {
                let unit = expr(Term::Tuple(vec![]), span);
                let mut rest = self.tail(tail.as_ref().unwrap_or(&unit));
                let mut group = vec![];
                for item in items.iter().rev() {
                    let mut item = item.clone();
                    if let Statement::Let {
                        initializer: Some(v),
                        ..
                    }
                    | Statement::Do(v) = &mut item
                    {
                        *v = self.lift(v, &mut binds);
                    }
                    group.push(item);
                    if !binds.is_empty() {
                        group.reverse();
                        let block = expr(Term::Block(std::mem::take(&mut group), Some(rest)), span);
                        rest = wrap(std::mem::take(&mut binds), block);
                    }
                }
                if group.is_empty() {
                    return rest;
                }
                group.reverse();
                expr(Term::Block(group, Some(rest)), span)
            }
            Term::If(name, test, a, b) => {
                let test = Test {
                    subject: self.lift(&test.subject, &mut binds),
                    pattern: test.pattern.clone(),
                };
                expr(
                    Term::If(name.clone(), test, self.tail(a), self.tail(b)),
                    span,
                )
            }
            Term::Match(v, arms) => {
                let subject = self.lift(v, &mut binds);
                let arms = arms
                    .iter()
                    .map(|arm| ast::Branch {
                        body: self.tail(&arm.body),
                        ..arm.clone()
                    })
                    .collect();
                expr(Term::Match(subject, arms), span)
            }
            _ => combinator("#Task.done", vec![self.lift(x, &mut binds)], span),
        };
        wrap(binds, result)
    }
}

impl Checker {
    pub(super) fn task(&mut self, env: &Env, body: &Expr, want: Option<&T>) -> Result<Value> {
        let term = Lower::default().tail(body);
        let mut local = env.clone();
        local.task_protocol = want.and_then(|t| {
            let ty = self.reduce(env, t);
            if ty.is("task.Task")
                && let [q, r, ..] = ty.args()
                && !q.open()
                && !r.open()
            {
                Some([q.clone(), r.clone()])
            } else {
                None
            }
        });
        let v = self.infer(&local, &term, want)?;
        v.flow.pure(body.span)?;
        if !self.reduce(env, &v.ty).is("task.Task") {
            return Err(error(body.span, "expected_task", "await expects a Task"));
        }
        Ok(v)
    }
}
