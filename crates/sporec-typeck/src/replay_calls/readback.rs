//! Independent readback of the checked tree. The local identities here
//! are fresh keys from the image, never the spellings in the source.
pub(super) mod recursive;
use super::{Site, builtin, key, seq};
use crate::{
    Checker, Env,
    core::{Definition, Face, Form, Slot, Subst, T},
};
use sporec_parser::{Item, Kind, Module};

fn position(vars: &[String], k: &str) -> Option<usize> {
    vars.iter().position(|v| v == k)
}

fn clause(vars: &[String], f: &Face, out: &mut Vec<(usize, bool)>) -> Option<()> {
    match f {
        Face::End(k, b) => out.push((position(vars, k)?, *b)),
        Face::And(l, r) => {
            clause(vars, l, out)?;
            clause(vars, r, out)?;
        }
        Face::One => (),
        _ => return None,
    }
    Some(())
}

struct Context<'a> {
    module: &'a Module,
    checker: &'a Checker,
    programs: &'a mut super::Schemas,
    slots: &'a [Slot],
    env: Env,
    entries: Vec<Occurrence>,
}

// One entry per raw position, including copies in inferred inputs and
// classifiers. Only Type@<0> has a classifier above the small types.
struct Occurrence {
    term: T,
    ty: T,
    result: Option<String>,
    normal: String,
}

impl Occurrence {
    fn label(&self) -> String {
        match &self.result {
            Some(ty) => format!("(A.item {ty} {})", self.normal),
            None => "A.universe".into(),
        }
    }
}

#[derive(Default, Debug)]
pub(super) struct Audit {
    pub occurrences: usize,
    pub equal: usize,
    pub distinct: usize,
    pub different_types: usize,
}

struct Tree {
    raw: String,
    ty: T,
}

pub(super) fn global(head: &T, height: u64) -> Option<(&str, &[T], &[T])> {
    let (target, inputs) = match &**head {
        Form::Instantiate(f, xs) => (f, xs.as_slice()),
        _ => (head, &[][..]),
    };
    let Form::Global(name, levels) = &**target else {
        return None;
    };
    levels
        .iter()
        .all(|u| u == &T::universe(height))
        .then_some((name, levels, inputs))
}

pub(super) fn empty_type(t: &T) -> Option<&T> {
    let Form::Record(tag, fields) = &**t else {
        return None;
    };
    let [u] = tag.args() else { return None };
    (fields.is_empty() && tag.is("builtin.List.Empty")).then_some(u)
}

pub(super) fn list_item(t: &T) -> Option<(&T, &T, &T)> {
    let Form::Record(tag, fields) = &**t else {
        return None;
    };
    let ([u], [(head, x), (tail, xs)]) = (tag.args(), fields.as_slice()) else {
        return None;
    };
    (tag.is("builtin.List.Item") && head == "value" && tail == "rest").then_some((u, x, xs))
}

// The bare Type of a polymorphic definition has a generalized height.
// Observe its instance at the same levels as the application's head.
fn at_levels(def: &Definition, levels: &[T]) -> Option<(T, T)> {
    if def.levels.len() != levels.len() {
        return None;
    }
    let sub = def
        .levels
        .iter()
        .cloned()
        .zip(levels.iter().cloned())
        .collect();
    Some((def.at_levels(levels), def.ty.sub(&sub)))
}

fn instruction(body: &T, gs: &[Slot], slots: &[Slot], result: &T) -> Option<String> {
    let body = body.unblock();
    match &**body {
        Form::Local(key) => {
            let i = slots
                .iter()
                .rev()
                .chain(gs.iter().rev())
                .position(|p| p.key == *key)?;
            Some(format!("(use {i})"))
        }
        _ if result.is("builtin.List")
            && result.args() == std::slice::from_ref(empty_type(body)?) =>
        {
            Some("empty".into())
        }
        _ => None,
    }
}

// Recover patterns independently from the unspecialized formal keys.
// Readback interns its own declarations, independently of the source
// definitions. The certificate compares the full signature and body.
fn pattern(t: &T, gs: &[Slot], xs: &[Slot]) -> Option<String> {
    match &**t {
        Form::Universe(h) if h.small() => Some("(rigid type)".into()),
        Form::Local(k) => match gs.iter().position(|p| p.key == *k) {
            Some(i) => Some(format!("(meta {i})")),
            None => Some(format!("(prior {})", xs.iter().position(|p| p.key == *k)?)),
        },
        Form::Nominal(n, args) => {
            let head = builtin(n.strip_prefix("builtin.")?)?;
            args.iter().try_fold(format!("(rigid {head})"), |f, x| {
                Some(format!("({f} ∗ {})", pattern(x, gs, xs)?))
            })
        }
        _ => None,
    }
}

impl Context<'_> {
    // Keep the same scope and local keys as the checked caller. In
    // particular an Id proof does not become a conversion premise.
    fn equal(&self, a: &T, b: &T) -> bool {
        let test = |x, y| match self.checker.compare(&self.env, x, y) {
            crate::normalize::Comparison::Equal => true,
            crate::normalize::Comparison::Mismatch => false,
            crate::normalize::Comparison::Exhausted => panic!("incomplete comparison: {x} and {y}"),
        };
        let result = test(a, b);
        assert_eq!(result, test(b, a), "asymmetric conversion: {a} and {b}");
        result
    }

    // Record a whole subexpression after its children. Two occurrences
    // of one value keep separate positions, even when Rust shares a T.
    fn record(&mut self, term: &T, ty: &T) -> Option<&Occurrence> {
        let result = if ty == &T::universe(1) && term == &T::universe(0) {
            None
        } else {
            Some(self.code(ty)?)
        };
        let normal = self.code(term)?;
        self.entries.push(Occurrence {
            term: term.clone(),
            ty: ty.clone(),
            result,
            normal,
        });
        self.entries.last()
    }

    // Check every unordered pair in the same scope. ExpressionAudit
    // checks the entire table and proves the criterion for every pair.
    // Never compare inhabitants of incompatible types.
    fn audit(&self, counts: &mut Audit) {
        counts.occurrences += self.entries.len();
        for (i, a) in self.entries.iter().enumerate() {
            for b in &self.entries[..i] {
                let same_type = self.equal(&a.ty, &b.ty);
                assert_eq!(
                    same_type,
                    a.result == b.result,
                    "types of {} and {}",
                    a.term,
                    b.term
                );
                if !same_type {
                    counts.different_types += 1;
                    continue;
                }
                let equal = self.equal(&a.term, &b.term);
                assert_eq!(
                    equal,
                    a.normal == b.normal,
                    "terms {} and {}",
                    a.term,
                    b.term
                );
                if equal {
                    counts.equal += 1;
                } else {
                    counts.distinct += 1;
                }
            }
        }
    }

    fn slot(&self, key: &str) -> Option<(usize, &Slot)> {
        self.slots.iter().enumerate().find(|(_, p)| p.key == key)
    }

    // Read the canonical code by asking the production checker at
    // every head, including the arguments of nominal types and refl.
    fn code(&self, t: &T) -> Option<String> {
        let head = self.checker.reduce(&self.env, t);
        if !self.equal(t, &head) {
            return None;
        }
        match &*head {
            Form::Local(k) => Some(format!("(local {})", self.slot(k)?.0)),
            Form::Nominal(n, args) => {
                let name = builtin(n.strip_prefix("builtin.")?)?;
                args.iter().try_fold(name.to_string(), |f, x| {
                    Some(format!("({f} ∙ {})", self.code(x)?))
                })
            }
            Form::Universe(h) if h.small() => Some("type".into()),
            Form::Record(..) => {
                if let Some(u) = empty_type(&head) {
                    return Some(format!("(nil {})", self.code(u)?));
                }
                let (u, x, xs) = list_item(&head)?;
                Some(format!(
                    "(cons {} {} {})",
                    self.code(u)?,
                    self.code(x)?,
                    self.code(xs)?
                ))
            }
            Form::Call(f, xs) => {
                let ("builtin.Id.refl" | "builtin.refl", _, [u]) = global(f, 0)? else {
                    return None;
                };
                let [x] = xs.as_slice() else { return None };
                Some(format!("(self {} {})", self.code(u)?, self.code(x)?))
            }
            _ => None,
        }
    }

    // A tree is read *before* normalization. No written/omitted bit
    // or argument position from the unelaborated syntax is needed.
    fn tree(&mut self, term: &T) -> Option<Tree> {
        let (raw, ty) = match &**term {
            Form::Local(k) => {
                let (i, slot) = self.slot(k)?;
                (format!("(C.embed (local {i}))"), slot.ty.clone())
            }
            Form::Nominal(n, args) => {
                let name = builtin(n.strip_prefix("builtin.")?)?;
                let raw = args.iter().try_fold(format!("(C.embed {name})"), |f, x| {
                    Some(format!("({f} · {})", self.tree(x)?.raw))
                })?;
                (raw, T::universe(0))
            }
            Form::Universe(h) if h.small() => ("(name 0)".into(), T::universe(1)),
            Form::Record(..) => {
                let list = |u: &T| T::from(Form::Nominal("builtin.List".into(), vec![u.clone()]));
                if let Some(u) = empty_type(term) {
                    (
                        format!("(name 0 · (name 3 · {}))", self.tree(u)?.raw),
                        list(u),
                    )
                } else {
                    let (u, x, xs) = list_item(term)?;
                    let (tag, head, tail) = (self.tree(u)?, self.tree(x)?, self.tree(xs)?);
                    let ty = list(u);
                    if !self.equal(&head.ty, u) || !self.equal(&tail.ty, &ty) {
                        return None;
                    }
                    (
                        format!("(name 3 · {} · {} · {})", tag.raw, head.raw, tail.raw),
                        ty,
                    )
                }
            }
            Form::Call(head, args) => {
                let (name, levels, inputs) = global(head, 0)?;
                if name != "builtin.refl" {
                    return self.call(term, name, levels, inputs, args);
                }
                let ([u], [x]) = (inputs, args.as_slice()) else {
                    return None;
                };
                let ty = self.tree(u)?;
                let value = self.tree(x)?;
                if !self.equal(&value.ty, u) {
                    return None;
                }
                (
                    format!("(name 4 · {} · {})", ty.raw, value.raw),
                    Form::Nominal("builtin.Id".into(), vec![u.clone(), x.clone(), x.clone()])
                        .into(),
                )
            }
            _ => return None,
        };
        self.record(term, &ty)?;
        Some(Tree { raw, ty })
    }

    fn call(
        &mut self,
        term: &T,
        name: &str,
        levels: &[T],
        inputs: &[T],
        args: &[T],
    ) -> Option<Tree> {
        let pos = key(self.module, name.strip_prefix("#root.")?)?;
        let def = self.checker.report.image.definitions.get(name)?;
        let (body, ty) = at_levels(def, levels)?;
        let (gs, ty, lambda) = match (&*ty, &*body) {
            (Form::Forall(ps, r), Form::Lambda(qs, b)) if ps == qs => (ps.as_slice(), r, b),
            _ => (&[][..], &ty, &body),
        };
        let (Form::Pi(slots, purity, ret), Form::Lambda(params, body)) = (&**ty, &**lambda) else {
            return None;
        };
        if !purity.is_pure()
            || slots != params
            || gs.len() != inputs.len()
            || slots.len() != args.len()
        {
            return None;
        }
        let env = scope(self.checker, name, gs.iter().chain(slots))?;
        let normal = self.checker.reduce(&env, body);
        if !self.checker.equal(&env, body, &normal) {
            return None;
        }
        let body = instruction(&normal, gs, slots, ret)?;
        let mut sub = Subst::new();
        let g = seq(gs
            .iter()
            .enumerate()
            .map(|(i, p)| pattern(&p.ty, &gs[..i], &[])))?;
        let ps = seq(slots
            .iter()
            .enumerate()
            .map(|(i, p)| pattern(&p.ty, gs, &slots[..i])))?;
        let r = pattern(ret, gs, slots)?;
        let schema = self
            .programs
            .register(format!("(program (fn {g} {ps} {r}) {body})"));
        let mut raw = Vec::new();
        let domains = seq(gs
            .iter()
            .chain(slots)
            .zip(inputs.iter().chain(args))
            .map(|(p, v)| {
                if p.upper || p.erased || p.key == "_" {
                    return None;
                }
                let domain = p.ty.sub(&sub);
                let child = self.tree(v)?;
                if !self.equal(&domain, &child.ty) {
                    return None;
                }
                raw.push(child.raw);
                sub.insert(p.key.clone(), v.clone());
                self.code(&domain)
            }))?;
        let ty = ret.sub(&sub);
        let implicit = seq(inputs.iter().map(|t| self.code(t)))?;
        let ordinary = seq(args.iter().map(|t| self.code(t)))?;
        let classifier = self.tree(&ty)?.raw;
        let e = self.record(term, &ty)?;
        let (result, normal) = (e.result.as_ref()?, &e.normal);
        let call =
            format!("(invoke {pos} {implicit} {ordinary} {domains} {result} (hit {normal}))");
        let stack = seq(raw.into_iter().rev().map(Some))?;
        let raw = format!("(delta {call} program{schema} {classifier} {stack})");
        Some(Tree { raw, ty })
    }

    fn assertion(&mut self, term: &T, result: &T) -> Option<String> {
        let Form::Call(head, args) = &**term else {
            return None;
        };
        let [z] = args.as_slice() else { return None };
        let [ty, lhs, rhs] = result.args() else {
            return None;
        };
        let level = u64::from(ty == &T::universe(0));
        let ("builtin.refl", [_], [u]) = global(head, level)? else {
            return None;
        };
        let (l, r, witness) = (self.tree(lhs)?, self.tree(rhs)?, self.tree(z)?);
        if !result.is("builtin.Id")
            || u != ty
            || !self.equal(&l.ty, ty)
            || !self.equal(&r.ty, ty)
            || !self.equal(&witness.ty, u)
            || !self.equal(lhs, rhs)
            || !self.equal(z, lhs)
            || !self.equal(z, rhs)
        {
            return None;
        }
        Some(format!(
            "proves {} {} {} {} {}",
            self.tree(ty)?.raw,
            l.raw,
            r.raw,
            self.tree(u)?.raw,
            witness.raw,
        ))
    }

    fn pair(&mut self, term: &T, i: usize, j: usize) -> Option<String> {
        let Form::Call(_, args) = &**term else {
            return None;
        };
        let (x, y) = (args.get(i)?, args.get(j)?);
        let (a, b) = (self.tree(x)?, self.tree(y)?);
        let converts = self.equal(&a.ty, &b.ty) && self.equal(x, y);
        Some(format!(
            "comparison {} {} {} {} {converts}",
            self.tree(&a.ty)?.raw,
            a.raw,
            self.tree(&b.ty)?.raw,
            b.raw
        ))
    }

    fn cube(&mut self, dims: &[String], output: &T, walls: &[(Face, T)]) -> Option<String> {
        let Form::At(p, projected, original) = &**output else {
            return None;
        };
        let [axis] = projected.as_slice() else {
            return None;
        };
        let i = position(dims, axis)?;
        if !matches!(&**p, Form::Local(k) if k == &self.slots.last()?.key) {
            return None;
        }
        let Form::Cube(vars, u, ends) = &**original else {
            return None;
        };
        let [v] = vars.as_slice() else { return None };
        let [(Face::End(a, false), l), (Face::End(b, true), r)] = ends.as_slice() else {
            return None;
        };
        let path = &self.slots.last()?.ty;
        if a != v
            || b != v
            || self.code(u)? != "type"
            || !path.is("builtin.Path")
            || !matches!(path.args(), [ty, x, y] if ty == u && x == l && y == r)
        {
            return None;
        }
        let rows = seq(walls.iter().map(|(f, term)| {
            let mut tests = vec![];
            clause(dims, f, &mut tests)?;
            // A checked clause is a map keyed by fresh names. Compare
            // binder positions, not the lexical order of those names.
            tests.sort_unstable();
            let guard = seq(tests.into_iter().map(|(i, b)| Some(format!("({i} , {b})"))))?;
            Some(format!("({guard} , {})", self.tree(term)?.raw))
        }))?;
        Some(format!(
            "wall {i} {} {} {rows}",
            self.code(l)?,
            self.code(r)?
        ))
    }
}

pub(super) fn scope<'a>(
    checker: &Checker,
    name: &str,
    slots: impl Iterator<Item = &'a Slot>,
) -> Option<Env> {
    let mut env = Env::at(checker.world.defs.get(name)?).logic();
    for slot in slots {
        env.insert(&slot.key, slot);
    }
    Some(env)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Observation {
    pub result: String,
    pub parameters: String,
    pub labels: String,
}

pub fn project(
    module: &Module,
    caller: &Item,
    site: Site,
    checker: &Checker,
    programs: &mut super::Schemas,
    counts: &mut Audit,
) -> Option<Observation> {
    let def = checker
        .report
        .image
        .definitions
        .get(&format!("#root.{}", caller.name.node))?;
    let (body, ty) = at_levels(def, &vec![T::universe(0); def.levels.len()])?;
    let (gs, body, ty) = match (&*body, &*ty) {
        (Form::Lambda(xs, b), Form::Forall(ys, t)) if xs == ys => (xs.as_slice(), b, t),
        _ => (&[][..], &body, &ty),
    };
    if gs.len() != caller.generics.len() {
        return None;
    }
    let (xs, term, result) = match (&**body, &**ty) {
        (Form::Lambda(xs, body), Form::Pi(ys, effect, ret)) if xs == ys && effect.is_pure() => {
            if let Site::Parameter(i) = site {
                (xs.get(..i)?, &xs.get(i)?.ty, ret)
            } else {
                let Form::Block(t) = &**body else { return None };
                (xs.as_slice(), t, ret)
            }
        }
        _ if caller.kind == Kind::Static
            && matches!(site, Site::Body)
            && caller.params.is_empty() =>
        {
            (&[][..], body, ty)
        }
        _ => return None,
    };
    let all = [gs, xs].concat();
    let slots = all.as_slice();
    let env = scope(
        checker,
        &format!("#root.{}", caller.name.node),
        slots.iter(),
    )?;
    let mut ctx = Context {
        module,
        programs,
        checker,
        slots,
        env,
        entries: vec![],
    };
    let (locals, observed) = match (site, &**term) {
        (Site::Pair(i, j), _) => (slots, ctx.pair(term, i, j)?),
        (Site::Refl, _) => (slots, ctx.assertion(term, result)?),
        (_, Form::Cube(vars, output, walls)) => {
            (slots.split_last()?.1, ctx.cube(vars, output, walls)?)
        }
        (Site::Body | Site::Parameter(_), _) => {
            let body = ctx.tree(term)?;
            let domain = matches!(site, Site::Parameter(_));
            let small = T::universe(0);
            let result = if domain { &small } else { result };
            if !ctx.equal(&body.ty, result) {
                return None;
            }
            let (goal, ty) = if domain || caller.annotation.is_some() {
                let ty = ctx.tree(&body.ty)?.raw;
                (format!("(hit {})", ctx.tree(result)?.raw), ty)
            } else {
                // The inferred declaration type is an independent part of the image.
                ("miss".into(), ctx.tree(result)?.raw)
            };
            (slots, format!("returns-tree {goal} {ty} {}", body.raw))
        }
    };
    if slots.iter().any(|s| s.upper || s.erased) {
        return None;
    }
    let context = seq(locals.iter().map(|s| ctx.code(&s.ty)))?;
    let parameters = seq(locals.iter().map(|s| Some(ctx.tree(&s.ty)?.raw)))?;
    ctx.audit(counts);
    Some(Observation {
        result: format!("{context} , {observed}"),
        parameters,
        labels: seq(ctx.entries.iter().map(|e| Some(e.label())))?,
    })
}
