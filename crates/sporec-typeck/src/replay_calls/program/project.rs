//! Walk the parser tree and elaborated image in lockstep. In particular
//! a name must resolve to the same binder in both trees. Only closed
//! vocabulary, indices and checked numerals reach the Agda printer.
use super::super::{
    readback::{empty_type, list_item, recursive::function},
    source::{bare, ordinary, user_name},
};
use super::{
    instances::{self, Instance},
    integer, seq,
};
use crate::core::{Definition, Form, Pat, Slot, T};
use sporec_parser::{Expr, Item, Kind, Located, Param, Pattern, Statement, Term};
use std::fmt::Write;

use super::types::{Types, binary, list};

pub(super) fn member(expr: &Expr) -> Option<(&Expr, &str)> {
    let Term::Member(base, name, levels) = &expr.node else {
        return None;
    };
    levels.is_empty().then_some((base, name.as_str()))
}

// Both the closed and the dependent projections use the same column
// convention, including a skipped field before the next test.
pub(super) fn columns(kind: &str, mut tests: Vec<(usize, String)>) -> Option<String> {
    let Some((last, mut tail)) = tests.pop() else {
        return Some("wild".into());
    };
    (last == 0).then_some(())?;
    for (width, (index, p)) in tests.into_iter().rev().enumerate() {
        // For two columns the field is simply on the left or right.
        // Otherwise pass the counts on each side to the proof.
        let op = match (index, width) {
            (0, _) => "fields".into(),
            (1, 0) => "swapped".into(),
            _ => format!(
                "ordered (column {index} {})",
                (width + 1).checked_sub(index)?
            ),
        };
        tail = format!("({op} {kind} {p} {tail})");
    }
    Some(tail)
}

// The checker may repackage a tuple through let v = input; (v.0, ...).
// Only remove an exact view. The caller must also check the input.
pub(super) fn tuple_view(t: &T, arity: usize) -> Option<&T> {
    let Form::Let(key, value, body) = &**t else {
        return None;
    };
    let Form::Record(tag, cells) = &**body else {
        return None;
    };
    let local = T::local(key);
    (tag == &T::named("#tuple")
        && cells.len() == arity
        && cells
            .iter()
            .enumerate()
            .all(|(i, (k, x))| k == &i.to_string() && *x == local.select(k)))
    .then_some(value)
}

pub(super) fn tuple(t: &T, arity: usize) -> Option<&[(String, T)]> {
    let value = if matches!(&**t, Form::Let(..)) {
        tuple_view(t, arity)?
    } else {
        t
    };
    let Form::Record(tag, cells) = &**value else {
        return None;
    };
    (arity >= 2
        && tag == &T::named("#tuple")
        && cells.len() == arity
        && cells
            .iter()
            .enumerate()
            .all(|(i, (k, _))| *k == i.to_string()))
    .then_some(cells)
}

// Anonymous pure conditions elaborate to this exact two-row match.
// A named condition also binds evidence and is not erased here.
pub(super) fn conditional(e: &Expr) -> Option<Expr> {
    let Term::If(None, test, yes, no) = &e.node else {
        return None;
    };
    let arm = |pattern, body: &Expr| sporec_parser::Branch {
        pattern,
        guard: None,
        body: body.clone(),
    };
    Some(sporec_parser::expr(
        Term::Match(
            test.subject.clone(),
            vec![arm(test.pattern.clone(), yes), arm(Pattern::Any, no)],
        ),
        e.span,
    ))
}

// A pattern telescope is pushed as a block, in field order. A second
// guard therefore cannot affect the environment of the next row.
#[derive(Clone)]
pub(super) struct Scope<'a> {
    types: &'a Types,
    owner: &'a str,
    locals: Vec<(String, String)>,
}

impl<'a> Scope<'a> {
    fn empty(types: &'a Types) -> Self {
        Self {
            types,
            owner: "#root",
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
        params: &[Param],
        slots: &[Slot],
    ) -> Option<(Self, Vec<String>)> {
        let mut scope = Self::empty(types);
        let mut domains = Vec::with_capacity(slots.len());
        (params.len() == slots.len()).then_some(())?;
        for (p, x) in params.iter().zip(slots) {
            domains.push(types.parameter(p, x)?);
            scope.push(&p.name.node, &x.key)?;
        }
        Some((scope, domains))
    }

    pub(super) fn lexical(types: &'a Types, slots: &[(&str, &T)]) -> Option<Self> {
        let mut scope = Self::empty(types);
        for (key, _) in slots {
            let (_, name) = key.split_once('#')?;
            // A later block can shadow an earlier name. slot order is
            // the same order used by index() to check the resolved key.
            scope.locals.push((name.to_owned(), (*key).to_owned()));
        }
        Some(scope)
    }

    fn entered(&self, mut bindings: Self) -> Self {
        bindings.owner = self.owner;
        bindings.locals.extend_from_slice(&self.locals);
        bindings
    }

    // Require a written name with the same path as the resolved
    // declaration. A local variable cannot stand for a global of
    // the same spelling, even in an inner module.
    fn named(&self, names: &[Instance], e: &Expr, resolved: &str, args: &[T]) -> Option<String> {
        fn path(e: &Expr) -> Option<String> {
            if let Some(name) = bare(e) {
                return Some(name.into());
            }
            let (base, name) = member(e)?;
            Some(format!("{}.{}", path(base)?, name))
        }
        let head = if let Term::Specialize(f, written) = &e.node {
            (written.len() == args.len()).then_some(())?;
            for (arg, t) in written.iter().zip(args) {
                self.types.annotated(arg, t)?;
            }
            f
        } else {
            e
        };
        let src = path(head)?;
        let base = src.split('.').next()?;
        (!self.locals.iter().any(|(s, _)| s == base)
            && (resolved == format!("{}.{}", self.owner, src)
                || resolved == format!("#root.{src}")))
        .then_some(())?;
        instances::reference(self.types, names, resolved, args)
    }

    fn index(&self, src: &str, key: &str) -> Option<usize> {
        let i = self.locals.iter().position(|(n, _)| n == src)?;
        let j = self.locals.iter().position(|(_, k)| k == key)?;
        (i == j).then_some(i)
    }

    // A selection skips whole columns, without touching their suspended
    // values. After each test the other fields keep declaration order.
    fn components<'b>(
        &mut self,
        kind: &str,
        labels: impl IntoIterator<Item = &'b str>,
        source: &[(Located<String>, Pattern)],
        image: &[(String, Pat)],
        rest: bool,
    ) -> Option<String> {
        (source.len() == image.len()).then_some(())?;
        let mut available: Vec<_> = labels.into_iter().collect();
        let mut tests = vec![];
        for ((n, p), (k, checked)) in source.iter().zip(image) {
            (&n.node == k).then_some(())?;
            let index = available.iter().position(|label| *label == k)?;
            available.remove(index);
            tests.push((index, self.pattern(p, checked)?));
        }
        if !rest && !available.is_empty() {
            return None;
        }
        // An omitted field, unlike an explicit wildcard, is never forced.
        tests.extend(available.iter().map(|_| (0, "omitted".to_owned())));
        columns(kind, tests)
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
                (ps.len() >= 2 && fields.len() == ps.len()).then_some(())?;
                let parts = ps
                    .iter()
                    .zip(fields)
                    .enumerate()
                    .map(|(i, (p, (key, actual)))| {
                        (*key == i.to_string()).then_some(())?;
                        self.pattern(p, actual)
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(binary("fields tuple", &parts, "wild"))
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
                    return Some(ct.pattern(pattern));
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

    fn block(&self, names: &[Instance], ss: &[Statement], last: &Expr, t: &T) -> Option<String> {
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

    pub(super) fn term(&self, names: &[Instance], e: &Expr, t: &T) -> Option<String> {
        let go = |expr: &Expr, term: &T| self.term(names, expr, term);
        match (&e.node, &**t) {
            (Term::Block(ss, Some(last)), _) => self.block(names, ss, last, t.unblock()),
            (Term::Name(..), Form::Local(k)) => Some(format!("(var {})", self.index(bare(e)?, k)?)),
            (Term::Name(..) | Term::Member(..), Form::Global(n, levels)) if levels.is_empty() => {
                if let Some(name @ ("true" | "false")) = bare(e)
                    && n == &format!("builtin.{name}")
                    && !self.locals.iter().any(|(s, _)| s == name)
                {
                    return Some(format!("(bit {name})"));
                }
                Some(format!("(entry {})", self.named(names, e, n, &[])?))
            }
            (Term::Specialize(..) | Term::Name(..) | Term::Member(..), Form::Instantiate(..)) => {
                let (n, levels, args) = super::global(t, 0)?;
                levels.is_empty().then_some(())?;
                Some(format!("(entry {})", self.named(names, e, n, args)?))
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
                let parts = xs
                    .iter()
                    .zip(tuple(t, xs.len())?)
                    .map(|(e, (_, value))| go(e, value))
                    .collect::<Option<Vec<_>>>()?;
                Some(binary("put tuple", &parts, "sole"))
            }
            (Term::If(None, ..), _) => go(&conditional(e)?, t),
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
            (Term::Apply(f, xs), Form::Call(target, args)) if xs.len() == args.len() => {
                let pairs = xs.iter().zip(args).map(|(x, y)| go(x, y));
                if let Some((n, levels, hidden)) = super::global(target, 0) {
                    levels.is_empty().then_some(())?;
                    return Some(format!(
                        "(invoke {} {})",
                        self.named(names, f, n, hidden)?,
                        seq(pairs)?
                    ));
                }
                // A local function value needs a genuine first
                // argument in the arrow fragment. Never drop ().
                (!xs.is_empty()).then_some(())?;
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

pub(super) fn helper(item: &Item) -> bool {
    ordinary(item)
        && item.kind == Kind::Fn
        && item.decreases.is_none()
        && user_name(&item.name.node)
}

pub(super) fn definition(
    types: &Types,
    names: &[Instance],
    item: &Item,
    owner: &str,
    def: &Definition,
) -> Option<String> {
    let (slots, body, result) = function(def)?;
    let (mut scope, domains) = Scope::caller(types, &item.params, slots)?;
    scope.owner = owner;
    scope.locals.reverse();
    let ty = types.annotated(item.annotation.as_ref()?, result)?;
    let term = scope.term(names, item.body.as_ref()?, body)?;
    let inputs = seq(domains.into_iter().map(Some))?;
    Some(format!("(define {inputs} {ty} {term})"))
}
