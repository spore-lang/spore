//! Fold the pre-expect operands of a call in source order. Specialize
//! each new domain with the actual earlier values. A failed operand
//! never produces a callback check or a result that was not visited.
use super::super::{
    Leaf,
    indexed::{Actuals, Indexed},
};
use super::{Trace, Visit, context, slots};
use sporec_parser::{Module, Span};
use std::cell::RefCell;

enum Phase {
    Implicit,
    Body,
    Argument,
    Result,
}

pub(super) fn observe(
    module: &Module,
    leaves: &[Leaf],
    source: Indexed,
) -> (crate::Result<crate::Checker>, Trace) {
    let mut sites = Vec::new();
    let mut steps = Vec::new();
    let transfers: Vec<_> = leaves.iter().map(|l| l.transfer.clone()).collect();
    for (k, leaf) in leaves.iter().enumerate() {
        for (j, span) in leaf.hidden.iter().enumerate() {
            sites.push(*span);
            steps.push((j, Phase::Implicit, k));
        }
        for (j, operand) in leaf.operands.iter().enumerate() {
            if let Some(body) = operand.body {
                sites.push(body);
                steps.push((j, Phase::Body, k));
            }
            sites.push(operand.argument);
            steps.push((j, Phase::Argument, k));
        }
        sites.push(leaf.span);
        steps.push((leaf.operands.len(), Phase::Result, k));
    }
    let n = source.count();
    let prior = RefCell::new(Actuals::default());
    let (checked, flat) = Trace::collect(module, sites, move |i, c, env, expected, value| {
        let (j, phase, k) = steps.get(i)?;
        let transfer = transfers.get(*k)?.as_ref();
        let callee = source.header(c)?;
        let mut scope = slots(env)?;
        for x in callee.abstracted() {
            let at = scope
                .iter()
                .position(|&(key, ty)| key == x.key && ty == &x.ty)?;
            scope.remove(at);
        }
        let mut terms = prior.borrow_mut();
        if *j == 0 && (matches!(phase, Phase::Implicit) || transfer.is_none()) {
            *terms = Actuals::default();
        }
        if !matches!(phase, Phase::Implicit) {
            (*j == terms.explicit.len()).then_some(())?;
        }
        let (arguments, equal, step) = match phase {
            Phase::Implicit => {
                (*j == terms.hidden.len()).then_some(())?;
                let equal = callee.implicit(c, env, transfer?, &mut terms, expected, value)?;
                (None, equal, None)
            }
            Phase::Body => {
                let equal =
                    callee.inside(c, env, transfer?, &terms, &mut scope, (expected, value))?;
                (None, equal, None)
            }
            Phase::Result => {
                let (data, result) = callee.result(c, env, transfer, &terms, expected, value)?;
                (data, result.equal, Some(result))
            }
            Phase::Argument => {
                let (equal, step) = callee.observe(c, env, transfer, &terms, expected, value)?;
                terms.explicit.push(value.term.clone());
                let data_len = if transfer.is_some() {
                    callee.data_count()
                } else {
                    1
                };
                let data = (*j < data_len).then(|| vec![c.resolve_levels(&value.term)]);
                (data, equal, step)
            }
        };
        let mut visit = context(c, scope, arguments, (equal, equal))?;
        visit.parameters.extend(step);
        Some(visit)
    });
    let failed = checked.as_ref().err().map(|e| e.span);
    let prefix = collapse(leaves, n, &flat.prefix, failed);
    (
        checked,
        Trace {
            sites: leaves.iter().map(|l| l.span).collect(),
            invalid: flat.invalid || prefix.is_none(),
            prefix: prefix.unwrap_or_default(),
        },
    )
}

fn collapse(
    leaves: &[Leaf],
    n: usize,
    mut seen: &[Visit],
    failed: Option<Span>,
) -> Option<Vec<Visit>> {
    let mut prefix = Vec::new();
    for leaf in leaves {
        if seen.is_empty() {
            break;
        }
        let data = leaf.arguments.as_ref().map_or(1, Vec::len);
        let reference = &seen.first()?.slots;
        for span in &leaf.hidden {
            let (v, rest) = seen.split_first()?;
            seen = rest;
            (&v.slots == reference
                && v.pair.0 == v.pair.1
                && v.arguments.is_none()
                && v.parameters.is_empty())
            .then_some(())?;
            if !v.pair.0 {
                (failed == Some(*span) && seen.is_empty()).then_some(())?;
                prefix.push(v.clone());
                return Some(prefix);
            }
        }
        let (inputs, rest) = seen.split_at_checked(data)?;
        seen = rest;
        let args = inputs
            .iter()
            .map(|v| {
                let [x] = v.arguments.as_deref()? else {
                    return None;
                };
                (&v.slots == reference && v.pair == (true, true) && v.parameters.is_empty())
                    .then(|| x.clone())
            })
            .collect::<Option<Vec<_>>>()?;
        let actual = leaf.arguments.is_some().then_some(args);
        let mut checks = vec![];
        let mut outcome = None;
        for (j, site) in leaf.operands[data..].iter().enumerate() {
            if let Some(span) = site.body {
                let (body, rest) = seen.split_first()?;
                seen = rest;
                (&body.slots == reference
                    && body.arguments.is_none()
                    && body.parameters.is_empty()
                    && body.pair.0 == body.pair.1)
                    .then_some(())?;
                if !body.pair.0 {
                    (failed == Some(span) && seen.is_empty()).then_some(())?;
                    outcome = Some(body);
                    break;
                }
            }
            let (v, rest) = seen.split_first()?;
            seen = rest;
            (&v.slots == reference
                && v.arguments.is_none()
                && v.pair.0 == v.pair.1
                && v.parameters.len() == usize::from(j < n))
            .then_some(())?;
            checks.extend(v.parameters.iter().cloned());
            if !v.pair.0 {
                ((j == 0 || leaf.transfer.is_some())
                    && failed == Some(site.argument)
                    && seen.is_empty())
                .then_some(())?;
                outcome = Some(v);
                break;
            }
        }
        let value = if let Some(v) = outcome {
            v
        } else {
            let (v, rest) = seen.split_first()?;
            seen = rest;
            (&v.slots == reference
                && v.arguments == actual
                && (v.pair == (true, true)
                    || ((n == 0 || leaf.transfer.is_some())
                        && failed == Some(leaf.span)
                        && seen.is_empty())))
            .then_some(())?;
            let [step] = v.parameters.as_slice() else {
                return None;
            };
            checks.push(step.clone());
            v
        };
        prefix.push(Visit {
            arguments: actual,
            pair: value.pair,
            slots: reference.clone(),
            parameters: checks,
        });
    }
    seen.is_empty().then_some(prefix)
}
