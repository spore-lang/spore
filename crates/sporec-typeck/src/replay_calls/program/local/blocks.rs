//! Follow the same pre-expect stream for every block, in lexical
//! order. Both rows are checked. A row receives only its own binders,
//! although previous observations remain available for diagnostics.
use super::super::{
    Leaf, compare,
    indexed::{
        Actuals, Indexed, Operand, Stack, Transfer,
        block::{Block, Line, Split},
    },
};
use super::{Trace, Visit, context, operands};
use crate::{Checker, Env, Value, core::T};
use sporec_parser::{Expr, Module, Span, Term};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
struct Local {
    name: String,
    origin: usize,
    kind: Binding,
}

#[derive(Clone)]
enum Binding {
    Sum,
    Inline(Operand),
    Let,
    Child(Operand),
    Payload(Operand),
}

#[derive(Clone, Default)]
struct Scope {
    locals: Vec<Local>,
    sums: Vec<usize>,
    payloads: usize,
    path: Vec<usize>,
}

enum RowEnd {
    First,
    Second(usize, Box<Expr>),
}

enum Phase {
    Input(Rc<Transfer>, operands::Input, usize),
    Call(Rc<Transfer>, bool),
    Forward(usize),
    Join(usize, usize),
    Expr {
        value: Operand,
        parent: Option<(usize, usize)>,
        final_value: bool,
        path: Vec<usize>,
        inserted: Option<Rc<Transfer>>,
        end: Option<RowEnd>,
    },
    Subject(usize),
    Constructor(bool),
}

struct Step {
    span: Span,
    scope: Scope,
    phase: Phase,
}

impl Scope {
    fn step(&self, steps: &mut Vec<Step>, span: Span, phase: Phase) -> usize {
        let index = steps.len();
        steps.push(Step {
            span,
            scope: self.clone(),
            phase,
        });
        index
    }

    fn line(&mut self, steps: &mut Vec<Step>, line: &Line, result: bool) -> Option<usize> {
        let first = steps.len();
        let root = self.expr(
            steps,
            line,
            (&line.expr, &line.value),
            None,
            result,
            &mut vec![],
        )?;
        // Input failures belong to the individual request. Later
        // expression failures point at the line after all its requests.
        for step in &mut steps[first..] {
            if matches!(step.phase, Phase::Expr { .. }) {
                step.scope.path.clone_from(&self.path);
            }
        }
        Some(root)
    }

    fn expr(
        &mut self,
        steps: &mut Vec<Step>,
        line: &Line,
        (expr, value): (&Expr, &Operand),
        parent: Option<(usize, usize)>,
        final_value: bool,
        path: &mut Vec<usize>,
    ) -> Option<usize> {
        let mut inserted = None;
        if let Operand::Use(i, args) = value {
            let Term::Apply(_, xs) = &expr.node else {
                return None;
            };
            (xs.len() == args.len() + 1).then_some(())?;
            for (j, (x, v)) in xs[1..].iter().zip(args).enumerate() {
                path.push(j);
                self.expr(steps, line, (x, v), Some((*i, j)), false, path)?;
                path.pop();
            }
        } else if let Operand::Saved(i) = value
            && let Some((_, request)) = line.embedded.iter().find(|(j, _)| j == i)
        {
            (request.span == expr.span).then_some(())?;
            inserted = Some(self.inputs(request, steps));
            self.bind_value("", steps.len(), Binding::Inline);
            self.path.push(0);
        }
        Some(self.step(
            steps,
            expr.span,
            Phase::Expr {
                value: value.clone(),
                parent,
                final_value,
                path: path.clone(),
                inserted,
                end: None,
            },
        ))
    }

    fn inputs(
        &self,
        request: &super::super::indexed::block::Request,
        steps: &mut Vec<Step>,
    ) -> Rc<Transfer> {
        let transfer = Rc::new(request.transfer.clone());
        for (span, input) in operands::inputs(&request.hidden, &request.inputs) {
            self.step(
                steps,
                span,
                Phase::Input(transfer.clone(), input, request.data.len()),
            );
        }
        transfer
    }

    fn bind(&mut self, name: &str, origin: usize, kind: Binding) {
        self.locals.push(Local {
            name: name.into(),
            origin,
            kind,
        });
    }

    fn bind_value(&mut self, name: &str, origin: usize, kind: fn(Operand) -> Binding) {
        self.bind(name, origin, kind(Operand::Saved(self.payloads)));
        self.payloads += 1;
    }

    fn row_scopes<B>(&self, branch: &Split<B>, steps: &mut Vec<Step>) -> Option<[Self; 2]> {
        let at = *self.sums.get(branch.index)?;
        let earlier = *self.sums.get(branch.opened_as)?;
        if let Some(span) = branch.subject {
            self.step(steps, span, Phase::Subject(at));
        }
        Some(std::array::from_fn(|j| {
            let mut child = self.clone();
            if let Some(name) = &branch.rows[j].binder {
                // Equal syntactic calls still have distinct origins.
                // The live checker must confirm the payload equation.
                if let Some(slot) = self.locals.iter().find_map(|l| match &l.kind {
                    Binding::Payload(slot) if l.origin == earlier => Some(slot),
                    _ => None,
                }) {
                    child.bind(name, at, Binding::Payload(slot.clone()));
                } else {
                    child.bind_value(name, at, Binding::Payload);
                }
            }
            child.path.push(j);
            child
        }))
    }

    fn scan(mut self, block: &Block, optional: bool, steps: &mut Vec<Step>) -> Option<()> {
        match block {
            Block::Give(line, outer) => {
                self.line(steps, line, true)?;
                if let Some(span) = outer {
                    self.step(steps, *span, Phase::Constructor(true));
                }
            }
            Block::Nothing(span) => {
                self.step(steps, *span, Phase::Constructor(false));
            }
            Block::Define(name, line, tail) => {
                let at = self.line(steps, line, false)?;
                self.bind(name, at, Binding::Let);
                self.path.push(0);
                self.scan(tail, optional, steps)?;
            }
            Block::Ask(name, request, tail) => {
                let transfer = self.inputs(request, steps);
                let directly = matches!(tail.as_ref(), Block::GiveSum(_, None));
                let at = self.step(steps, request.span, Phase::Call(transfer, directly));
                if directly {
                    steps[at].scope.path.push(0);
                }
                if optional {
                    self.sums.push(at);
                    if let Some(name) = name {
                        self.bind(name, at, Binding::Sum);
                    }
                } else {
                    if let Some(i) = request.previous {
                        let Binding::Child(slot) = &self.locals.get(i)?.kind else {
                            return None;
                        };
                        self.bind(name.as_ref()?, at, Binding::Child(slot.clone()));
                    } else {
                        self.bind_value(name.as_ref()?, at, Binding::Child);
                    }
                }
                self.path.push(0);
                self.scan(tail, optional, steps)?;
            }
            Block::GiveSum(j, span) => {
                if let Some(site) = span {
                    self.step(steps, *site, Phase::Forward(*self.sums.get(*j)?));
                }
            }
            Block::Inspect(branch) => {
                for (child, row) in self
                    .row_scopes(branch, steps)?
                    .into_iter()
                    .zip(&branch.rows)
                {
                    child.scan(&row.body, optional, steps)?;
                }
            }
            Block::BindMatch(name, branch, tail) => {
                let [mut l, mut r] = self.row_scopes(branch, steps)?;
                let left = l.line(steps, &branch.rows[0].body, false)?;
                let right = r.line(steps, &branch.rows[1].body, false)?;
                for (index, order) in [
                    (left, RowEnd::First),
                    (
                        right,
                        RowEnd::Second(left, Box::new(branch.rows[1].body.expr.clone())),
                    ),
                ] {
                    let Phase::Expr { end, .. } = &mut steps[index].phase else {
                        return None;
                    };
                    *end = Some(order);
                }
                let at = self.step(steps, branch.span, Phase::Join(left, right));
                self.bind_value(name, at, Binding::Child);
                self.path.push(2);
                self.scan(tail, optional, steps)?;
            }
        }
        Some(())
    }
}

struct Observed {
    rhs: T,
    ty: T,
    alias: Option<Operand>,
}

#[derive(Default)]
struct State {
    // branches() joins inferred row types in the environment
    // of the subject, outside either row's pattern assumptions.
    subject: Option<Env>,
    prior: Actuals,
    stack: Stack,
    seen: Vec<Observed>,
}

impl State {
    fn visit(
        &mut self,
        source: &Indexed,
        i: usize,
        step: &Step,
        (c, env): (&Checker, &Env),
        (target, v): (Option<&T>, &Value),
    ) -> Option<Visit> {
        let callee = source.header(c)?;
        let mut slots = operands::data_scope(env, callee)?;
        // The lambda body adds its own parameters after the block's
        // bindings. The shared input checker consumes that scope first.
        let input = if let Phase::Input(t, k, _) = &step.phase {
            Some(k.read(
                callee,
                (c, env),
                Some(t),
                &mut self.prior,
                &mut slots,
                (target?, v),
            )?)
        } else {
            None
        };
        let visible = step
            .scope
            .locals
            .iter()
            .filter(|b| !matches!(b.kind, Binding::Inline(_)))
            .count();
        let locals = slots.split_off(slots.len().checked_sub(visible)?);
        let mut iter = locals.iter();
        let mut bound = vec![];
        for binding in &step.scope.locals {
            if let Binding::Inline(neutral) = &binding.kind {
                let (rhs, ty) = if binding.origin == i {
                    (c.resolve_levels(&v.term), &v.ty)
                } else {
                    let x = self.seen.get(binding.origin)?;
                    (x.rhs.clone(), &x.ty)
                };
                bound.push((rhs, ty, neutral));
                continue;
            }
            let (key, ty) = iter.next()?;
            let earlier = self.seen.get(binding.origin)?;
            let var = T::local(key);
            (key.split_once('#')?.1 == binding.name).then_some(())?;
            if let Binding::Payload(neutral) = &binding.kind {
                compare(c, env, ty, source.payload(&earlier.ty)?)?.then_some(())?;
                if let Some((previous, _, _)) = bound.iter().find(|(_, _, u)| *u == neutral) {
                    compare(c, env, &var, previous)?.then_some(())?;
                }
                bound.push((var, *ty, neutral));
                continue;
            }
            (c.resolve_levels(ty) == earlier.ty
                && env
                    .facts
                    .iter()
                    .any(|(x, t)| *x == var && c.resolve_levels(t) == earlier.rhs))
            .then_some(())?;
            match &binding.kind {
                Binding::Let => bound.push((var, *ty, earlier.alias.as_ref()?)),
                Binding::Child(neutral) => {
                    if let Some((previous, _, _)) = bound.iter().find(|(_, _, u)| *u == neutral) {
                        compare(c, env, &var, previous)?.then_some(())?;
                    }
                    bound.push((var, *ty, neutral));
                }
                Binding::Sum => (),
                Binding::Payload(_) | Binding::Inline(_) => return None,
            }
        }
        let mut alias = None;
        let (arguments, equal, parameter) = match &step.phase {
            Phase::Input(..) => input?,
            Phase::Call(t, directly) => {
                (target.is_some() == *directly).then_some(())?;
                let (_, param) = callee.result(c, env, Some(t), &self.prior, target, v)?;
                (None, param.equal, Some(param))
            }
            Phase::Expr {
                value,
                parent,
                final_value,
                inserted,
                end,
                ..
            } => {
                if let Some(t) = inserted {
                    callee
                        .result(c, env, Some(t), &self.prior, None, v)?
                        .1
                        .equal
                        .then_some(())?;
                }
                let goal = if *final_value {
                    Some(callee.output()?)
                } else {
                    None
                };
                let (mut p, rhs) = self.stack.check(
                    callee,
                    (c, env),
                    (value, *parent),
                    goal,
                    &bound,
                    (target, v),
                )?;
                let mut escapes = false;
                if let Some(row) = end {
                    let outer = self.subject.as_ref()?;
                    target.is_none().then_some(())?;
                    // A payload may be convertible to an outer value while
                    // its local name is still forbidden in this result.
                    escapes = match c.branch_scope(outer, env, v, None, step.span) {
                        Ok(()) => false,
                        Err(e) if e.code == "escaping_index" && e.span == step.span => true,
                        Err(_) => return None,
                    };
                    if !escapes && let RowEnd::Second(left, expr) = row {
                        let ty = &self.seen.get(*left)?.ty;
                        let keys = bound
                            .iter()
                            .map(|(t, _, u)| (t.clone(), *u))
                            .collect::<Vec<_>>();
                        p = callee.classified(c, outer, v, ty, &keys)?.0;
                        // The supported result families are rigid. Widening
                        // to a common parent is not an equality certificate.
                        match c.join_branches(outer, ty, &v.ty, expr) {
                            Ok(joined)
                                if p.equal && joined == *ty && c.compatible(outer, ty, &v.ty) => {}
                            Err(e)
                                if !p.equal && e.code == "type_mismatch" && e.span == step.span => {
                            }
                            _ => return None,
                        }
                    }
                }
                alias = rhs;
                (None, p.equal && !escapes, Some(p))
            }
            Phase::Join(left, right) => {
                target.is_none().then_some(())?;
                let ty = &self.seen.get(*left)?.ty;
                compare(c, env, ty, &self.seen.get(*right)?.ty)?.then_some(())?;
                let keys = bound
                    .iter()
                    .map(|(t, _, u)| (t.clone(), *u))
                    .collect::<Vec<_>>();
                let p = callee.classified(c, env, v, ty, &keys)?.0;
                p.equal.then_some(())?;
                (None, true, Some(p))
            }
            Phase::Subject(origin) | Phase::Forward(origin) => {
                let index = step
                    .scope
                    .locals
                    .iter()
                    .position(|l| l.origin == *origin && matches!(l.kind, Binding::Sum))?;
                let (key, ty) = locals.get(index)?;
                (v.term == T::local(key) && compare(c, env, ty, &v.ty)?).then_some(())?;
                if matches!(step.phase, Phase::Forward(_)) {
                    let p = callee.forward(c, env, v, target?)?;
                    (None, p.equal, Some(p))
                } else {
                    target.is_none().then_some(())?;
                    (None, true, None)
                }
            }
            Phase::Constructor(some) => {
                callee.constructor(c, env, target?, v, *some)?;
                (None, true, None)
            }
        };
        if matches!(step.phase, Phase::Subject(_) | Phase::Call(_, false)) && source.sum.is_some() {
            self.subject = Some(env.clone());
        }
        let mut visit = context(c, slots, arguments, (equal, equal))?;
        visit.parameters.extend(parameter);
        self.seen.truncate(i);
        self.seen.push(Observed {
            rhs: c.resolve_levels(&v.term),
            ty: c.resolve_levels(&v.ty),
            alias,
        });
        Some(visit)
    }
}

fn plan(leaves: &[Leaf], source: &Indexed) -> Option<(Vec<Step>, Vec<usize>)> {
    let mut steps = vec![];
    let mut ends = vec![];
    for leaf in leaves {
        Scope::default().scan(leaf.block.as_ref()?, source.sum.is_some(), &mut steps)?;
        ends.push(steps.len());
    }
    Some((steps, ends))
}

pub(super) fn observe(
    module: &Module,
    leaves: &[Leaf],
    source: Indexed,
) -> (crate::Result<Checker>, Trace) {
    let planned = plan(leaves, &source);
    let invalid = planned.is_none();
    let (steps, ends) = planned.unwrap_or_default();
    let state = RefCell::new(State::default());
    let (checked, flat) = Trace::inferences(
        module,
        steps.iter().map(|s| s.span).collect(),
        true,
        move |i, c, env, t, v| {
            state
                .borrow_mut()
                .visit(&source, i, steps.get(i)?, (c, env), (t, v))
        },
    );
    // Termination runs after every expression has been checked.
    // A declaration-level rejection must still have the full stream.
    let failed = checked
        .as_ref()
        .err()
        .filter(|e| e.code != "purity_mismatch")
        .map(|e| e.span);
    let prefix = (|| {
        let failed = match failed {
            Some(span) => Some(flat.sites.iter().position(|s| *s == span)?),
            None => None,
        };
        let seen = flat.validate(failed)?;
        let mut start = 0;
        let mut prefix = vec![];
        for end in ends {
            let group = seen.get(start..end.min(seen.len()))?;
            let slots = &group.first()?.slots;
            group.iter().all(|v| &v.slots == slots).then_some(())?;
            let arguments = group
                .iter()
                .flat_map(|v| v.arguments.iter().flatten().cloned())
                .collect();
            let parameters = group
                .iter()
                .flat_map(|v| v.parameters.iter().cloned())
                .collect();
            prefix.push(Visit {
                slots: slots.clone(),
                arguments: Some(arguments),
                parameters,
                pair: group.last()?.pair,
            });
            if end >= seen.len() {
                break;
            }
            start = end;
        }
        Some(prefix)
    })();
    (
        checked,
        Trace {
            sites: leaves.iter().map(|l| l.span).collect(),
            invalid: invalid || prefix.is_none(),
            prefix: prefix.unwrap_or_default(),
        },
    )
}

// The boolean distinguishes a failed value synthesis/conversion
// from checks of implicit families and callback types. The latter
// do not contribute a spurious last field to the expression log.
pub(super) fn position(
    leaf: &Leaf,
    source: &Indexed,
    span: Span,
    escaping: bool,
) -> Option<(String, bool)> {
    use operands::Input;
    let (steps, _) = plan(std::slice::from_ref(leaf), source)?;
    let step = steps.iter().find(|x| x.span == span)?;
    let indices = |xs: &[usize]| super::seq(xs.iter().map(|i| Some(i.to_string())));
    let path = indices(&step.scope.path)?;
    if escaping {
        return matches!(step.phase, Phase::Expr { end: Some(_), .. })
            .then(|| (format!("{path} , Branch.escaping"), false));
    }
    let (at, field) = match &step.phase {
        Phase::Forward(_) | Phase::Call(_, true) => ("O.post-at 0 []".into(), true),
        Phase::Expr { path, .. } => (format!("O.post-at 0 {}", indices(path)?), true),
        Phase::Input(_, Input::Implicit(j), _) => (format!("O.family-at {j}"), false),
        Phase::Input(_, Input::Argument(j) | Input::Body(j), data) => {
            let i = j.checked_sub(*data)?;
            (format!("O.operand-at {i}"), i < source.count())
        }
        _ => return None,
    };
    Some((format!("{path} , Branch.conversion ({at})"), field))
}
