//! Walk the parser tree and elaborated image in lockstep. In particular
//! a name must resolve to the same binder in both trees. Only closed
//! vocabulary, indices and checked numerals reach the Agda printer.
use super::super::{
    readback::{empty_type, list_item, recursive::function},
    source::{bare, ordinary, user_name},
};
use super::{fin, integer, seq};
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

// A tuple literal can acquire a componentwise view during checking.
// Recover its fields only for the exact let v = (x,y) in (v.0,v.1)
// expansion. Neither arbitrary coercions nor neutral pairs are erased.
pub(super) fn tuple(t: &T) -> Option<(&T, &T)> {
    fn fields(t: &T) -> Option<(&T, &T)> {
        let Form::Record(tag, cells) = &**t else {
            return None;
        };
        let [(a, x), (b, y)] = cells.as_slice() else {
            return None;
        };
        (tag == &T::named("#tuple") && a == "0" && b == "1").then_some((x, y))
    }
    if let Form::Let(key, value, body) = &**t {
        let (x, y) = fields(body)?;
        let local = T::local(key);
        (x == &local.select("0") && y == &local.select("1")).then_some(())?;
        fields(value)
    } else {
        fields(t)
    }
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

    pub(super) fn caller(
        types: &'a Types,
        item: &Item,
        slots: &[Slot],
    ) -> Option<(Self, Vec<String>)> {
        let mut scope = Self::empty(types);
        let mut domains = Vec::with_capacity(slots.len());
        (item.params.len() == slots.len()).then_some(())?;
        for (p, x) in item.params.iter().zip(slots) {
            domains.push(types.parameter(p, x)?);
            scope.push(&p.name.node, &x.key)?;
        }
        Some((scope, domains))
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

    // Visit binders and tests exactly as written. The encoding stores
    // the fields in declaration order as a right-associated product.
    // Each slot may precede or follow the remaining subtree. Reject
    // an interleaving we cannot represent instead of sorting its tests.
    fn components<'b>(
        &mut self,
        kind: &str,
        labels: impl IntoIterator<Item = &'b str>,
        source: &[(Located<String>, Pattern)],
        image: &[(String, Pat)],
        rest: bool,
    ) -> Option<String> {
        (source.len() == image.len()).then_some(())?;
        let mut tests = std::collections::VecDeque::new();
        for ((n, p), (k, checked)) in source.iter().zip(image) {
            (&n.node == k).then_some(())?;
            tests.push_back((k, self.pattern(p, checked)?));
        }
        let mut plan = vec![];
        for label in labels {
            let step = if tests.front().is_some_and(|(k, _)| *k == label) {
                (false, tests.pop_front()?.1)
            } else if tests.back().is_some_and(|(k, _)| *k == label) {
                (true, tests.pop_back()?.1)
            } else if rest {
                // An omitted field does not even force the head.
                (false, "omitted".into())
            } else {
                return None;
            };
            plan.push(step);
        }
        tests.is_empty().then_some(())?;
        let Some((_, mut tail)) = plan.pop() else {
            return Some("wild".into());
        };
        for (reverse, p) in plan.into_iter().rev() {
            tail = if reverse {
                format!("(swapped {kind} {tail} {p})")
            } else {
                format!("(fields {kind} {p} {tail})")
            };
        }
        Some(tail)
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
                                let child =
                                    self.components("tuple", ["previous"], ps, fields, *rest)?;
                                Some(format!("(fields item omitted {child})"))
                            }
                            _ => None,
                        };
                    }
                    let ct = self.types.constructor(family, case, name)?;
                    let pattern = self.components(
                        "tuple",
                        ct.fields.iter().map(String::as_str),
                        ps,
                        fields,
                        *rest,
                    )?;
                    return Some(ct.wrap(pattern, true));
                }
                (name == &format!("builtin.List.{case}")).then_some(())?;
                let annotation = self.types.written(base)?;
                let pattern = match case {
                    "Empty" if ps.is_empty() && fields.is_empty() => "empty".to_owned(),
                    "Item" => self.components("item", ["value", "rest"], ps, fields, *rest)?,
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
            (Term::Tuple(xs), _) => {
                let [x, y] = xs.as_slice() else { return None };
                let (u, v) = tuple(t)?;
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
                    return Some(ct.construct(&parts));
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
                let pairs = xs.iter().zip(args).map(|(x, y)| go(x, y));
                if let Form::Global(n, levels) = &**target {
                    let src = bare(f)?;
                    (levels.is_empty()
                        && n == &format!("#root.{src}")
                        && !self.locals.iter().any(|(s, _)| s == src))
                    .then_some(())?;
                    let index = names.iter().position(|q| q == n)?;
                    return Some(format!("(invoke {} {})", fin(index), seq(pairs)?));
                }
                let mut out = go(f, target)?;
                for arg in pairs {
                    out = format!("(app {out} {})", arg?)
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
    let (mut scope, domains) = Scope::caller(types, item, slots)?;
    scope.locals.reverse();
    let ty = types.annotated(item.annotation.as_ref()?, result)?;
    let term = scope.term(names, item.body.as_ref()?, body)?;
    let (first, rest) = domains.split_first()?;
    let tail = seq(rest.iter().cloned().map(Some))?;
    Some(format!("(define {first} {tail} {ty} {term})"))
}
