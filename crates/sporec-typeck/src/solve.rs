//! Local constraints. Only injective type constructors and patterns applied
//! to distinct fresh variables supply information in the reverse direction.
use super::*;

/// Solve each lower bound after collecting all arguments. In particular
/// p \\/ q may look ambiguous before another callback forces p to Runtime.
#[derive(Default)]
pub(super) struct Constraints {
    pub terms: Subst,
    bounds: Vec<(Purity, Purity, Span)>,
}
impl Constraints {
    pub fn solve_purity(&mut self) -> Result<()> {
        let mut lower = BTreeMap::<String, Purity>::new();
        let mut alternatives = vec![];
        for (formal, actual, span) in &self.bounds {
            let formal = formal
                .iter()
                .map(|x| x.solved(&self.terms))
                .collect::<Purity>();
            let vars: Vec<_> = formal
                .iter()
                .filter_map(|t| match &**t {
                    Meta(k) => Some(k.clone()),
                    _ => None,
                })
                .collect();
            if vars.is_empty() {
                continue;
            }
            for k in &vars {
                lower.entry(k.clone()).or_default();
            }
            for t in actual.iter() {
                let needed: Purity = [t.solved(&self.terms)].into_iter().collect();
                if needed.is_subset(&formal) {
                    continue;
                }
                if vars.len() == 1 {
                    lower.get_mut(&vars[0]).unwrap().merge(needed);
                } else {
                    alternatives.push((needed, vars.clone(), span));
                }
            }
        }
        for (needed, vars, span) in alternatives {
            let mut joint = Purity::default();
            for k in &vars {
                joint.merge(lower[k].clone());
            }
            if !needed.is_subset(&joint) {
                return Err(error(
                    *span,
                    "ambiguous_purity",
                    "multiple purity assignments are minimal",
                ));
            }
        }
        for (k, bound) in lower {
            self.terms.insert(k, bound.term());
        }
        Ok(())
    }
}

impl T {
    pub(super) fn open(&self) -> bool {
        self.any(&|t| matches!(t, Meta(_)))
    }
    pub(super) fn solved(&self, s: &Subst) -> T {
        if s.is_empty() {
            return self.clone();
        }
        let mut t = self.clone();
        for _ in 0..=s.len() {
            if !t.open() {
                break;
            }
            let next = t.sub(s);
            if t == next {
                break;
            }
            t = next;
        }
        t
    }
}

impl Checker {
    pub(super) fn unknown(&mut self, n: &str) -> T {
        T::unknown(&self.key(n))
    }

    pub(super) fn check_premises(
        &mut self,
        env: &Env,
        header: &Header,
        inherited: usize,
        values: &[T],
        levels: &Subst,
        application: &Expr,
    ) -> Result<()> {
        let span = application.span;
        let (_, written) = data::split_args(application);
        let hole = |x: &Expr| matches!(x.node, Term::Hole(false));
        if header.env.premises.is_empty()
            && written.len() + inherited == values.len()
            && !written.iter().any(hole)
        {
            return Ok(());
        }
        let mut sub = levels.clone();
        sub.extend(bind(&header.generics, values));
        // The family prefix was checked in its own level instance. Only
        // arguments introduced by this branch can be inferred here.
        for (i, (p, actual)) in header
            .generics
            .iter()
            .zip(values)
            .skip(inherited)
            .enumerate()
        {
            if actual.open() {
                continue;
            }
            if written.get(i).is_none_or(hole) {
                let expected = self.resolve_levels(&p.ty).sub(&sub);
                if p.upper {
                    self.require_bound(env, actual, &expected, span)?;
                } else {
                    self.inferred_input(env, actual, &expected, span)?;
                }
            }
            let Some(premises) = header.env.premises.get(&p.key) else {
                continue;
            };
            for (_, bound) in &premises.bounds {
                self.require_bound(env, actual, &self.resolve_levels(bound).sub(&sub), span)?;
            }
            if let Some(kind) = &premises.universe {
                let Universe(level) = &*self.resolve_levels(kind).sub(&sub) else {
                    unreachable!()
                };
                self.equate_levels(&self.height(env, actual), level, span)?;
            }
        }
        Ok(())
    }

    pub(super) fn static_args(
        &mut self,
        env: &Env,
        slots: &[Slot],
        args: &[Expr],
        span: Span,
        explicit: bool,
    ) -> Result<Vec<T>> {
        if (explicit || !args.is_empty()) && args.len() != slots.len() {
            return Err(error(
                span,
                "generic_arity",
                format!(
                    "expected {} implicit arguments, got {}",
                    slots.len(),
                    args.len()
                ),
            ));
        }
        let mut values = vec![];
        let mut sub = Subst::new();
        let mut solutions = Subst::new();
        for (i, p) in slots.iter().enumerate() {
            let expected = p.ty.sub(&sub).solved(&solutions);
            let value = match args.get(i) {
                Some(arg) if !matches!(&arg.node, Term::Hole(false)) => {
                    if expected.is("Purity") {
                        self.purity_atom(env, arg)?
                    } else if p.upper {
                        let ty = self.type_term(env, arg)?;
                        if !self.compatible(env, &ty, &expected) {
                            return Err(self.problem(arg, &expected, &ty));
                        }
                        ty
                    } else {
                        let mut v = self.infer(
                            &env.logic(),
                            arg,
                            if expected.open() {
                                None
                            } else {
                                Some(&expected)
                            },
                        )?;
                        if expected.open() {
                            self.constrain(env, &expected, &v.ty, &mut solutions, arg.span)?;
                            v = self.expect(env, v, &expected.solved(&solutions), arg)?;
                        }
                        v.flow.pure(arg.span)?;
                        v.term
                    }
                }
                _ => self.unknown(core::name(&p.key)),
            };
            sub.insert(p.key.clone(), value.clone());
            values.push(value);
        }
        Ok(values.into_iter().map(|v| v.solved(&solutions)).collect())
    }

    pub(super) fn specialize(
        &mut self,
        env: &Env,
        v: Value,
        args: &[Expr],
        want: Option<&T>,
        span: Span,
    ) -> Result<Value> {
        let head = self.reduce(env, &v.ty);
        let Forall(slots, body) = &*head else {
            return Err(error(
                span,
                "generic_arity",
                format!("{} has no implicit arguments", v.ty),
            ));
        };
        let inputs = self.static_args(env, slots, args, span, true)?;
        let ty = body.sub(&bind(slots, &inputs));
        let mut sub = Subst::new();
        if let Some(want) = want {
            self.constrain(env, &ty, want, &mut sub, span)?;
        }
        let inputs: Vec<_> = inputs.into_iter().map(|x| x.solved(&sub)).collect();
        let resolved = bind(slots, &inputs);
        for ((p, value), arg) in slots.iter().zip(&inputs).zip(args) {
            if !p.upper && matches!(&arg.node, Term::Hole(false)) && !value.open() {
                self.inferred_input(env, value, &p.ty.sub(&resolved), span)?;
            }
        }
        let term = self.instantiate(env, &v.term, slots, inputs, span)?;
        Ok(Value::new(term.solved(&sub), ty.solved(&sub)).with(v.flow))
    }

    pub(super) fn constrain(
        &self,
        env: &Env,
        pattern: &T,
        actual: &T,
        solution: &mut Subst,
        span: Span,
    ) -> Result<()> {
        let mut constraints = Constraints {
            terms: std::mem::take(solution),
            bounds: vec![],
        };
        self.collect_constraint(env, pattern, actual, &mut constraints, span)?;
        constraints.solve_purity()?;
        *solution = constraints.terms;
        Ok(())
    }
    pub(super) fn collect_constraint(
        &self,
        env: &Env,
        pattern: &T,
        actual: &T,
        solution: &mut Constraints,
        span: Span,
    ) -> Result<()> {
        if !pattern.open() || pattern == actual {
            return Ok(());
        }
        if let Meta(k) = &**pattern {
            if actual.contains(k) {
                return Err(error(span, "cyclic_inference", "cyclic implicit argument"));
            }
            if let Some(old) = solution.terms.get(k) {
                if !self.equal(env, old, actual) && !self.compatible(env, actual, old) {
                    return Err(error(
                        span,
                        "ambiguous_argument",
                        format!(
                            "incompatible solutions for {} ({old} and {actual})",
                            core::name(k)
                        ),
                    ));
                }
            } else {
                solution.terms.insert(k.clone(), actual.clone());
            }
            return Ok(());
        }
        // Keep the outer pattern intact until callbacks have all supplied
        // their lower bounds. Substituting a set here would freeze it early.
        let left = self.reduce(env, pattern);
        let right = self.reduce(env, actual);
        let recur = |a: &T, b: &T, s: &mut Constraints| self.collect_constraint(env, a, b, s, span);
        match (&*left, &*right) {
            (Meta(_), _) => recur(&left, &right, solution)?,
            (Nominal(a, xs), Nominal(b, ys)) if a == b => {
                for (x, y) in xs.iter().zip(ys) {
                    recur(x, y, solution)?;
                }
            }
            (Nominal(..), Nominal(..)) => {
                if let Some(base) = self
                    .parents(&right)
                    .iter()
                    .find(|p| p.head() == left.head())
                {
                    recur(&left, base, solution)?;
                }
            }
            (
                Pi(xs, _, _) | Forall(xs, _) | Sigma(xs),
                Pi(ys, _, _) | Forall(ys, _) | Sigma(ys),
            ) if xs.len() == ys.len() => {
                let mut scope = env.clone();
                let mut rename = Subst::new();
                for (x, y) in xs.iter().zip(ys) {
                    recur(&x.ty, &y.ty.sub(&rename), solution)?;
                    if y.key != "_" {
                        rename.insert(y.key.clone(), x.term());
                    }
                    scope.insert(&x.key, x);
                }
                if let (Pi(_, e, a), Pi(_, f, b)) = (&*left, &*right) {
                    solution.bounds.push((e.clone(), f.sub(&rename), span));
                    self.collect_constraint(&scope, a, &b.sub(&rename), solution, span)?;
                } else if let (Forall(_, a), Forall(_, b)) = (&*left, &*right) {
                    self.collect_constraint(&scope, a, &b.sub(&rename), solution, span)?;
                }
            }
            (Call(f, inputs) | Instantiate(f, inputs), _) if matches!(&**f, Meta(_)) => {
                let mut seen = BTreeSet::new();
                let mut vars = vec![];
                for x in inputs {
                    let Local(key) = &**x else { return Ok(()) };
                    if !seen.insert(key.clone()) {
                        return Ok(());
                    }
                    let Some(v) = env.locals.values().find(|v| v.term == *x) else {
                        return Ok(());
                    };
                    vars.push(Slot::new(key, v.ty.clone()));
                }
                recur(f, &right.lambda(&vars), solution)?;
            }
            (Record(t, _), Natural(_)) if t.is("builtin.Nat.Succ") => {
                if let Some(spine) = normalize::nat_spine(&right)
                    && let (Record(_, fs), Record(u, gs)) = (&*left, &*spine)
                    && t.head() == u.head()
                {
                    recur(&fs[0].1, &gs[0].1, solution)?;
                }
            }
            (Record(t, fs), Record(u, gs)) if t.head() == u.head() => {
                recur(t, u, solution)?;
                for (n, x) in fs.iter().filter(|(k, _)| !core::is_index(k)) {
                    if let Some((_, y)) = gs.iter().find(|(m, _)| m == n) {
                        recur(x, y, solution)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl Checker {
    /// An inferred operand has no source node at which to run checking
    /// mode. Recover its classifier (including the codomain of a family)
    /// and discharge the same level equations as for an explicit argument.
    pub(super) fn inferred_input(
        &mut self,
        env: &Env,
        term: &T,
        expected: &T,
        span: Span,
    ) -> Result<()> {
        let expected = self.reduce(env, expected);
        if expected.is("Purity") || expected.open() {
            return Ok(());
        }
        if let Lambda(ps, body) = &**term
            && let Pi(xs, _, r) | Forall(xs, r) = &*expected
            && xs.len() == ps.len()
        {
            let mut under = env.clone();
            let mut names = Subst::new();
            for (x, p) in xs.iter().zip(ps) {
                self.unify_levels(&under, &p.ty, &x.ty.sub(&names), span)?;
                if x.key != "_" {
                    names.insert(x.key.clone(), p.term());
                }
                under.insert(&p.key, p);
            }
            return self.inferred_input(&under, body, &r.sub(&names), span);
        }
        if let Some(actual) = self.neutral_type(env, term) {
            self.unify_levels(env, &actual, &expected, span)?;
            if !self.compatible(env, &actual, &expected) {
                return Err(error(
                    span,
                    "type_mismatch",
                    format!("inferred {term} has type {actual}, expected {expected}"),
                ));
            }
        } else if let Universe(h) = &*expected {
            self.equate_levels(&self.height(env, term), h, span)?;
        }
        Ok(())
    }
}
