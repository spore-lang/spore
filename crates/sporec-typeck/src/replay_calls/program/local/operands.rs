//! Read the checks preceding each result in the same elaboration.
//! In particular a bad p : B(i) prevents the checker from visiting
//! q : D(i,p) or the enclosing application. Do not synthesize either.
use super::super::{Leaf, compare, indexed::Indexed};
use super::{Trace, Visit, context, slots};
use crate::{Checker, core::Subst};
use sporec_parser::{Module, Span};

enum Check {
    Input(usize, bool),
    Field(usize),
    Result,
}

pub(super) fn observe(
    module: &Module,
    leaves: &[Leaf],
    source: Indexed,
) -> (crate::Result<Checker>, Trace) {
    let n = source.count();
    let mut sites = Vec::new();
    let mut steps = Vec::new();
    for leaf in leaves {
        let recursive = leaf.arguments.is_some();
        for (j, span) in leaf.operands.iter().enumerate() {
            let inputs = leaf.operands.len() - n;
            sites.push(*span);
            steps.push(if j < inputs {
                Check::Input(j, recursive)
            } else {
                Check::Field(j - inputs)
            });
        }
        sites.push(leaf.span);
        steps.push(Check::Result);
    }
    let (checked, flat) = Trace::collect(module, sites, move |i, c, env, expected, value| {
        let callee = source.header(c)?;
        let mut scope = slots(env)?;
        for x in callee.abstracted() {
            let at = scope
                .iter()
                .position(|&(key, ty)| key == x.key && ty == &x.ty)?;
            scope.remove(at);
        }
        let field = match steps.get(i)? {
            Check::Input(j, recur) => {
                callee.input(*j, *recur, expected)?;
                compare(c, env, &value.ty, expected)?.then_some(())?;
                return context(
                    c,
                    scope,
                    Some(vec![c.resolve_levels(&value.term)]),
                    (true, true),
                );
            }
            Check::Field(j) => Some(*j),
            Check::Result => None,
        };
        let observed = callee.observe(c, env, field, expected, value)?;
        let equal = observed.parameter.equal;
        let mut visit = context(c, scope, observed.arguments, (equal, equal))?;
        visit.parameters.push(observed.parameter);
        Some(visit)
    });
    if n == 0 {
        return (checked, flat);
    }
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
    let mut prefix = vec![];
    for leaf in leaves {
        if seen.is_empty() {
            break;
        }
        let arity = leaf.operands.len().checked_sub(n)?;
        let (inputs, rest) = seen.split_at_checked(arity)?;
        seen = rest;
        let reference = &inputs.first()?.slots;
        let args = inputs
            .iter()
            .map(|v| {
                let [x] = v.arguments.as_deref()? else {
                    return None;
                };
                (&v.slots == reference && v.pair == (true, true)).then(|| x.clone())
            })
            .collect::<Option<Vec<_>>>()?;
        let recurse = leaf.arguments.is_some();
        let mut checks = vec![];
        let mut outcome = None;
        for (j, span) in leaf.operands[arity..].iter().enumerate() {
            let (v, rest) = seen.split_first()?;
            seen = rest;
            let [goal, index] = v.arguments.as_deref()? else {
                return None;
            };
            let actual = if recurse {
                let mut sub = Subst::new();
                for ((key, _), x) in reference.get(..arity)?.iter().zip(&args) {
                    sub.insert(key.clone(), x.clone());
                }
                goal.sub(&sub)
            } else {
                args.first()?.clone()
            };
            (&v.slots == reference && actual == *index && v.pair.0 == v.pair.1).then_some(())?;
            let [step] = v.parameters.as_slice() else {
                return None;
            };
            checks.push(step.clone());
            if !v.pair.0 {
                (j == 0 && failed == Some(*span) && seen.is_empty()).then_some(())?;
                outcome = Some(v);
                break;
            }
        }
        let actual = recurse.then_some(args);
        let value = if let Some(v) = outcome {
            v
        } else {
            let (v, rest) = seen.split_first()?;
            seen = rest;
            (&v.slots == reference && v.arguments == actual && v.pair == (true, true))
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
