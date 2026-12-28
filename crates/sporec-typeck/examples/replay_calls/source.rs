//! Read the declaration and the caller's syntax before checking. Scoped
//! variables become positions. In particular no inferred type is an input.
use super::{Site, builtin, key, seq};
use sporec_parser::{
    ArrowPurity, Expr, Face, Item, Kind, Level, Module, Param, Source, Span, Term,
};

enum Scope<'a> {
    Declaration(&'a [Param], &'a [Param]),
    Caller(&'a [Param]),
}

fn index(params: &[Param], name: &str) -> Option<usize> {
    params.iter().position(|p| p.name.node == name)
}

fn plain(param: &Param) -> Option<&Expr> {
    if param.upper || param.erased || param.variance != 0 || !param.generics.is_empty() {
        return None;
    }
    param.ty.as_ref()
}

impl Scope<'_> {
    fn code(&self, e: &Expr) -> Option<String> {
        match &e.node {
            Term::Name(n, levels) => {
                if !(levels.is_empty()
                    || n == "Type" && matches!(levels.as_slice(), [Level::Number(l)] if l == "0"))
                {
                    return None;
                }
                match self {
                    Self::Declaration(g, xs) => {
                        if let Some(i) = index(g, n) {
                            return Some(format!("(meta {i})"));
                        }
                        if let Some(i) = index(xs, n) {
                            return Some(format!("(prior {i})"));
                        }
                        Some(format!("(rigid {})", builtin(n)?))
                    }
                    Self::Caller(xs) => match index(xs, n) {
                        Some(i) => Some(format!("(local {i})")),
                        None => Some(builtin(n)?.into()),
                    },
                }
            }
            Term::Specialize(head, args) => {
                let Term::Name(n, _) = &head.node else {
                    return None;
                };
                // Inversion is permitted only at these injective heads.
                if !matches!((n.as_str(), args.len()), ("List", 1) | ("Id", 3)) {
                    return None;
                }
                let op = if matches!(self, Self::Declaration(..)) {
                    "∗"
                } else {
                    "∙"
                };
                args.iter().try_fold(self.code(head)?, |f, a| {
                    Some(format!("({f} {op} {})", self.code(a)?))
                })
            }
            _ => None,
        }
    }
}

fn ordinary(f: &Item) -> bool {
    let mut bound = std::collections::BTreeSet::new();
    f.generics.iter().chain(&f.params).all(|p| {
        let n = &p.name.node;
        !matches!(n.as_str(), "_" | "Path" | "refl") && builtin(n).is_none() && bound.insert(n)
    }) && matches!(f.kind, Kind::Fn | Kind::Static)
        && f.source == Source::Ordinary
        && !f.erased
        && f.levels.is_empty()
        && f.constraints.is_empty()
        && f.purity == ArrowPurity::Pure
}

fn declaration(f: &Item) -> Option<String> {
    if !ordinary(f) || f.kind != Kind::Fn {
        return None;
    }
    let static_args = seq(f
        .generics
        .iter()
        .enumerate()
        .map(|(i, p)| Scope::Declaration(&f.generics[..i], &[]).code(plain(p)?)))?;
    let inputs = seq(f
        .params
        .iter()
        .enumerate()
        .map(|(i, p)| Scope::Declaration(&f.generics, &f.params[..i]).code(plain(p)?)))?;
    let scope = Scope::Declaration(&f.generics, &f.params);
    let result = scope.code(f.annotation.as_ref()?)?;
    let Term::Block(stmts, Some(body)) = &f.body.as_ref()?.node else {
        return None;
    };
    if !stmts.is_empty() {
        return None;
    }
    let expr = match &body.node {
        Term::List(xs) if xs.is_empty() => "empty".into(),
        Term::Name(n, levels) if levels.is_empty() => {
            let steps = f
                .params
                .iter()
                .rev()
                .chain(f.generics.iter().rev())
                .position(|p| p.name.node == *n)?;
            format!("(use {steps})")
        }
        _ => return None,
    };
    Some(format!(
        "(program (fn {static_args} {inputs} {result}) {expr})"
    ))
}

fn bare(expr: &Expr) -> Option<&str> {
    match &expr.node {
        Term::Name(name, levels) if levels.is_empty() => Some(name),
        _ => None,
    }
}

fn face(vars: &[String], f: &Face) -> Option<String> {
    Some(match f {
        Face::Constant(b) => format!("(const {b})"),
        Face::End(name, b) => format!("(at {} {b})", vars.iter().position(|x| x == name)?),
        Face::And(l, r) => format!("(meet {} {})", face(vars, l)?, face(vars, r)?),
        Face::Or(l, r) => format!("(join {} {})", face(vars, l)?, face(vars, r)?),
    })
}

// One wall may have arbitrarily many clauses. Its output is a projection
// of a caller parameter with a small path between two types.
fn wall<'a>(locals: &mut &'a [Param], expr: &'a Expr) -> Option<(&'a Expr, String)> {
    let Term::Dimension {
        lambda: false,
        params,
        body,
        boundary,
    } = &expr.node
    else {
        return None;
    };
    let [(condition, rhs)] = boundary.as_slice() else {
        return None;
    };
    let Term::Project(base, dims) = &body.node else {
        return None;
    };
    let [var] = dims.as_slice() else { return None };
    let axis = params.iter().position(|v| v == var)?;
    let (path, rest) = locals.split_last()?;
    if bare(base)? != path.name.node {
        return None;
    }
    let Term::Specialize(ty, args) = &plain(path)?.node else {
        return None;
    };
    let [u, left, right] = args.as_slice() else {
        return None;
    };
    let scope = Scope::Caller(rest);
    if bare(ty)? != "Path" || scope.code(u)? != "type" {
        return None;
    }
    *locals = rest;
    Some((
        rhs,
        format!(
            "{axis} {} {} {}",
            scope.code(left)?,
            scope.code(right)?,
            face(params, condition)?
        ),
    ))
}

pub struct Query {
    pub checker: String,
    pub span: Span,
    pub implements: String,
}

// For a parameter annotation only its predecessors are in scope.
pub fn project(module: &Module, caller: &Item, site: Site) -> Option<Query> {
    if !ordinary(caller)
        || !caller.generics.is_empty()
        || module.items.iter().any(|i| {
            !matches!(i.kind, Kind::Fn | Kind::Static)
                || builtin(&i.name.node).is_some()
                || matches!(i.name.node.as_str(), "refl" | "Path")
        })
    {
        return None;
    }
    let (mut locals, expr) = if let Site::Parameter(i) = site {
        (caller.params.get(..i)?, plain(caller.params.get(i)?)?)
    } else {
        let body = caller.body.as_ref()?;
        let expr = match &body.node {
            Term::Block(ss, Some(e)) if ss.is_empty() => e,
            _ => body,
        };
        (caller.params.as_slice(), expr)
    };
    let (mode, call, goal, span) = match (&expr.node, site) {
        (Term::Apply(head, values), Site::Refl) => {
            let [z] = values.as_slice() else { return None };
            let Term::Operator(op, parts) = &caller.annotation.as_ref()?.node else {
                return None;
            };
            let [lhs, rhs] = parts.as_slice() else {
                return None;
            };
            if op != "~="
                || bare(head)? != "refl"
                || z.node != rhs.node
                || index(locals, bare(z)?).is_none()
            {
                return None;
            }
            ("Compare", lhs, Scope::Caller(locals).code(z)?, expr.span)
        }
        (Term::Dimension { .. }, Site::Body | Site::Parameter(_)) => {
            let (rhs, ends) = wall(&mut locals, expr)?;
            ("Side", rhs, ends, rhs.span)
        }
        (_, Site::Body) => (
            "Direct",
            expr,
            match caller.annotation.as_ref() {
                Some(t) => format!("(hit {})", Scope::Caller(locals).code(t)?),
                None => "miss".into(),
            },
            expr.span,
        ),
        _ => return None,
    };
    let context = seq(locals
        .iter()
        .enumerate()
        .map(|(i, p)| Scope::Caller(&locals[..i]).code(plain(p)?)))?;
    let Term::Apply(target, values) = &call.node else {
        return None;
    };
    let scope = Scope::Caller(locals);
    let (head, written) = match &target.node {
        Term::Specialize(base, args) => (
            base,
            seq(args.iter().map(|arg| match arg.node {
                Term::Hole(false) => Some("miss".into()),
                _ => Some(format!("(hit {})", scope.code(arg)?)),
            }))?,
        ),
        _ => (target, "[]".into()),
    };
    let Term::Name(name, levels) = &head.node else {
        return None;
    };
    if !levels.is_empty() || index(&caller.params, name).is_some() {
        return None;
    }
    let pos = key(module, name)?;
    let decl = declaration(&module.items[pos])?;
    // Agda proves that the parsed program is the one whose open
    // definition and dependent application are checked in the kernel.
    let schema = match name.as_str() {
        "empty" => "empty-list",
        "build" => "build",
        "recall" => "recall",
        "forward" => "forward",
        "pick" => "pick",
        _ => return None,
    };
    let operands = seq(values.iter().map(|v| scope.code(v)))?;
    Some(Query {
        implements: format!("{decl} ≡ D.{schema}"),
        checker: format!("{mode} {context} {pos} {decl} (args {written} {operands}) {goal}"),
        span,
    })
}
