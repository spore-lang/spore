//! Fold the pre-expect operands of a call in source order. Specialize
//! each new domain with the actual earlier values. A failed operand
//! never produces a callback check or a result that was not visited.
use super::super::{
    Leaf,
    indexed::{Actuals, Indexed, ReturnState},
};
use super::{Trace, Visit, context, slots};
use sporec_parser::{Module, Span};
use std::cell::RefCell;

enum Phase {
    Implicit,
    Body,
    Argument,
    Result,
    Post,
}

pub(super) fn observe(
    module: &Module,
    leaves: &[Leaf],
    source: Indexed,
) -> (crate::Result<crate::Checker>, Trace) {
    let mut sites = Vec::new();
    let mut steps = Vec::new();
    let continuations: Vec<_> = leaves.iter().map(|l| l.post.clone()).collect();
    let transfers: Vec<_> = leaves.iter().map(|l| l.transfer.clone()).collect();
    for (k, leaf) in leaves.iter().enumerate() {
        if let Some(after) = &leaf.post
            && let Some(at) = after.inserted
        {
            for (j, s) in after.sites[..at].iter().enumerate() {
                sites.push(s.span);
                steps.push((j, Phase::Post, k));
            }
        }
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
        if let Some(after) = &leaf.post {
            for (j, s) in after
                .sites
                .iter()
                .enumerate()
                .skip(after.inserted.map_or(0, |i| i + 1))
            {
                sites.push(s.span);
                steps.push((j, Phase::Post, k));
            }
        }
    }
    let n = source.count();
    let prior = RefCell::new(Actuals::default());
    let returns = RefCell::new(ReturnState::default());
    let (checked, flat) =
        Trace::inferences(module, sites, true, move |i, c, env, expected, value| {
            let (j, phase, k) = steps.get(i)?;
            let transfer = transfers.get(*k)?.as_ref();
            let post = continuations.get(*k)?.as_ref();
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
            if !matches!(phase, Phase::Implicit | Phase::Post) {
                (*j == terms.explicit.len()).then_some(())?;
            }
            let (arguments, equal, step) = match phase {
                Phase::Implicit => {
                    (*j == terms.hidden.len()).then_some(())?;
                    let equal = callee.implicit(c, env, transfer?, &mut terms, expected?, value)?;
                    (None, equal, None)
                }
                Phase::Body => {
                    let equal =
                        callee.inside(c, env, transfer?, &terms, &mut scope, (expected?, value))?;
                    (None, equal, None)
                }
                Phase::Result => {
                    let at = post.and_then(|p| p.inserted);
                    ((post.is_some() && at.is_none()) == expected.is_none()).then_some(())?;
                    let (data, mut result) = callee.result(
                        c,
                        env,
                        transfer,
                        &terms,
                        if post.is_some() { None } else { expected },
                        value,
                    )?;
                    if let Some(after) = post {
                        let mut state = returns.borrow_mut();
                        state.start(c, value, at.is_some_and(|j| j > 0));
                        if let Some(j) = at {
                            result = state.observe(
                                callee,
                                (c, env),
                                after,
                                j,
                                &mut scope,
                                (expected, value),
                            )?;
                        }
                    }
                    (data, result.equal, Some(result))
                }
                Phase::Post => {
                    let p = returns.borrow_mut().observe(
                        callee,
                        (c, env),
                        post?,
                        *j,
                        &mut scope,
                        (expected, value),
                    )?;
                    (None, p.equal, Some(p))
                }
                Phase::Argument => {
                    let (equal, step) =
                        callee.observe(c, env, transfer, &terms, expected?, value)?;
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
        // In a nested application the child's arguments are preceded
        // by the already checked siblings. Keep their actual order in
        // the application report, after the separate transfer fields.
        let before = leaf.post.as_ref().and_then(|p| p.inserted).unwrap_or(0);
        let (earlier, rest) = seen.split_at_checked(before)?;
        seen = rest;
        let mut siblings = Vec::new();
        for v in earlier {
            let [p] = v.parameters.as_slice() else {
                return None;
            };
            (&v.slots == reference && v.arguments.is_none() && v.pair == (true, true) && p.equal)
                .then_some(())?;
            siblings.push(p.clone());
        }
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
        let mut value = if let Some(v) = outcome {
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
            checks.extend(siblings);
            checks.push(step.clone());
            v
        };
        if value.pair.0
            && let Some(after) = &leaf.post
        {
            for s in after.sites.iter().skip(after.inserted.map_or(0, |i| i + 1)) {
                let (v, rest) = seen.split_first()?;
                seen = rest;
                let [p] = v.parameters.as_slice() else {
                    return None;
                };
                (&v.slots == reference && v.arguments.is_none() && v.pair == (p.equal, p.equal))
                    .then_some(())?;
                checks.push(p.clone());
                value = v;
                if !p.equal {
                    (failed == Some(s.span) && seen.is_empty()).then_some(())?;
                    break;
                }
            }
        }
        prefix.push(Visit {
            arguments: actual,
            pair: value.pair,
            slots: reference.clone(),
            parameters: checks,
        });
    }
    seen.is_empty().then_some(prefix)
}
