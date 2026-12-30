//! Walk the parser tree and elaborated image in lockstep. In particular
//! a name must resolve to the same binder in both trees. Only closed
//! vocabulary, indices and checked numerals reach the Agda printer.
use super::super::{
    readback::{empty_type, list_item, recursive::function},
    source::{bare, ordinary, user_name},
};
use super::{fin, integer};
use crate::core::{Definition, Form, Pat, Slot, T};
use sporec_parser::{Expr, Item, Kind, Located, Pattern, Statement, Term};
use std::fmt::Write;

use super::types::{Types, list};

fn member(expr: &Expr) -> Option<(&Expr, &str)> {
    let Term::Member(base, name, levels) = &expr.node else {
        return None;
    };
    levels.is_empty().then_some((base, name.as_str()))
}

// A pattern telescope is pushed as a block, in field order. A second
// guard therefore cannot affect the environment of the next row.
#[derive(Clone)]
pub(super) struct Scope<'a> {
    types: &'a Types,
    locals: Vec<(String, String)>,
}

impl<'a> Scope<'a> {
    fn empty(types: &'a Types) -> Self {
        Self {
            types,
            locals: vec![],
        }
    }

    fn push(&mut self, src: &str, key: &str) -> Option<()> {
        (user_name(src) && !self.locals.iter().any(|(n, k)| n == src || k == key)).then_some(())?;
        self.locals.push((src.into(), key.into()));
        Some(())
    }

    pub(super) fn caller(types: &'a Types, item: &Item, slots: &[Slot]) -> Option<Self> {
        let mut scope = Self::empty(types);
        (item.params.len() == slots.len()).then_some(())?;
        for (p, x) in item.params.iter().zip(slots) {
            types.parameter(p, x)?;
            scope.push(&p.name.node, &x.key)?;
        }
        Some(scope)
    }

    fn entered(&self, mut bindings: Self) -> Self {
        bindings.locals.extend_from_slice(&self.locals);
        bindings
    }

    fn index(&self, src: &str, key: &str) -> Option<usize> {
        let i = self.locals.iter().position(|(n, _)| n == src)?;
        let j = self.locals.iter().position(|(_, k)| k == key)?;
        (i == j).then_some(i)
    }

    // Written fields are visited in source order. An explicit '_' still
    // demands a head in match_known, whereas '...' skips missing fields.
    fn components<'b>(
        &mut self,
        labels: impl IntoIterator<Item = &'b str>,
        source: &[(Located<String>, Pattern)],
        image: &[(String, Pat)],
        rest: bool,
    ) -> Option<Vec<String>> {
        (source.len() == image.len()).then_some(())?;
        let mut it = source.iter().zip(image).peekable();
        let mut parts = vec![];
        for label in labels {
            if it.peek().is_some_and(|((n, _), _)| n.node == label) {
                let ((_, p), (k, pat)) = it.next()?;
                (k == label).then_some(())?;
                parts.push(self.pattern(p, pat)?);
            } else if rest {
                parts.push("omitted".into());
            } else {
                return None;
            }
        }
        it.next().is_none().then_some(parts)
    }

    fn pattern(&mut self, pat: &Pattern, checked: &Pat) -> Option<String> {
        match (pat, checked) {
            (Pattern::Default, Pat::Bool(true)) => Some("(test true)".into()),
            (Pattern::Any, Pat::Any) => Some("wild".into()),
            (Pattern::Bind(n), Pat::Bind(k)) => {
                self.push(n, k)?;
                Some("bind".into())
            }
            (Pattern::Number(n), Pat::Integer(i)) if n == &i.to_string() => {
                Some(format!("(number {})", integer(i)))
            }
            (Pattern::Tuple(ps), Pat::Record(tag, fields)) if tag == "#tuple" => {
                let ([p, q], [(a, l), (b, r)]) = (ps.as_slice(), fields.as_slice()) else {
                    return None;
                };
                (a == "0" && b == "1").then_some(())?;
                Some(format!(
                    "(fields tuple {} {})",
                    self.pattern(p, l)?,
                    self.pattern(q, r)?
                ))
            }
            (Pattern::Record(tag, ps, false), Pat::Bool(b)) if ps.is_empty() => {
                let (base, case) = member(tag)?;
                (bare(base)? == "Bool" && case == if *b { "True" } else { "False" })
                    .then_some(())?;
                Some(format!("(test {b})"))
            }
            (Pattern::Record(tag, ps, rest), Pat::Record(name, fields)) => {
                let (base, case) = member(tag)?;
                if let Some(family) = bare(base) {
                    if family == "Nat" && name == &format!("builtin.Nat.{case}") {
                        return match case {
                            "Zero" if ps.is_empty() && fields.is_empty() => Some("empty".into()),
                            "Succ" => {
                                let child = self.components(["previous"], ps, fields, *rest)?;
                                Some(format!("(fields item omitted {})", child[0]))
                            }
                            _ => None,
                        };
                    }
                    let ct = self.types.constructor(family, case, name)?;
                    let parts =
                        self.components(ct.fields.iter().map(String::as_str), ps, fields, *rest)?;
                    return ct.encode(&parts, true);
                }
                (name == &format!("builtin.List.{case}")).then_some(())?;
                let annotation = self.types.written(base)?;
                let pattern = match case {
                    "Empty" if ps.is_empty() && fields.is_empty() => "empty".to_owned(),
                    "Item" => {
                        let parts = self.components(["value", "rest"], ps, fields, *rest)?;
                        format!("(fields item {} {})", parts[0], parts[1])
                    }
                    _ => return None,
                };
                Some(format!("(annotated {annotation} {pattern})"))
            }
            _ => None,
        }
    }

    fn matching(&self, p: &Pattern, q: &Pat) -> Option<(String, Self)> {
        let mut bindings = Self::empty(self.types);
        let pattern = bindings.pattern(p, q)?;
        Some((pattern, self.entered(bindings)))
    }

    fn block(&self, names: &[String], ss: &[Statement], last: &Expr, t: &T) -> Option<String> {
        let Some((s, rest)) = ss.split_first() else {
            return self.term(names, last, t);
        };
        let Statement::Let {
            levels,
            pattern,
            annotation: None,
            initializer: Some(v),
        } = s
        else {
            return None;
        };
        levels.is_empty().then_some(())?;
        match (&pattern.node, &**t) {
            (Pattern::Bind(name), Form::Let(k, x, b)) => {
                let mut binding = Self::empty(self.types);
                binding.push(name, k)?;
                Some(format!(
                    "(let-in {} {})",
                    self.term(names, v, x)?,
                    self.entered(binding).block(names, rest, last, b)?
                ))
            }
            (Pattern::Bind(_), _) => None,
            (pat, Form::Match(x, arms)) => {
                let [(head, b)] = arms.as_slice() else {
                    return None;
                };
                head.guards.is_empty().then_some(())?;
                let (p, scope) = self.matching(pat, &head.pattern)?;
                Some(format!(
                    "(match {} (arm {p} done {} end))",
                    self.term(names, v, x)?,
                    scope.block(names, rest, last, b)?
                ))
            }
            _ => None,
        }
    }

    pub(super) fn term(&self, names: &[String], e: &Expr, t: &T) -> Option<String> {
        let go = |expr: &Expr, term: &T| self.term(names, expr, term);
        match (&e.node, &**t) {
            (Term::Block(ss, Some(last)), _) => self.block(names, ss, last, t.unblock()),
            (Term::Name(..), Form::Local(k)) => Some(format!("(var {})", self.index(bare(e)?, k)?)),
            (Term::Name(..), Form::Global(n, levels)) if levels.is_empty() => {
                let name = bare(e)?;
                if self.locals.iter().any(|(s, _)| s == name) {
                    return None;
                }
                if matches!(name, "true" | "false") && n == &format!("builtin.{name}") {
                    return Some(format!("(bit {name})"));
                }
                (n == &format!("#root.{name}")).then_some(())?;
                Some(format!(
                    "(entry {})",
                    fin(names.iter().position(|q| q == n)?)
                ))
            }
            (Term::Number(n), Form::Integer(i)) if n == &i.to_string() => {
                Some(format!("(integer {})", integer(i)))
            }
            (Term::List(xs), _) => {
                let mut result = String::new();
                let mut tail = t;
                let mut element = None;
                for x in xs {
                    let (u, h, r) = list_item(tail)?;
                    if element.replace(u).is_some_and(|a| a != u) {
                        return None;
                    }
                    write!(result, "(put item {} ", go(x, h)?).ok()?;
                    tail = r;
                }
                let a = empty_type(tail)?;
                if element.is_some_and(|u| u != a) {
                    return None;
                }
                write!(
                    result,
                    "(nil {}){}",
                    self.types.carrier(a)?,
                    ")".repeat(xs.len())
                )
                .ok()?;
                Some(result)
            }
            (Term::Tuple(xs), Form::Record(tag, fields)) if tag == &T::named("#tuple") => {
                let ([x, y], [(a, u), (b, v)]) = (xs.as_slice(), fields.as_slice()) else {
                    return None;
                };
                (a == "0" && b == "1").then_some(())?;
                Some(format!("(put tuple {} {})", go(x, u)?, go(y, v)?))
            }
            (Term::Record(head, fields), _) => {
                let (base, case) = member(head)?;
                if let Some(family) = bare(base) {
                    let Form::Record(tag, values) = &**t else {
                        return None;
                    };
                    let Form::Nominal(q, args) = &**tag else {
                        return None;
                    };
                    (args.is_empty() && values.len() == fields.len()).then_some(())?;
                    if family == "Nat" && q == &format!("builtin.Nat.{case}") {
                        return match (case, fields.as_slice(), values.as_slice()) {
                            ("Zero", [], []) => Some("(nil unit)".into()),
                            ("Succ", [(a, x)], [(k, y)]) if k == "previous" && &a.node == k => {
                                Some(format!("(put item sole {})", go(x, y)?))
                            }
                            _ => None,
                        };
                    }
                    let ct = self.types.constructor(family, case, q)?;
                    (ct.fields.len() == fields.len()).then_some(())?;
                    let parts = fields
                        .iter()
                        .zip(values)
                        .zip(ct.fields)
                        .map(|(((a, x), (k, y)), label)| {
                            (&a.node == label && k == label).then_some(())?;
                            go(x, y)
                        })
                        .collect::<Option<Vec<_>>>()?;
                    return ct.encode(&parts, false);
                }
                match (case, fields.as_slice()) {
                    ("Empty", []) => Some(format!(
                        "(nil {})",
                        self.types.annotated(list(base)?, empty_type(t)?)?
                    )),
                    ("Item", [(a, x), (b, y)]) if a.node == "value" && b.node == "rest" => {
                        let (u, l, r) = list_item(t)?;
                        self.types.annotated(list(base)?, u)?;
                        Some(format!("(put item {} {})", go(x, l)?, go(y, r)?))
                    }
                    _ => None,
                }
            }
            (
                Term::Lambda {
                    implicit: false,
                    params,
                    body,
                },
                Form::Lambda(slots, b),
            ) => {
                let ([param], [slot]) = (params.as_slice(), slots.as_slice()) else {
                    return None;
                };
                let mut binding = Self::empty(self.types);
                binding.push(&param.name.node, &slot.key)?;
                Some(format!(
                    "(lam {} {})",
                    if param.ty.is_some() {
                        self.types.parameter(param, slot)?
                    } else {
                        (!param.upper
                            && !param.erased
                            && param.variance == 0
                            && param.generics.is_empty()
                            && !slot.upper
                            && !slot.erased)
                            .then_some(())?;
                        self.types.carrier(&slot.ty)?
                    },
                    self.entered(binding).term(names, body, b)?
                ))
            }
            (Term::Apply(f, xs), Form::Call(target, args))
                if xs.len() == args.len() && !xs.is_empty() =>
            {
                let mut pairs = xs.iter().zip(args);
                let mut out = if let Form::Global(n, levels) = &**target {
                    let src = bare(f)?;
                    (levels.is_empty()
                        && n == &format!("#root.{src}")
                        && !self.locals.iter().any(|(s, _)| s == src))
                    .then_some(())?;
                    let index = names.iter().position(|q| q == n)?;
                    let (x, y) = pairs.next()?;
                    format!("(invoke {} {})", fin(index), go(x, y)?)
                } else {
                    go(f, target)?
                };
                for (x, y) in pairs {
                    out = format!("(app {out} {})", go(x, y)?)
                }
                Some(out)
            }
            (Term::Match(subject, branches), Form::Match(value, arms))
                if branches.len() == arms.len() =>
            {
                let mut rows = "end".to_owned();
                for (branch, (arm, body)) in branches.iter().zip(arms).rev() {
                    let (p, scope) = self.matching(&branch.pattern, &arm.pattern)?;
                    let (tests, scope) = match (&branch.guard, arm.guards.as_slice()) {
                        (None, []) => ("done".into(), scope),
                        (Some(g), [(test, u)]) => {
                            let x = scope.term(names, &g.subject, u)?;
                            let (q, next) = scope.matching(&g.pattern, test)?;
                            (format!("(check {q} {x} done)"), next)
                        }
                        _ => return None,
                    };
                    rows = format!(
                        "(arm {p} {tests} {} {rows})",
                        scope.term(names, &branch.body, body)?
                    );
                }
                Some(format!("(match {} {rows})", go(subject, value)?))
            }
            _ => None,
        }
    }
}

pub(super) fn plain_fn(item: &Item) -> bool {
    ordinary(item)
        && item.kind == Kind::Fn
        && item.generics.is_empty()
        && item.decreases.is_none()
        && user_name(&item.name.node)
}

pub(super) fn definition(
    types: &Types,
    names: &[String],
    item: &Item,
    def: &Definition,
) -> Option<String> {
    let (slots, body, result) = function(def)?;
    let mut scope = Scope::caller(types, item, slots)?;
    scope.locals.reverse();
    let mut ty = types.annotated(item.annotation.as_ref()?, result)?;
    let mut term = scope.term(names, item.body.as_ref()?, body)?;
    let ((first, others), (param, params)) = (slots.split_first()?, item.params.split_first()?);
    for (s, x) in params.iter().zip(others).rev() {
        let a = types.parameter(s, x)?;
        ty = format!("({a} ⇒ {ty})");
        term = format!("(lam {a} {term})");
    }
    Some(format!(
        "(define {} {ty} {term})",
        types.parameter(param, first)?
    ))
}
