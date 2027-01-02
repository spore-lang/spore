//! One source position per return-path inference. Keep the child
//! neutral when expanding the later lets, even if conversion could
//! unfold its recursive definition on a particular branch.
use super::spine::{Node, Scope};
use super::{
    Callee, Checker, Env, Form, Indexed, Operand, Parameter, T, Value, bind, compare, pi, scope,
    seq,
};
use sporec_parser::{Expr, Pattern, Span, Statement, Term};

#[derive(Clone)]
pub(in super::super) struct Continuation {
    pub(in super::super) inserted: Option<usize>,
    names: Vec<String>,
    lines: Vec<Operand>,
    pub(in super::super) sites: Vec<Site>,
}

#[derive(Clone)]
pub(in super::super) struct Site {
    pub(in super::super) span: Span,
    pub(in super::super) step: usize,
    pub(in super::super) path: Vec<usize>,
}

// The index is checked by the data projection. The remaining operands
// are visited from left to right, before the application itself.
fn sites(
    out: &mut Vec<Site>,
    step: usize,
    path: &mut Vec<usize>,
    e: &Expr,
    child: Span,
) -> Option<()> {
    if e.span != child
        && let Term::Apply(_, args) = &e.node
    {
        for (i, arg) in args.get(1..)?.iter().enumerate() {
            path.push(i);
            sites(out, step, path, arg, child)?;
            path.pop();
        }
    }
    out.push(Site {
        span: e.span,
        step,
        path: path.clone(),
    });
    Some(())
}

// Project the same ordered RHSs twice. The first one either binds
// the call directly or consumes it inside an application. In the
// latter case saved slot zero is reserved for the inserted child.
fn project<'e, E: Node>(
    scope: &Scope<'_>,
    goal: &E,
    names: &[&str],
    values: &[&'e E],
) -> Option<(&'e E, bool, Vec<Operand>)> {
    let (first, rest) = values.split_first()?;
    (rest.len() == names.len()).then_some(())?;
    let mut hole = None;
    let index = |x: &E| x == goal;
    let body = scope.expression(*first, &scope.fields, &|_| None, &index, &mut |e| {
        hole.replace(e).is_none().then_some(Operand::Saved(0))
    })?;
    let inserted = body != Operand::Saved(0);
    let mut lines = Vec::new();
    if inserted {
        lines.push(body);
    }
    for (j, t) in rest.iter().enumerate() {
        let earlier = |key: &str| {
            names[..=j]
                .iter()
                .position(|k| *k == key)
                .map(|i| i + usize::from(inserted))
        };
        lines.push(scope.expression(*t, &scope.fields, &earlier, &index, &mut |_| None)?);
    }
    Some((hole?, inserted, lines))
}

impl Continuation {
    pub(in super::super) fn read<'a>(
        source: &Indexed,
        goal: &Expr,
        statements: &'a [Statement],
        last: &'a Expr,
    ) -> Option<(&'a Expr, Self)> {
        let scope = source.scope();
        let mut names = Vec::new();
        let mut values = Vec::new();
        for s in statements {
            let Statement::Let {
                levels,
                pattern,
                annotation: None,
                initializer: Some(x),
            } = s
            else {
                return None;
            };
            let Pattern::Bind(n) = &pattern.node else {
                return None;
            };
            (levels.is_empty() && !names.contains(n)).then_some(())?;
            names.push(n.clone());
            values.push(x);
        }
        values.push(last);
        let keys: Vec<_> = names.iter().map(String::as_str).collect();
        let (child, inline, lines) = project(&scope, goal, &keys, &values)?;
        let mut steps = Vec::new();
        for (j, e) in values.iter().skip(usize::from(!inline)).enumerate() {
            sites(&mut steps, j, &mut Vec::new(), e, child.span)?;
        }
        let inserted = steps.iter().position(|s| s.span == child.span);
        (inline == inserted.is_some() && !lines.is_empty()).then_some(())?;
        Some((
            child,
            Self {
                inserted,
                names,
                lines,
                sites: steps,
            },
        ))
    }

    pub(super) fn code(&self) -> Option<String> {
        let (t, lets) = self.lines.split_last()?;
        Some(format!(
            " {} {}",
            seq(lets.iter().map(Operand::code))?,
            t.code()?
        ))
    }

    // Read the published Let nodes independently. No text lookup
    // can stand in for the resolved key of the child or a prior let.
    pub(in super::super) fn checked<'a>(&self, callee: Callee<'_>, body: &'a T) -> Option<&'a T> {
        let scope = scope(callee.fields, callee.functions);
        let mut keys = vec![];
        let mut tail = body;
        let mut values = vec![];
        for name in &self.names {
            let Form::Let(k, x, b) = &**tail.unblock() else {
                return None;
            };
            (k.split_once('#')?.1 == name).then_some(())?;
            keys.push(k.as_str());
            values.push(x);
            tail = b;
        }
        values.push(tail.unblock());
        let (child, inserted, lines) = project(&scope, callee.goal, &keys, &values)?;
        (inserted == self.inserted.is_some() && self.lines == lines).then_some(())?;
        Some(child)
    }

    fn position(&self, site: &Site) -> Option<(&Operand, Option<(usize, usize)>)> {
        let mut node = self.lines.get(site.step)?;
        let mut parent = None;
        for &i in &site.path {
            let Operand::Use(op, xs) = node else {
                return None;
            };
            parent = Some((*op, i));
            node = xs.get(i)?;
        }
        Some((node, parent))
    }
}

#[derive(Default)]
pub(in super::super) struct ReturnState {
    bound: Vec<(T, T, Operand)>,
    stack: Stack,
}

impl ReturnState {
    pub(in super::super) fn start(&mut self, c: &Checker, v: &Value, keep_prefix: bool) {
        if !keep_prefix {
            self.stack = Stack::default();
        }
        self.bound = vec![(
            c.resolve_levels(&v.term),
            c.resolve_levels(&v.ty),
            Operand::Saved(0),
        )];
    }

    pub(in super::super) fn observe(
        &mut self,
        callee: Callee<'_>,
        (c, env): (&Checker, &Env),
        post: &Continuation,
        j: usize,
        slots: &mut Vec<(&str, &T)>,
        (expected, v): (Option<&T>, &Value),
    ) -> Option<Parameter> {
        let site = post.sites.get(j)?;
        let (node, parent) = post.position(site)?;
        let offset = usize::from(post.inserted.is_some());
        let early = post.inserted.is_some_and(|at| j < at);
        if j == 0 && early {
            *self = Self::default();
        }
        let n = site.step + 1;
        (n == self.bound.len() + usize::from(early)).then_some(())?;
        // Check each saved binder against the RHS we actually saw.
        // An inserted child has no slot in the local environment.
        let lets = slots.split_off(slots.len().checked_sub(n - offset)?);
        let mut bound = Vec::with_capacity(n);
        if offset == 1 && !early {
            let (child, ty, operand) = self.bound.first()?;
            bound.push((child.clone(), ty, operand));
        }
        for (((key, ty), name), (rhs, declared, operand)) in lets
            .iter()
            .zip(&post.names)
            .zip(self.bound.iter().skip(offset))
        {
            let var = T::local(key);
            (key.split_once('#')?.1 == name
                && c.resolve_levels(ty) == *declared
                && env
                    .facts
                    .iter()
                    .any(|(x, t)| *x == var && c.resolve_levels(t) == *rhs))
            .then_some(())?;
            bound.push((var, declared, operand));
        }

        let goal = (n == post.lines.len()).then_some(callee.result);
        let (p, alias) = self.stack.check(
            callee,
            (c, env),
            (node, parent),
            goal,
            &bound,
            (expected, v),
        )?;
        if let Some(operand) = alias {
            self.bound
                .push((c.resolve_levels(&v.term), c.resolve_levels(&v.ty), operand));
        }
        Some(p)
    }
}

// Single continuations and branching blocks share the exact same
// postorder checker for dependent application spines.
#[derive(Default)]
pub(in super::super) struct Stack(Vec<T>);

impl Stack {
    pub(in super::super) fn check(
        &mut self,
        callee: Callee<'_>,
        (c, env): (&Checker, &Env),
        (node, parent): (&Operand, Option<(usize, usize)>),
        final_target: Option<&T>,
        bound: &[(T, &T, &Operand)],
        (expected, v): (Option<&T>, &Value),
    ) -> Option<(Parameter, Option<Operand>)> {
        // Synthesize independently, then instantiate the *parent's*
        // domain with the actual earlier siblings on the stack.
        let declared = match node {
            Operand::Arg(i) => {
                let arg = callee.fields.get(*i)?;
                (v.term == arg.term()).then_some(arg.ty.clone())?
            }
            Operand::Saved(i) => {
                (c.resolve_levels(&v.term) == bound.get(*i)?.0).then_some(())?;
                bound.get(*i)?.1.clone()
            }
            Operand::Use(i, ts) => {
                let (xs, out) = pi(&callee.functions.get(*i)?.ty)?;
                let Form::Call(f, args) = &*v.term else {
                    return None;
                };
                let siblings = self.0.split_off(self.0.len().checked_sub(ts.len())?);
                (*f == callee.functions.get(*i)?.term()
                    && args.first()? == callee.goal
                    && args
                        .get(1..)?
                        .iter()
                        .zip(&siblings)
                        .all(|(actual, inferred)| {
                            // After a failed size check, analyze() rechecks
                            // the SCC with a runtime requirement. The parent
                            // can now mark an already inferred argument for
                            // execution. Check the marker and use the full
                            // argument below when instantiating the result.
                            actual == inferred
                                || matches!(&**actual,
                            Form::Argument {value,execute:true,erased:false}
                            if value==inferred && c.necessary.get(&callee.source.owner)
                                .is_some_and(|flow| flow.is_runtime()))
                        })
                    && args.len() == siblings.len() + 1
                    && args.len() == xs.len())
                .then_some(())?;
                out.sub(&bind(xs, args))
            }
        };
        compare(c, env, &declared, &v.ty)?.then_some(())?;
        let target = match parent {
            Some((i, k)) => {
                let (ps, _) = pi(&callee.functions.get(i)?.ty)?;
                let mut prefix = vec![callee.goal.clone()];
                prefix.extend_from_slice(self.0.get(self.0.len().checked_sub(k)?..)?);
                let (earlier, next) = ps.split_at_checked(k + 1)?;
                Some(next.first()?.ty.sub(&bind(earlier, &prefix)))
            }
            None => {
                self.0.is_empty().then_some(())?;
                final_target.cloned()
            }
        };
        match (&target, expected) {
            (Some(ty), Some(goal)) if compare(c, env, ty, goal)? => {}
            (None, None) => {}
            _ => return None,
        }
        let values = bound
            .iter()
            .map(|(t, _, value)| (t.clone(), *value))
            .collect::<Vec<_>>();
        let (p, _) = callee.classified(c, env, v, expected.unwrap_or(&declared), &values)?;
        let alias = if parent.is_some() {
            self.0.push(v.term.clone());
            None
        } else if target.is_none() {
            let term = c.resolve_levels(&v.term);
            Some(callee.read_at(c, env, callee.goal, &term, &values)?)
        } else {
            None
        };
        Some((p, alias))
    }
}
