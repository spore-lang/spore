//! A size-changing self-call returning a constructed list. Accept
//! exactly the empty and item equations used by Cartesian.RecursiveList.
use super::{empty_type, global, list_item, scope};
use crate::{
    Checker,
    core::{Definition, Form, Pat, Slot, T},
    normalize::{Comparison, heights},
    termination,
};

pub(in crate::replay_calls) fn function(d: &Definition) -> Option<(&[Slot], &T, &T)> {
    let (Form::Lambda(xs, b), Form::Pi(ys, purity, t)) = (&*d.body, &*d.ty) else {
        return None;
    };
    (d.levels.is_empty()
        && xs == ys
        && purity.is_pure()
        && xs.iter().all(|s| !s.erased && !s.upper))
    .then_some((xs, b.unblock(), t))
}

fn argument<'a>(call: &'a T, name: &str) -> Option<&'a T> {
    let Form::Call(f, args) = &**call else {
        return None;
    };
    let [x] = args.as_slice() else { return None };
    (f == &T::global(name)).then_some(x)
}

pub(in crate::replay_calls) fn definition(c: &Checker, name: &str) -> Option<bool> {
    let d = c.report.image.definitions.get(name)?;
    let int = &T::builtin("Int");
    let list = &T::from(Form::Nominal("builtin.List".into(), vec![int.clone()]));
    let ([xs], body, result) = function(d)? else {
        return None;
    };
    let Form::Match(subject, arms) = &**body else {
        return None;
    };
    let [(empty, nil), (item, cell)] = arms.as_slice() else {
        return None;
    };
    let Pat::Record(kind, fields) = &item.pattern else {
        return None;
    };
    let [(v, Pat::Bind(x)), (r, Pat::Bind(tail))] = fields.as_slice() else {
        return None;
    };
    let (u, head, rest) = list_item(cell)?;
    (xs.ty == *list && result == list && subject == &xs.term()
        && empty.guards.is_empty() && item.guards.is_empty()
        && matches!(&empty.pattern, Pat::Record(k, parts) if k == "builtin.List.Empty" && parts.is_empty())
        && empty_type(nil)? == int && kind == "builtin.List.Item"
        && v == "value" && r == "rest" && x != tail && u == int
        && head == &T::local(x) && argument(rest, name)? == &T::local(tail)).then_some(())?;
    termination::unary_self_edge(c, name)
}

pub(in crate::replay_calls) struct Observation {
    pub positions: [Vec<usize>; 3],
    pub result: Vec<usize>,
    pub heights: Vec<(usize, usize)>,
    pub credits: Vec<(usize, usize)>,
}

pub(in crate::replay_calls) fn project(
    c: &Checker,
    callee: &str,
    caller: &str,
) -> Option<Observation> {
    let defs = &c.report.image.definitions;
    let (slots, witness, goal) = function(defs.get(caller)?)?;
    let [list, lhs, rhs] = goal.args() else {
        return None;
    };
    let [int] = list.args() else { return None };
    let Form::Call(head, args) = &**witness else {
        return None;
    };
    let [z] = args.as_slice() else { return None };
    let ("builtin.refl", [_], [u]) = global(head, 0)? else {
        return None;
    };
    if !goal.is("builtin.Id")
        || !list.is("builtin.List")
        || int != &T::builtin("Int")
        || list != u
        || slots.iter().any(|s| &s.ty != int)
    {
        return None;
    }
    let env = scope(c, caller, slots.iter())?;
    let key = |t: &T| slots.iter().position(|s| &s.term() == t);
    let spine = |mut t: &T| {
        let mut xs = vec![];
        while let Some((ty, x, tail)) = list_item(t) {
            if ty != int {
                return None;
            }
            xs.push(key(x)?);
            t = tail;
        }
        (empty_type(t)? == int).then_some(xs)
    };
    let input = argument(lhs, callee)?;
    let positions = [spine(input)?, spine(rhs)?, spine(z)?];
    for (a, b) in [(rhs, lhs), (lhs, z), (z, lhs), (rhs, z), (z, rhs)] {
        if c.compare(&env, a, b) != Comparison::Equal {
            return None;
        }
    }
    // Follow the forward comparison itself. The next obligation must
    // use these very tails, including the residual recursive call.
    let mut visits = c.observe_conversion(&env, lhs, rhs)?.into_iter();
    let mut pair = [lhs.clone(), rhs.clone()];
    let mut xs = input;
    let mut result = vec![];
    let mut sizes = vec![];
    let mut credits = vec![];
    loop {
        let step = visits.next()?;
        let [reduced, literal] = &step.heads;
        if step.inputs != pair || literal != &pair[1] {
            return None;
        }
        sizes.push(heights(&pair[0], reduced));
        credits.push(step.credits);
        let Some((_, _, tail)) = list_item(xs) else {
            if empty_type(reduced)? != int || empty_type(literal)? != int || visits.next().is_some()
            {
                return None;
            }
            break;
        };
        let (ty, x, rest) = list_item(reduced)?;
        let (_, _, other) = list_item(literal)?;
        if ty != int || argument(rest, callee)? != tail {
            return None;
        }
        result.push(key(x)?);
        xs = tail;
        pair = [rest.clone(), other.clone()];
    }
    Some(Observation {
        positions,
        result,
        heights: sizes,
        credits,
    })
}
