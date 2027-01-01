//! Pure syntactic lowering for `guard` statements and early `return`.
//! Every valid form expands before name collection and typechecking into ordinary
//! lexical scopes, conditionals, and empty matches without altering kernel rules.
use super::*;
use ast::{ArrowPurity, Located, expr};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnMode {
    Forbidden,
    PositionError,
    Allowed,
}

impl ReturnMode {
    fn demote(self) -> Self {
        match self {
            Self::Allowed => Self::PositionError,
            other => other,
        }
    }
}

enum Cont {
    Do {
        rest: Expr,
    },
    Let {
        levels: Vec<String>,
        pattern: Located<Pattern>,
        annotation: Option<Expr>,
        rest: Expr,
    },
}

pub(super) fn lower_items(items: &[Item]) -> Result<Vec<Item>> {
    items.iter().map(lower_item).collect()
}

fn lower_item(item: &Item) -> Result<Item> {
    let mut out = item.clone();
    out.generics = lower_params(&item.generics)?;
    out.params = lower_params(&item.params)?;
    out.purity = lower_purity(&item.purity)?;
    out.annotation = item
        .annotation
        .as_ref()
        .map(|t| lower_value(t, ReturnMode::Forbidden))
        .transpose()?;
    out.parent = item
        .parent
        .as_ref()
        .map(|t| lower_value(t, ReturnMode::Forbidden))
        .transpose()?;
    out.constraints = item
        .constraints
        .iter()
        .map(|(subject, upper, target)| {
            Ok((
                lower_value(subject, ReturnMode::Forbidden)?,
                *upper,
                lower_value(target, ReturnMode::Forbidden)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    out.decreases = item
        .decreases
        .as_ref()
        .map(|t| lower_value(t, ReturnMode::Forbidden))
        .transpose()?;
    out.body = item
        .body
        .as_ref()
        .map(|body| {
            if matches!(item.kind, Kind::Fn | Kind::Method) {
                lower_control(body, None, ReturnMode::Allowed)
            } else {
                lower_value(body, ReturnMode::Forbidden)
            }
        })
        .transpose()?;
    out.members = lower_items(&item.members)?;
    out.pattern = item.pattern.as_ref().map(lower_pattern).transpose()?;
    out.candidates = item
        .candidates
        .iter()
        .map(|e| lower_value(e, ReturnMode::Forbidden))
        .collect::<Result<Vec<_>>>()?;
    Ok(out)
}

fn lower_params(params: &[Param]) -> Result<Vec<Param>> {
    params
        .iter()
        .map(|p| {
            Ok(Param {
                name: p.name.clone(),
                erased: p.erased,
                upper: p.upper,
                variance: p.variance,
                generics: lower_params(&p.generics)?,
                ty: p
                    .ty
                    .as_ref()
                    .map(|t| lower_value(t, ReturnMode::Forbidden))
                    .transpose()?,
            })
        })
        .collect()
}

fn lower_purity(purity: &ArrowPurity) -> Result<ArrowPurity> {
    match purity {
        ArrowPurity::Pure => Ok(ArrowPurity::Pure),
        ArrowPurity::Runtime => Ok(ArrowPurity::Runtime),
        ArrowPurity::Explicit(xs) => Ok(ArrowPurity::Explicit(
            xs.iter()
                .map(|x| lower_value(x, ReturnMode::Forbidden))
                .collect::<Result<Vec<_>>>()?,
        )),
    }
}

fn lower_pattern(pattern: &Pattern) -> Result<Pattern> {
    match pattern {
        Pattern::Default | Pattern::Bind(_) | Pattern::Any | Pattern::Number(_) => {
            Ok(pattern.clone())
        }
        Pattern::Tuple(items) => Ok(Pattern::Tuple(
            items
                .iter()
                .map(lower_pattern)
                .collect::<Result<Vec<_>>>()?,
        )),
        Pattern::Record(head, fields, rest) => Ok(Pattern::Record(
            lower_value(head, ReturnMode::Forbidden)?,
            fields
                .iter()
                .map(|(k, p)| Ok((k.clone(), lower_pattern(p)?)))
                .collect::<Result<Vec<_>>>()?,
            *rest,
        )),
    }
}

fn lower_test(test: &ast::Test, mode: ReturnMode) -> Result<ast::Test> {
    Ok(ast::Test {
        pattern: lower_pattern(&test.pattern)?,
        subject: lower_value(&test.subject, mode)?,
    })
}

fn stmt_span(stmt: &Statement) -> Span {
    match stmt {
        Statement::Do(e) => e.span,
        Statement::Guard { span, .. } => *span,
        Statement::Decl(item) => item.name.span,
        Statement::Let {
            pattern,
            annotation,
            initializer,
            ..
        } => initializer
            .as_ref()
            .or(annotation.as_ref())
            .map_or(pattern.span, |e| e.span),
    }
}

fn always_exits(e: &Expr) -> bool {
    match &e.node {
        Term::Return(_) => true,
        Term::Block(stmts, tail) => {
            stmts.iter().any(stmt_always_exits) || tail.as_ref().is_some_and(always_exits)
        }
        Term::If(_, _, yes, no) => always_exits(yes) && always_exits(no),
        Term::Match(_, arms) => arms.iter().all(|arm| always_exits(&arm.body)),
        _ => false,
    }
}

fn stmt_always_exits(stmt: &Statement) -> bool {
    match stmt {
        Statement::Do(e) => always_exits(e),
        Statement::Let {
            initializer: Some(e),
            ..
        } => always_exits(e),
        _ => false,
    }
}

fn contains_return(e: &Expr) -> bool {
    match &e.node {
        Term::Return(_) => true,
        Term::Block(stmts, tail) => {
            stmts.iter().any(stmt_contains_return) || tail.as_ref().is_some_and(contains_return)
        }
        Term::If(_, test, yes, no) => {
            contains_return(&test.subject) || contains_return(yes) || contains_return(no)
        }
        Term::Match(subj, arms) => {
            contains_return(subj) || arms.iter().any(|arm| contains_return(&arm.body))
        }
        Term::Member(v, ..) | Term::Project(v, _) | Term::Await(v) => contains_return(v),
        Term::Apply(f, args) | Term::Specialize(f, args) => {
            contains_return(f) || args.iter().any(contains_return)
        }
        Term::List(xs) | Term::Tuple(xs) | Term::Operator(_, xs) | Term::PurityJoin(xs) => {
            xs.iter().any(contains_return)
        }
        Term::Record(ty, fields) => {
            contains_return(ty) || fields.iter().any(|(_, v)| contains_return(v))
        }
        // Nested callables, dimension abstractions, and type positions bind
        // their own return scope or reject return independently.
        Term::Lambda { .. }
        | Term::Task(_)
        | Term::Dimension { .. }
        | Term::Arrow { .. }
        | Term::TupleType(_)
        | Term::Refine(..)
        | Term::Evidence(_)
        | Term::Number(_)
        | Term::Str(_)
        | Term::Hole(_)
        | Term::Name(..) => false,
    }
}

fn stmt_contains_return(stmt: &Statement) -> bool {
    match stmt {
        Statement::Do(e) => contains_return(e),
        Statement::Guard {
            test, otherwise, ..
        } => contains_return(&test.subject) || contains_return(otherwise),
        Statement::Let {
            initializer: Some(e),
            ..
        } => contains_return(e),
        Statement::Let {
            initializer: None, ..
        }
        | Statement::Decl(_) => false,
    }
}

fn push_stmt(stmt: Statement, rest: Expr) -> Expr {
    let span = Span::new(stmt_span(&stmt).start, rest.span.end);
    expr(Term::Block(vec![stmt], Some(rest)), span)
}

fn build_block(plain: Vec<Statement>, tail: Option<Expr>, span: Span) -> Expr {
    expr(Term::Block(plain, tail), span)
}

fn apply_cont(value: Expr, cont: Option<Cont>) -> Expr {
    match cont {
        None => value,
        Some(Cont::Do { rest }) => push_stmt(Statement::Do(value), rest),
        Some(Cont::Let {
            levels,
            pattern,
            annotation,
            rest,
        }) => push_stmt(
            Statement::Let {
                levels,
                pattern,
                annotation,
                initializer: Some(value),
            },
            rest,
        ),
    }
}

fn clone_cont(cont: &Cont) -> Cont {
    match cont {
        Cont::Do { rest } => Cont::Do { rest: rest.clone() },
        Cont::Let {
            levels,
            pattern,
            annotation,
            rest,
        } => Cont::Let {
            levels: levels.clone(),
            pattern: pattern.clone(),
            annotation: annotation.clone(),
            rest: rest.clone(),
        },
    }
}

fn return_error(span: Span, mode: ReturnMode) -> Problem {
    match mode {
        ReturnMode::Forbidden => error(
            span,
            "return_outside_function",
            "return is only allowed inside a fn, method, lambda, or task body",
        ),
        ReturnMode::PositionError => error(
            span,
            "return_position",
            "return is only allowed in statement or branch control positions",
        ),
        ReturnMode::Allowed => unreachable!(),
    }
}

fn lower_value(x: &Expr, mode: ReturnMode) -> Result<Expr> {
    if matches!(&x.node, Term::Block(..)) {
        return lower_control(x, None, mode);
    }
    let node = match &x.node {
        Term::Return(_) => return Err(return_error(x.span, mode)),
        Term::Number(_) | Term::Str(_) | Term::Hole(_) | Term::Name(..) => return Ok(x.clone()),
        Term::Member(v, name, levels) => {
            Term::Member(lower_value(v, mode.demote())?, name.clone(), levels.clone())
        }
        Term::Project(v, coords) => Term::Project(lower_value(v, mode.demote())?, coords.clone()),
        Term::Await(v) => Term::Await(lower_value(v, mode.demote())?),
        Term::Apply(f, args) => Term::Apply(
            lower_value(f, mode.demote())?,
            args.iter()
                .map(|a| lower_value(a, mode.demote()))
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::Specialize(f, args) => Term::Specialize(
            lower_value(f, mode.demote())?,
            args.iter()
                .map(|a| lower_value(a, ReturnMode::Forbidden))
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::List(xs) => Term::List(
            xs.iter()
                .map(|a| lower_value(a, mode.demote()))
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::Tuple(xs) => Term::Tuple(
            xs.iter()
                .map(|a| lower_value(a, mode.demote()))
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::Operator(op, xs) => Term::Operator(
            op.clone(),
            xs.iter()
                .map(|a| lower_value(a, mode.demote()))
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::PurityJoin(xs) => Term::PurityJoin(
            xs.iter()
                .map(|a| lower_value(a, ReturnMode::Forbidden))
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::Record(ty, fields) => Term::Record(
            lower_value(ty, ReturnMode::Forbidden)?,
            fields
                .iter()
                .map(|(k, v)| Ok((k.clone(), lower_value(v, mode.demote())?)))
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::TupleType(ps) => Term::TupleType(lower_params(ps)?),
        Term::Lambda {
            implicit,
            params,
            body,
        } => Term::Lambda {
            implicit: *implicit,
            params: lower_params(params)?,
            body: lower_control(body, None, ReturnMode::Allowed)?,
        },
        Term::Arrow {
            implicit,
            params,
            purity,
            result,
        } => Term::Arrow {
            implicit: *implicit,
            params: lower_params(params)?,
            purity: lower_purity(purity)?,
            result: lower_value(result, ReturnMode::Forbidden)?,
        },
        Term::Dimension {
            params,
            lambda,
            body,
            boundary,
        } => Term::Dimension {
            params: params.clone(),
            lambda: *lambda,
            body: lower_value(body, ReturnMode::Forbidden)?,
            boundary: boundary
                .iter()
                .map(|(f, e)| Ok((f.clone(), lower_value(e, ReturnMode::Forbidden)?)))
                .collect::<Result<Vec<_>>>()?,
        },
        Term::Refine(base, test) => Term::Refine(
            lower_value(base, ReturnMode::Forbidden)?,
            lower_test(test, ReturnMode::Forbidden)?,
        ),
        Term::Evidence(test) => Term::Evidence(lower_test(test, ReturnMode::Forbidden)?),
        Term::If(name, test, yes, no) => Term::If(
            name.clone(),
            lower_test(test, mode.demote())?,
            lower_value(yes, mode)?,
            lower_value(no, mode)?,
        ),
        Term::Match(subj, arms) => Term::Match(
            lower_value(subj, mode.demote())?,
            arms.iter()
                .map(|arm| {
                    Ok(ast::Branch {
                        pattern: lower_pattern(&arm.pattern)?,
                        guard: arm
                            .guard
                            .as_ref()
                            .map(|g| lower_test(g, ReturnMode::Forbidden))
                            .transpose()?,
                        body: lower_value(&arm.body, mode)?,
                    })
                })
                .collect::<Result<Vec<_>>>()?,
        ),
        Term::Task(body) => Term::Task(lower_control(body, None, ReturnMode::Allowed)?),
        Term::Block(..) => unreachable!(),
    };
    Ok(expr(node, x.span))
}

fn lower_control(x: &Expr, cont: Option<Cont>, mode: ReturnMode) -> Result<Expr> {
    descend(|| match &x.node {
        Term::Return(opt) => {
            if mode != ReturnMode::Allowed {
                return Err(return_error(x.span, mode));
            }
            match opt {
                Some(v) => lower_value(v, ReturnMode::PositionError),
                None => Ok(expr(Term::Tuple(vec![]), x.span)),
            }
        }
        Term::Block(stmts, tail) => lower_block(x.span, stmts, tail.as_ref(), cont, mode),
        Term::If(name, test, yes, no) => {
            let test = lower_test(test, mode.demote())?;
            if !contains_return(yes) && !contains_return(no) {
                let yes = lower_control(yes, None, mode)?;
                let no = lower_control(no, None, mode)?;
                return Ok(apply_cont(
                    expr(Term::If(name.clone(), test, yes, no), x.span),
                    cont,
                ));
            }
            let yes = lower_control(yes, cont.as_ref().map(clone_cont), mode)?;
            let no = lower_control(no, cont, mode)?;
            Ok(expr(Term::If(name.clone(), test, yes, no), x.span))
        }
        Term::Match(subj, arms) => {
            let subj = lower_value(subj, mode.demote())?;
            if arms.is_empty() {
                return Ok(expr(Term::Match(subj, vec![]), x.span));
            }
            let any_return = arms.iter().any(|arm| contains_return(&arm.body));
            if !any_return {
                let lowered_arms = arms
                    .iter()
                    .map(|arm| {
                        Ok(ast::Branch {
                            pattern: lower_pattern(&arm.pattern)?,
                            guard: arm
                                .guard
                                .as_ref()
                                .map(|g| lower_test(g, ReturnMode::Forbidden))
                                .transpose()?,
                            body: lower_control(&arm.body, None, mode)?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                return Ok(apply_cont(
                    expr(Term::Match(subj, lowered_arms), x.span),
                    cont,
                ));
            }
            let mut cont = cont;
            let mut lowered_arms = Vec::with_capacity(arms.len());
            for (i, arm) in arms.iter().enumerate() {
                let arm_cont = if i + 1 == arms.len() {
                    cont.take()
                } else {
                    cont.as_ref().map(clone_cont)
                };
                lowered_arms.push(ast::Branch {
                    pattern: lower_pattern(&arm.pattern)?,
                    guard: arm
                        .guard
                        .as_ref()
                        .map(|g| lower_test(g, ReturnMode::Forbidden))
                        .transpose()?,
                    body: lower_control(&arm.body, arm_cont, mode)?,
                });
            }
            Ok(expr(Term::Match(subj, lowered_arms), x.span))
        }
        _ => Ok(apply_cont(lower_value(x, mode)?, cont)),
    })
}

fn ensure_no_after_exit(rest: &[Statement], tail: Option<&Expr>) -> Result<()> {
    if let Some(next) = rest.first() {
        return Err(error(
            stmt_span(next),
            "unreachable_after_exit",
            "unreachable statement after unconditional exit",
        ));
    }
    if let Some(t) = tail {
        return Err(error(
            t.span,
            "unreachable_after_exit",
            "unreachable expression after unconditional exit",
        ));
    }
    Ok(())
}

fn lower_block(
    span: Span,
    stmts: &[Statement],
    tail: Option<&Expr>,
    cont: Option<Cont>,
    mode: ReturnMode,
) -> Result<Expr> {
    let mut plain = Vec::new();
    for (i, stmt) in stmts.iter().enumerate() {
        match stmt {
            Statement::Guard {
                name,
                test,
                otherwise,
                span: gspan,
            } => {
                let test = lower_test(test, mode.demote())?;
                let else_body = lower_control(otherwise, None, mode)?;
                if !always_exits(otherwise) {
                    return Err(error(
                        otherwise.span,
                        "guard_falls_through",
                        "guard else branch must exit unconditionally",
                    ));
                }
                let rest_span = Span::new(gspan.end, span.end);
                let then_body = lower_block(rest_span, &stmts[i + 1..], tail, cont, mode)?;
                let guard_expr = expr(Term::If(name.clone(), test, then_body, else_body), *gspan);
                return Ok(build_block(plain, Some(guard_expr), span));
            }
            Statement::Do(e) if stmt_always_exits(stmt) => {
                let exit_expr = lower_control(e, None, mode)?;
                ensure_no_after_exit(&stmts[i + 1..], tail)?;
                return Ok(build_block(plain, Some(exit_expr), span));
            }
            Statement::Let {
                pattern,
                annotation,
                initializer: Some(e),
                ..
            } if stmt_always_exits(stmt) => {
                lower_pattern(&pattern.node)?;
                if let Some(ann) = annotation {
                    lower_value(ann, ReturnMode::Forbidden)?;
                }
                let exit_expr = lower_control(e, None, mode)?;
                ensure_no_after_exit(&stmts[i + 1..], tail)?;
                return Ok(build_block(plain, Some(exit_expr), span));
            }
            Statement::Do(e) if contains_return(e) => {
                let rest_span = Span::new(e.span.end, span.end);
                let rest = lower_block(rest_span, &stmts[i + 1..], tail, cont, mode)?;
                let lowered = lower_control(e, Some(Cont::Do { rest }), mode)?;
                return Ok(build_block(plain, Some(lowered), span));
            }
            Statement::Let {
                levels,
                pattern,
                annotation,
                initializer: Some(e),
            } if contains_return(e) => {
                let pat = Located {
                    node: lower_pattern(&pattern.node)?,
                    span: pattern.span,
                };
                let ann = annotation
                    .as_ref()
                    .map(|t| lower_value(t, ReturnMode::Forbidden))
                    .transpose()?;
                let rest_span = Span::new(e.span.end, span.end);
                let rest = lower_block(rest_span, &stmts[i + 1..], tail, cont, mode)?;
                let lowered = lower_control(
                    e,
                    Some(Cont::Let {
                        levels: levels.clone(),
                        pattern: pat,
                        annotation: ann,
                        rest,
                    }),
                    mode,
                )?;
                return Ok(build_block(plain, Some(lowered), span));
            }
            Statement::Decl(item) => {
                plain.push(Statement::Decl(Box::new(lower_item(item)?)));
            }
            Statement::Do(e) => {
                plain.push(Statement::Do(lower_value(e, mode.demote())?));
            }
            Statement::Let {
                levels,
                pattern,
                annotation,
                initializer,
            } => {
                plain.push(Statement::Let {
                    levels: levels.clone(),
                    pattern: Located {
                        node: lower_pattern(&pattern.node)?,
                        span: pattern.span,
                    },
                    annotation: annotation
                        .as_ref()
                        .map(|t| lower_value(t, ReturnMode::Forbidden))
                        .transpose()?,
                    initializer: initializer
                        .as_ref()
                        .map(|e| lower_value(e, mode.demote()))
                        .transpose()?,
                });
            }
        }
    }

    let acc = match (tail, cont) {
        (Some(t), cont) => Some(lower_control(t, cont, mode)?),
        (None, Some(cont)) => Some(apply_cont(expr(Term::Tuple(vec![]), span), Some(cont))),
        (None, None) => None,
    };
    Ok(build_block(plain, acc, span))
}
