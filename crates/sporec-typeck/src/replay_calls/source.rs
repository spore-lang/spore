//! Read the declaration and the caller's syntax before checking. Scoped
//! variables become positions. In particular no inferred type is an input.
use super::{Schemas, Site, builtin, key, seq};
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

pub(super) fn small_universe(n: &str, levels: &[Level]) -> bool {
    n == "Type" && matches!(levels, [Level::Number(l)] if l == "0")
}

pub(super) fn plain(param: &Param) -> Option<&Expr> {
    if param.upper || param.erased || param.variance != 0 || !param.generics.is_empty() {
        return None;
    }
    param.ty.as_ref()
}

impl Scope<'_> {
    fn code(&self, e: &Expr) -> Option<String> {
        match &e.node {
            Term::Name(n, levels) => {
                if !(levels.is_empty() || small_universe(n, levels)) {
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

pub(super) fn user_name(n: &str) -> bool {
    !matches!(n, "_" | "Path" | "refl") && builtin(n).is_none()
}

pub(super) fn ordinary(f: &Item) -> bool {
    f.levels.is_empty() && ordinary_at_levels(f)
}

pub(super) fn ordinary_at_levels(f: &Item) -> bool {
    let mut bound = std::collections::BTreeSet::new();
    f.generics.iter().chain(&f.params).all(|p| {
        let n = &p.name.node;
        user_name(n) && bound.insert(n)
    }) && matches!(f.kind, Kind::Fn | Kind::Static)
        && f.source == Source::Ordinary
        && !f.erased
        && f.constraints.is_empty()
        && f.purity == ArrowPurity::Pure
}

// Visit each reachable definition once per module. A pending entry is
// an edge back into the current body. The fragment has no recursion.
pub(super) struct Dependencies<'a> {
    pool: &'a mut Schemas,
    visited: std::collections::BTreeMap<usize, Option<usize>>,
}

impl<'a> Dependencies<'a> {
    pub(super) fn new(pool: &'a mut Schemas) -> Self {
        Self {
            pool,
            visited: Default::default(),
        }
    }

    pub(super) fn resolved(self) -> impl Iterator<Item = (usize, usize)> {
        self.visited
            .into_iter()
            .map(|(pos, n)| (pos, n.expect("unfinished definition")))
    }

    fn enter(&mut self, module: &Module, pos: usize) -> Option<usize> {
        if let Some(n) = self.visited.get(&pos) {
            return *n;
        }
        self.visited.insert(pos, None);
        let f = &module.items[pos];
        if !ordinary(f) || f.kind != Kind::Fn {
            return None;
        }
        let gs = seq(f
            .generics
            .iter()
            .enumerate()
            .map(|(i, p)| Scope::Declaration(&f.generics[..i], &[]).code(plain(p)?)))?;
        let xs = seq(f
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| Scope::Declaration(&f.generics, &f.params[..i]).code(plain(p)?)))?;
        let annotation = f.annotation.as_ref()?;
        let result = Scope::Declaration(&f.generics, &f.params).code(annotation)?;
        let Term::Block(stmts, Some(body)) = &f.body.as_ref()?.node else {
            return None;
        };
        if !stmts.is_empty() {
            return None;
        }
        // The open body and the annotation use exactly the caller's
        // syntax. Agda determines which transparent instruction it
        // implements, even for a body containing further calls.
        let locals = [f.generics.as_slice(), &f.params].concat();
        let mut source = Expressions {
            module,
            locals: &locals,
            schemas: self,
        };
        let term = source.tree(body)?;
        let goal = source.tree(annotation)?;
        let n = self
            .pool
            .register(format!("D.Source (fn {gs} {xs} {result}) {term} {goal}"));
        self.visited.insert(pos, Some(n));
        Some(n)
    }
}

pub(super) fn bare(expr: &Expr) -> Option<&str> {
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
    pub rule: &'static str,
    pub inputs: Vec<(&'static str, String)>,
    term: Span,
    annotation: Option<Span>,
}

impl Query {
    pub fn contains(&self, span: Span) -> bool {
        let within = |s: Span| span.start >= s.start && span.end <= s.end;
        within(self.term) || self.annotation.is_some_and(within)
    }
}

struct Expressions<'a, 'pool> {
    module: &'a Module,
    locals: &'a [Param],
    schemas: &'a mut Dependencies<'pool>,
}

impl Expressions<'_, '_> {
    fn arguments(&mut self, args: &[Expr]) -> Option<String> {
        let mut rest = "end".to_string();
        for arg in args.iter().rev() {
            rest = format!("(give {} {rest})", self.tree(arg)?);
        }
        Some(rest)
    }

    fn tree(&mut self, e: &Expr) -> Option<String> {
        match &e.node {
            Term::List(xs) => Some(format!("(collection {})", self.arguments(xs)?)),
            Term::Specialize(head, args) => match (bare(head)?, args.as_slice()) {
                ("List", [t]) => Some(format!("(list-of {})", self.tree(t)?)),
                ("Id", [t, x, y]) => Some(format!(
                    "(indexed {} {} {})",
                    self.tree(t)?,
                    self.tree(x)?,
                    self.tree(y)?
                )),
                _ => None,
            },
            Term::Operator(op, args) if op == "~=" => {
                let [x, y] = args.as_slice() else { return None };
                Some(format!("(equation {} {})", self.tree(x)?, self.tree(y)?))
            }
            Term::Apply(f, args) if bare(f) == Some("refl") => {
                let [x] = args.as_slice() else { return None };
                Some(format!("(reflexive {})", self.tree(x)?))
            }
            Term::Apply(target, args) => {
                let (head, written) = match &target.node {
                    Term::Specialize(f, ws) => (f, ws.as_slice()),
                    _ => (target, &[][..]),
                };
                let name = bare(head)?;
                if index(self.locals, name).is_some() {
                    return None;
                }
                let pos = key(self.module, name)?;
                let schema = self.schemas.enter(self.module, pos)?;
                let mut ws = "omitted".to_string();
                for arg in written.iter().rev() {
                    ws = match arg.node {
                        Term::Hole(false) => format!("(hole {ws})"),
                        _ => format!("(supply {} {ws})", self.tree(arg)?),
                    };
                }
                let es = self.arguments(args)?;
                Some(format!("(apply {pos} schema{schema} {ws} {es})"))
            }
            _ => Some(format!("(atom {})", Scope::Caller(self.locals).code(e)?)),
        }
    }

    fn goal(&mut self, annotation: Option<&Expr>) -> Option<String> {
        match annotation {
            Some(t) if matches!(&t.node, Term::Name(n, levels) if small_universe(n, levels)) => {
                Some("small-universe".into())
            }
            Some(t) => Some(format!("(annotated {})", self.tree(t)?)),
            None => Some("unannotated".into()),
        }
    }
}

// For a parameter annotation only its predecessors are in scope.
pub fn project(
    module: &Module,
    caller: &Item,
    site: Site,
    schemas: &mut Dependencies<'_>,
) -> Option<Query> {
    if !ordinary(caller)
        || module
            .items
            .iter()
            .any(|i| !matches!(i.kind, Kind::Fn | Kind::Static) || !user_name(&i.name.node))
    {
        return None;
    }
    // The open telescope consists of the implicit group followed by
    // the ordinary group. Site::Parameter indexes ordinary parameters.
    let all = [caller.generics.as_slice(), &caller.params].concat();
    let (mut locals, expr) = if let Site::Parameter(i) = site {
        (
            all.get(..caller.generics.len() + i)?,
            plain(caller.params.get(i)?)?,
        )
    } else {
        let body = caller.body.as_ref()?;
        let expr = match &body.node {
            Term::Block(ss, Some(e)) if ss.is_empty() => e,
            _ => body,
        };
        (all.as_slice(), expr)
    };

    let boundary = match (&expr.node, site) {
        (Term::Dimension { .. }, Site::Body | Site::Parameter(_)) => Some(wall(&mut locals, expr)?),
        _ => None,
    };
    let mut domains = "done".to_string();
    for (i, p) in locals.iter().enumerate().rev() {
        let mut prefix = Expressions {
            module,
            locals: &locals[..i],
            schemas,
        };
        let t = plain(p)?;
        domains = if matches!(&t.node, Term::Name(n, levels) if small_universe(n, levels)) {
            format!("(bind-type {domains})")
        } else {
            format!("(bind {} {domains})", prefix.tree(t)?)
        };
    }
    let context = format!("(Header.caller {domains} tt)");
    let mut source = Expressions {
        module,
        locals,
        schemas,
    };
    // The result annotation is checked by Direct and Compare. A
    // side query instead covers only the selected wall expression.
    let annotation = if boundary.is_none() && matches!(site, Site::Body | Site::Refl) {
        caller.annotation.as_ref().map(|e| e.span)
    } else {
        None
    };
    let mut span = expr.span;
    let (rule, inputs) = match (boundary, site, &expr.node) {
        (Some((rhs, ends)), _, _) => {
            span = rhs.span;
            let side = format!("(boundary {context} {} {ends})", source.tree(rhs)?);
            ("Side", vec![("side", side)])
        }
        (None, Site::Refl, Term::Apply(head, values)) if bare(head)? == "refl" => {
            let [z] = values.as_slice() else { return None };
            let Term::Operator(op, parts) = &caller.annotation.as_ref()?.node else {
                return None;
            };
            let [lhs, rhs] = parts.as_slice() else {
                return None;
            };
            if op != "~=" {
                return None;
            }
            (
                "Compare",
                vec![
                    ("caller", context),
                    ("lhs", source.tree(lhs)?),
                    ("rhs", source.tree(rhs)?),
                    ("witness", source.tree(z)?),
                ],
            )
        }
        (None, Site::Pair(i, j), Term::Apply(_, args)) => (
            "Pair",
            vec![
                ("caller", context),
                ("lhs", source.tree(args.get(i)?)?),
                ("rhs", source.tree(args.get(j)?)?),
            ],
        ),
        (None, Site::Parameter(_) | Site::Body, _) => {
            let input = source.tree(expr)?;
            let goal = if matches!(site, Site::Parameter(_)) {
                "small-universe".to_owned()
            } else {
                source.goal(caller.annotation.as_ref())?
            };
            (
                "Direct",
                vec![("caller", context), ("input", input), ("goal", goal)],
            )
        }
        _ => return None,
    };
    Some(Query {
        rule,
        inputs,
        term: span,
        annotation,
    })
}

// Project the actual caller independently of the checked binders.
// The recursive function itself is recognized from its open core,
// where the tail pattern and the callee have unambiguous identities.
pub(super) fn recursive(caller: &Item, callee: &Item) -> Option<([Vec<usize>; 3], Span)> {
    if !ordinary(caller)
        || !ordinary(callee)
        || !user_name(&caller.name.node)
        || !user_name(&callee.name.node)
        || caller.name.node == callee.name.node
        || !callee.generics.is_empty()
        || !caller.generics.is_empty()
        || caller
            .params
            .iter()
            .any(|p| plain(p).and_then(bare) != Some("Int") || p.name.node == callee.name.node)
    {
        return None;
    }
    let Term::Operator(op, ends) = &caller.annotation.as_ref()?.node else {
        return None;
    };
    let [left, right] = ends.as_slice() else {
        return None;
    };
    let Term::Apply(f, xs) = &left.node else {
        return None;
    };
    let Term::Block(ss, Some(result)) = &caller.body.as_ref()?.node else {
        return None;
    };
    let Term::Apply(g, zs) = &result.node else {
        return None;
    };
    let ([x], [z]) = (xs.as_slice(), zs.as_slice()) else {
        return None;
    };
    if op != "~=" || bare(f)? != callee.name.node || !ss.is_empty() || bare(g)? != "refl" {
        return None;
    }
    let spine = |term: &Expr| {
        let Term::List(items) = &term.node else {
            return None;
        };
        items
            .iter()
            .map(|e| index(&caller.params, bare(e)?))
            .collect::<Option<Vec<_>>>()
    };
    Some(([spine(x)?, spine(right)?, spine(z)?], result.span))
}
