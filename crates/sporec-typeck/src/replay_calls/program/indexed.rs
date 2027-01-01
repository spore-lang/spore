//! A checked family may depend on the selected index and on every
//! preceding field. Validate the telescope in source, in the live
//! header, and again in the published definition on acceptance.
mod syntax;
use super::{Endpoints, Probe, checked_witness, compare, recursion, types::Types};
use crate::{
    Checker, Env, Value,
    core::{Form, Height, Slot, T},
};
use sporec_parser::Expr;
use std::cell::RefCell;

// Family and field ordinals are read from the synthesized type.
// Do not regenerate the application by counting successful checks.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Parameter {
    pub(super) family: usize,
    pub(super) fields: Vec<usize>,
    pub(super) equal: bool,
}

pub(super) struct Comparison {
    pub(super) arguments: Option<Vec<T>>,
    pub(super) parameter: Parameter,
}

#[derive(Clone)]
pub(super) struct Indexed {
    owner: String,
    families: Vec<(String, Height)>,
    fields: Vec<String>,
    pub(super) callback: String,
    levels: Vec<String>,
    domains: Vec<Expr>,
    pub(super) indices: Vec<Expr>,
}

#[derive(Clone, Copy)]
pub(super) struct Callee<'a> {
    source: &'a Indexed,
    families: &'a [Slot],
    fields: &'a [Slot],
    callback: &'a Slot,
    formals: &'a [Slot],
    goal: &'a T,
    domain: &'a T,
}

fn application<'a>(t: &'a T, head: &Slot, fields: &[Slot]) -> Option<&'a T> {
    let Form::Call(f, xs) = &**t else { return None };
    let (index, args) = xs.split_first()?;
    (f == &head.term() && args.iter().cloned().eq(fields.iter().map(Slot::term))).then_some(index)
}

fn pi(t: &T) -> Option<(&[Slot], &T)> {
    let Form::Pi(xs, purity, result) = &**t else {
        return None;
    };
    (purity.is_pure() && xs.iter().all(|s| !s.upper && !s.erased)).then_some((xs, result))
}

// The domains of the ith family and of k itself have this shape.
// Compare keys in each binder's own scope, even for equal types.
fn parameters<'a>(
    f: &'a Slot,
    families: &[Slot],
    domain: &T,
) -> Option<(&'a Slot, &'a [Slot], &'a T)> {
    let (params, result) = pi(&f.ty)?;
    let (i, fields) = params.split_first()?;
    (&i.ty == domain && fields.len() == families.len()).then_some(())?;
    for (j, (x, g)) in fields.iter().zip(families).enumerate() {
        (application(&x.ty, g, &fields[..j])? == &i.term()).then_some(())?;
    }
    Some((i, fields, result))
}

fn named(slot: &Slot, name: &str) -> bool {
    !slot.upper && !slot.erased && slot.key.split_once('#').is_some_and(|(_, n)| n == name)
}

impl Indexed {
    pub(super) fn count(&self) -> usize {
        self.fields.len()
    }
    pub(super) fn domain(&self) -> &Expr {
        &self.domains[0]
    }
    pub(super) fn carrier(&self, schema: &Types, ty: &T) -> Option<String> {
        for d in &self.domains {
            schema.annotated(d, ty)?;
        }
        schema.carrier(ty)
    }

    fn levels(&self) -> Vec<T> {
        self.levels
            .iter()
            .map(|l| T::from(Form::Universe(Height::variable(l))))
            .collect()
    }

    fn signature<'a>(
        &'a self,
        gs: &'a [Slot],
        params: &'a [Slot],
        result: &'a T,
    ) -> Option<Callee<'a>> {
        let (family, prior) = gs.split_last()?;
        let (k, rest) = params.split_last()?;
        let (formals, fields) = rest.split_at(rest.len().checked_sub(self.count())?);
        (gs.len() == self.families.len() && named(k, &self.callback)).then_some(())?;
        let domain = &pi(&gs.first()?.ty)?.0.first()?.ty;
        for (j, (g, (name, level))) in gs.iter().zip(&self.families).enumerate() {
            let (_, _, u) = parameters(g, &gs[..j], domain)?;
            (named(g, name) && matches!(&**u,Form::Universe(l) if l==level)).then_some(())?;
        }
        let (i, xs, output) = parameters(k, prior, domain)?;
        (application(output, family, xs)? == &i.term()).then_some(())?;
        let goal = application(result, family, fields)?;
        for (j, (p, g)) in fields.iter().zip(prior).enumerate() {
            (named(p, &self.fields[j]) && application(&p.ty, g, &fields[..j])? == goal)
                .then_some(())?;
        }
        Some(Callee {
            source: self,
            families: gs,
            fields,
            callback: k,
            formals,
            goal,
            domain,
        })
    }

    pub(super) fn header<'a>(&'a self, c: &'a Checker) -> Option<Callee<'a>> {
        let h = c.headers.get(&self.owner)?;
        self.signature(&h.generics, &h.params, h.result.as_ref()?)
    }

    pub(super) fn accepted(&self, c: Checker, layout: &super::Returns) -> Option<Endpoints> {
        let def = c.report.image.definitions.get(&self.owner)?;
        let (Form::Forall(gs, ty), Form::Lambda(fs, value)) = (&*def.ty, &*def.body) else {
            return None;
        };
        let (params, result) = pi(ty)?;
        let Form::Lambda(xs, body) = &**value else {
            return None;
        };
        (def.levels == self.levels && fs == gs && xs == params).then_some(())?;
        let caller = self.signature(gs, params, result)?;
        let z = checked_witness(body, super::returns::Head::Callback(caller), layout)?;
        Some(Endpoints {
            slots: caller.formals.to_vec(),
            ty: caller.domain.clone(),
            terms: [caller.goal.clone(), caller.goal.clone(), z],
            checker: c,
        })
    }

    pub(super) fn delivered(&self, run: &Probe<'_>, mut values: Vec<T>) -> Option<T> {
        let c = &run.ends.checker;
        let actual = self.header(c)?;
        values.extend(actual.fields.iter().map(Slot::term));
        values.push(actual.callback.term());
        let call = T::from(Form::Global(self.owner.clone(), self.levels()))
            .instantiate(actual.families.iter().map(Slot::term).collect())
            .call(values);
        let head = c.observe_head(run.env, &call, &RefCell::default())?;
        application(&head, actual.callback, actual.fields).cloned()
    }
}

impl<'a> Callee<'a> {
    pub(super) fn abstracted(&self) -> impl Iterator<Item = &'a Slot> {
        self.families
            .iter()
            .chain(self.fields)
            .chain([self.callback])
    }

    // Check all data and dependent arguments before projecting the index.
    pub(super) fn index(&self, value: &T) -> Option<(Option<Vec<T>>, T)> {
        if let Some(z) = application(value, self.callback, self.fields) {
            return Some((None, z.clone()));
        }
        let Form::Call(fun, args) = &**value else {
            return None;
        };
        let Form::Instantiate(target, hidden) = &**fun else {
            return None;
        };
        let Form::Global(q, levels) = &**target else {
            return None;
        };
        let (k, rest) = args.split_last()?;
        let (xs, fields) = rest.split_at_checked(self.formals.len())?;
        (q == &self.source.owner
            && levels == &self.source.levels()
            && hidden
                .iter()
                .cloned()
                .eq(self.families.iter().map(Slot::term))
            && fields
                .iter()
                .cloned()
                .eq(self.fields.iter().map(Slot::term))
            && k == &self.callback.term())
            .then_some(())?;
        let substitution = recursion::specialize(self.formals, xs)?;
        Some((Some(xs.to_vec()), self.goal.sub(&substitution)))
    }

    // These operands come from a pre-expect observation. A different
    // local with a convertible type must not pass for a forwarded field.
    pub(super) fn input(&self, i: usize, recursive: bool, expected: &T) -> Option<()> {
        let ty = if recursive {
            &self.formals.get(i)?.ty
        } else {
            self.domain
        };
        (ty == expected).then_some(())
    }

    // Both a dependent argument and the result synthesize a family
    // application. Recover its slots before comparing with the target
    // built by the call checker. A rebound p of the same type is not
    // the declared p, even if both carry the same source name.
    pub(super) fn observe(
        &self,
        c: &Checker,
        env: &Env,
        field: Option<usize>,
        expected: &T,
        v: &Value,
    ) -> Option<Comparison> {
        let Form::Call(head, xs) = &*v.ty else {
            return None;
        };
        let (inferred, inputs) = xs.split_first()?;
        let family = self.families.iter().position(|s| s.term() == *head)?;
        let fields = inputs
            .iter()
            .map(|x| self.fields.iter().position(|s| s.term() == *x))
            .collect::<Option<Vec<_>>>()?;
        let n = field.unwrap_or(self.fields.len());
        (family == n && fields.iter().copied().eq(0..n)).then_some(())?;
        let goal = application(expected, self.families.get(n)?, self.fields.get(..n)?)?;
        let arguments = if let Some(j) = field {
            let actual = self.fields.get(j)?;
            (v.term == actual.term() && v.ty == actual.ty).then_some(())?;
            Some(vec![self.goal.clone(), goal.clone()])
        } else {
            compare(c, env, self.goal, goal)?.then_some(())?;
            let (args, index) = self.index(&c.resolve_levels(&v.term))?;
            (inferred == &index).then_some(())?;
            args
        };
        let (equal, _) =
            super::local::result(c, env, &v.ty, expected, [goal, goal], [inferred, inferred])?;
        Some(Comparison {
            arguments,
            parameter: Parameter {
                family,
                fields,
                equal,
            },
        })
    }
}

// Both levels of the result consume the same checked conversion.
pub(super) const KERNEL: &str =
    "  module Result = Family.Application using (call; computes; module After)
  module Branch = Family.AtSite.Indexed using (call; computes)
  module Suffix = Family.WithFields fieldCount refl using (module Bind; module Supply; checked-fields)
";
