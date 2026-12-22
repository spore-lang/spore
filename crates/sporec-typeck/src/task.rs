//! Lower task blocks before checking. Only executable children participate.
//! A lambda, declaration, type, named test or inner task owns its own scope.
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

fn suspends(x: &Expr) -> bool {
    match &x.node {
        Term::Await(_) => true,
        Term::Member(v, ..) | Term::Project(v, _) | Term::Specialize(v, _) => suspends(v),
        Term::Apply(f, xs) => suspends(f) || xs.iter().any(suspends),
        Term::Tuple(xs) | Term::List(xs) | Term::Operator(_, xs) => xs.iter().any(suspends),
        Term::Record(_, fields) => fields.iter().any(|(_, v)| suspends(v)),
        Term::If(n, t, a, b) => (n.is_none() && suspends(&t.subject)) || suspends(a) || suspends(b),
        Term::Match(v, arms) => suspends(v) || arms.iter().any(|arm| suspends(&arm.body)),
        Term::Block(items, tail) => {
            tail.as_ref().is_some_and(suspends)
                || items.iter().any(|item| match item {
                    Statement::Do(x)
                    | Statement::Let {
                        initializer: Some(x),
                        ..
                    } => suspends(x),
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
    fn fresh(&mut self, label: &str) -> String {
        self.next += 1;
        format!("#{label}{}", self.next)
    }
    fn bind(&mut self, binds: &mut Binds, task: Expr) -> Expr {
        let name = self.fresh("await");
        let result = variable(&name, task.span);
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
                return self.bind(binds, task);
            }
            Term::If(..) | Term::Match(..) | Term::Block(..) => {
                let task = self.tail(x);
                return self.bind(binds, task);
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
                let yes = self.tail(a);
                let no = self.tail(b);
                if name.is_some() || !suspends(&test.subject) {
                    return expr(Term::If(name.clone(), test.clone(), yes, no), span);
                }
                // Each step owns its own suspension. Moving this bind out
                // of its success arm would run a skipped request.
                let components = test.components();
                let rest = components.len() > 1;
                // The fallback closes over the outer environment. An
                // earlier pattern may shadow a name used by the fallback.
                let fallback = self.fresh("otherwise");
                let no_call = expr(Term::Apply(variable(&fallback, span), vec![]), span);
                let failure = if rest { no_call } else { no.clone() };
                let choices = components.into_iter().rev().fold(yes, |then, (p, v)| {
                    let mut prefix = vec![];
                    let test = Test {
                        pattern: p.clone(),
                        subject: self.lift(v, &mut prefix),
                    };
                    wrap(
                        prefix,
                        expr(Term::If(None, test, then, failure.clone()), span),
                    )
                });
                if !rest {
                    return choices;
                }
                let delayed = expr(
                    Term::Lambda {
                        implicit: false,
                        params: vec![],
                        body: no,
                    },
                    span,
                );
                return save(fallback, delayed, choices);
            }
            Term::Match(v, arms) => {
                let arms: Vec<_> = arms
                    .iter()
                    .map(|arm| ast::Branch {
                        body: self.tail(&arm.body),
                        ..arm.clone()
                    })
                    .collect();
                if matches!(&v.node, Term::Tuple(_))
                    && suspends(v)
                    && arms.iter().any(|arm| matches!(arm.pattern, Pattern::Any))
                {
                    return self.product(v, &arms);
                }
                let subject = self.lift(v, &mut binds);
                expr(Term::Match(subject, arms), span)
            }
            _ => combinator("#Task.done", vec![self.lift(x, &mut binds)], span),
        };
        wrap(binds, result)
    }
}

fn save(name: String, value: Expr, body: Expr) -> Expr {
    let span = value.span;
    let binding = Statement::Let {
        levels: vec![],
        pattern: Pattern::Bind(name),
        annotation: None,
        initializer: Some(value),
    };
    expr(Term::Block(vec![binding], Some(body)), span)
}

// A successful tuple arm has reached every component, including '_'
// fields. Only a whole-arm wildcard can finish with an incomplete prefix.
// Before a suspension, try the reachable wildcards in order. Prefix
// probes may repeat a pure guard, never the request or a branch body.
impl Lower {
    fn product(&mut self, value: &Expr, arms: &[ast::Branch]) -> Expr {
        fn flatten(lower: &mut Lower, v: &Expr, leaves: &mut Vec<(String, Expr)>) -> Expr {
            if let Term::Tuple(xs) = &v.node
                && !xs.is_empty()
            {
                return expr(
                    Term::Tuple(xs.iter().map(|x| flatten(lower, x, leaves)).collect()),
                    v.span,
                );
            }
            let name = lower.fresh("component");
            leaves.push((name.clone(), v.clone()));
            variable(&name, v.span)
        }
        fn parts(v: &Expr, p: &Pattern, out: &mut Vec<Pattern>) {
            if let Term::Tuple(xs) = &v.node
                && !xs.is_empty()
            {
                for (i, x) in xs.iter().enumerate() {
                    let child = match p {
                        Pattern::Tuple(ps) => ps.get(i).unwrap_or(&Pattern::Any),
                        _ => &Pattern::Any,
                    };
                    parts(x, child, out);
                }
            } else {
                out.push(p.clone());
            }
        }
        let mut leaves = vec![];
        let stable = flatten(self, value, &mut leaves);
        let end = arms
            .iter()
            .position(|arm| matches!(arm.pattern, Pattern::Any) && arm.guard.is_none());
        let rows: Vec<_> = arms[..end.unwrap_or(arms.len())]
            .iter()
            .map(|arm| {
                let mut row = vec![];
                parts(value, &arm.pattern, &mut row);
                row
            })
            .collect();
        let mut result = expr(Term::Match(stable, arms.to_vec()), value.span);
        for (i, (name, v)) in leaves.iter().enumerate().rev() {
            let mut binds = vec![];
            let term = self.lift(v, &mut binds);
            let guard = !binds.is_empty() && (i > 0 || matches!(arms[0].pattern, Pattern::Any));
            result = wrap(binds, save(name.clone(), term, result));
            if !guard {
                continue;
            }
            let prefix = leaves[..i]
                .iter()
                .map(|(k, x)| variable(k, x.span))
                .collect();
            let probe = expr(Term::Tuple(prefix), value.span);
            let next = self.fresh("resume");
            let resume = expr(Term::Apply(variable(&next, value.span), vec![]), value.span);
            let mut viable: Vec<_> = rows
                .iter()
                .zip(arms)
                .map(|(row, arm)| {
                    if matches!(arm.pattern, Pattern::Any) {
                        arm.clone()
                    } else {
                        ast::Branch {
                            pattern: if i == 0 {
                                Pattern::Any
                            } else {
                                Pattern::Tuple(row[..i].to_vec())
                            },
                            guard: None,
                            body: resume.clone(),
                        }
                    }
                })
                .collect();
            viable.push(ast::Branch {
                pattern: Pattern::Any,
                guard: None,
                body: end.map_or(resume, |j| arms[j].body.clone()),
            });
            let delayed = expr(
                Term::Lambda {
                    implicit: false,
                    params: vec![],
                    body: result,
                },
                value.span,
            );
            result = save(next, delayed, expr(Term::Match(probe, viable), value.span));
        }
        result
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
