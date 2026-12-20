//! A hole requests a decision already described by its expected type.
//! Search never inverts a function, ranges over records in the context, or
//! establishes an arithmetic implication.
use super::*;

type Proofs = Vec<(T, T)>;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Type(T),
    Test(Pat, T),
}

impl Checker {
    // Only split subtrees already present in the decision. A suffix which
    // consumes a locally opened pattern is not an independent proposition.
    // Keep the prefix which binds its names together with that test.
    fn decisions(&self, env: &Env, t: &T) -> Option<Vec<T>> {
        let mut stack = vec![Part::Type(t.clone())];
        let mut seen = BTreeSet::new();
        let mut atoms = vec![];
        while let Some(part) = stack.pop() {
            if !seen.insert(part.clone()) {
                continue;
            }
            let (pat, x) = match part {
                Part::Type(ty) => {
                    let ty = self.reduce(env, &ty);
                    if ty.is("builtin.Unit") {
                        continue;
                    }
                    match &*ty {
                        Predicate(tests) => {
                            let mut bound = vec![];
                            let mut independent = vec![];
                            for (i, (p, t)) in tests.iter().enumerate() {
                                if bound.iter().any(|k: &String| t.free(k)) {
                                    atoms.push(Predicate(tests[..=i].to_vec()).into());
                                } else {
                                    independent.push(Part::Test(p.clone(), t.clone()));
                                }
                                p.binders(&mut bound);
                            }
                            stack.extend(independent.into_iter().rev());
                            continue;
                        }
                        Match(x, arms)
                            if arms.len() == 2
                                && arms.iter().all(|a| a.guards.is_empty())
                                && self.whnf(&arms[1].body).is("builtin.Empty") =>
                        {
                            let Arm {
                                pattern: p, body, ..
                            } = &arms[0];
                            let mut bound = vec![];
                            p.binders(&mut bound);
                            if bound.iter().any(|k| body.free(k)) {
                                atoms.push(ty.clone());
                            } else {
                                stack.push(Part::Type(body.clone()));
                            }
                            (p.clone(), self.reduce(env, x))
                        }
                        _ => return None,
                    }
                }
                Part::Test(p, t) => (p, self.reduce(env, &t)),
            };
            if pat == Pat::Bool(true)
                && let Match(subject, arms) = &*x
                && arms.len() == 2
                && arms.iter().all(|a| a.guards.is_empty())
                && matches!(&*self.whnf(&arms[1].body), Bool(false))
            {
                let Arm {
                    pattern: p, body, ..
                } = &arms[0];
                let mut bound = vec![];
                p.binders(&mut bound);
                if !bound.iter().any(|k| body.free(k)) {
                    stack.push(Part::Test(Pat::Bool(true), body.clone()));
                    stack.push(Part::Test(p.clone(), subject.clone()));
                    continue;
                }
            }
            let atom = T::from(Predicate(vec![(pat, x)]));
            if !self.reduce(env, &atom).is("builtin.Unit") {
                atoms.push(atom);
            }
        }
        Some(atoms)
    }

    fn refuted(&self, env: &Env, t: &T) -> Option<T> {
        let ty = self.reduce(env, t);
        let Pi(xs, e, b) = &*ty else { return None };
        if xs.len() != 1 || !e.is_pure() || !self.reduce(env, b).is("builtin.Empty") {
            return None;
        }
        let domain = self.reduce(env, &xs[0].ty);
        (domain.is("builtin.Empty") || self.decisions(env, &domain).is_some()).then_some(domain)
    }

    // Compare decisions for proof conversion only. In particular, keep the
    // source test even in a branch where its domain reduces to Empty.
    fn decision_key(&self, ty: &T) -> Option<(T, bool)> {
        let ty = self.whnf(ty);
        let (domain, mut negative) = match &*ty {
            Pi(xs, purity, result) => {
                let [p] = xs.as_slice() else { return None };
                if p.erased || !purity.is_pure() || !self.whnf(result).is("builtin.Empty") {
                    return None;
                }
                (self.whnf(&p.ty), true)
            }
            _ => (ty, false),
        };
        let Predicate(tests) = &*domain else {
            return None;
        };
        let mut tests = tests.clone();
        while let [(Pat::Bool(true), test)] = tests.as_slice()
            && let Some(group) = self.negated_tests(test)
        {
            // A definition may still be awaiting its termination check.
            // Only peel further negations already present in this test.
            let nested = matches!(group.as_slice(), [(Pat::Bool(true), inner)]
                if inner != test && test.any(&|t| t == &**inner));
            tests = group;
            negative = !negative;
            if !nested {
                break;
            }
        }
        for (pat, test) in &mut tests {
            if *pat == Pat::Bool(true)
                && let Call(f, args) = &**test
                && self.direct_name(f) == Some("builtin.Int.same")
                && self.world.defs["builtin.Int.same"].trusted
                && let [n, literal] = args.as_slice()
                && let Integer(k) = &*self.whnf(literal)
            {
                *pat = Pat::Integer(k.clone());
                *test = n.clone();
            }
        }
        Some((Predicate(tests).into(), negative))
    }

    fn negated_tests(&self, test: &T) -> Option<Vec<(Pat, T)>> {
        let tree = self.whnf(test);
        if let Call(f, args) = &*tree
            && self.direct_name(f) == Some("builtin.Int.is_nonzero")
            && self.world.defs["builtin.Int.is_nonzero"].trusted
            && let [n] = args.as_slice()
        {
            return Some(vec![(Pat::Integer(0.into()), n.clone())]);
        }
        let mut node = &tree;
        let mut group = vec![];
        while let Match(subject, arms) = &**node {
            let [yes, no] = arms.as_slice() else {
                return None;
            };
            if !yes.guards.is_empty()
                || !no.guards.is_empty()
                || no.pattern != Pat::Any
                || !matches!(&*self.whnf(&no.body), Bool(true))
            {
                return None;
            }
            group.push((yes.pattern.clone(), subject.clone()));
            node = &yes.body;
        }
        (!group.is_empty() && matches!(&*self.whnf(node), Bool(false))).then_some(group)
    }

    fn converted_proof(
        &self,
        env: &Env,
        goal: &T,
        source: &Proofs,
        span: Span,
    ) -> Result<Option<T>> {
        let Some((key, negative)) = self.decision_key(goal) else {
            return Ok(None);
        };
        let mut matches = vec![];
        for (ty, term) in source {
            if let Some((other, sign)) = self.decision_key(ty)
                && sign == negative
            {
                matches.push((other, term.clone()));
            }
        }
        let Some(term) = self.unique_proof(env, &key, &matches, span)? else {
            return Ok(None);
        };
        // A refutation consumes its argument. Both premises must remain
        // visible to the safety check even if the result is erased.
        Ok(Some(if let Pi(xs, _, _) = &**goal {
            let input = Slot::new("#contradiction", xs[0].ty.clone());
            T::from(Impossible(vec![term, input.term()])).lambda(&[input])
        } else {
            Witness(vec![term]).into()
        }))
    }

    fn unique_proof(
        &self,
        env: &Env,
        goal: &T,
        source: &[(T, T)],
        span: Span,
    ) -> Result<Option<T>> {
        let mut result = None;
        for (ty, term) in source {
            if !self.equal(env, goal, ty) {
                continue;
            }
            if let Some(prior) = &result
                && !self.equal(env, prior, term)
            {
                return Err(error(
                    span,
                    "ambiguous_evidence",
                    format!("multiple distinct proofs for {goal}"),
                ));
            }
            result = Some(term.clone());
        }
        Ok(result)
    }

    // Collect actual projection chains, not the set of locals mentioned
    // anywhere in the goal. Do not descend into a neutral function's
    // implementation or its unselected arms to find a witness.
    fn projections_used(&self, t: &T) -> BTreeSet<(T, String)> {
        let mut used = BTreeSet::new();
        let mut stack = vec![t.clone()];
        let mut seen = BTreeSet::new();
        while let Some(t) = stack.pop() {
            if !seen.insert(t.clone()) {
                continue;
            }
            let term = self.whnf(&t);
            match &*term {
                Select(root, k) => {
                    used.insert((root.clone(), k.clone()));
                    stack.push(root.clone());
                }
                Match(subject, _) => stack.push(subject.clone()),
                Call(_, xs) | Instantiate(_, xs) => stack.extend(xs.iter().cloned()),
                Lambda(..) | Record(..) | Witness(..) => {}
                _ => {
                    term.map(&mut |x| {
                        stack.push(x.clone());
                        x.clone()
                    });
                }
            }
        }
        used
    }

    fn projected_proofs(&mut self, env: &Env, goal: &T) -> Result<Proofs> {
        let mut proofs = vec![];
        for (root, observed) in self.projections_used(goal) {
            if !env.static_position
                && root.any(&|t| {
                    matches!(t,Local(n) if env.erased.contains(n))
                        || self.erased_reads.contains(&t.clone().into())
                })
            {
                continue;
            }
            let Some(ty) = self.neutral_type(env, &root) else {
                continue;
            };
            let owner = env.upper(&self.whnf(&ty)).clone();
            let fields = self.fields(&owner);
            if !fields.iter().any(|(n, _, _)| n == &observed) {
                continue;
            }
            let symbol = T::local("#evidence-source");
            for (n, key, view) in fields {
                if n == observed
                    || self.world.defs[&key].item.erased && !env.static_position
                    || !self.world.visible(&key, &env.scope)
                {
                    continue;
                }
                // A parameter which happens to specialize to root.f does
                // not make a proof field depend on the independent slot f.
                let typ = self.member_type_at(&key, &view, &symbol, &owner)?;
                if !self
                    .projections_used(&typ)
                    .contains(&(symbol.clone(), observed.clone()))
                {
                    continue;
                }
                let typ = typ.sub(&Subst::from([("#evidence-source".into(), root.clone())]));
                proofs.push((typ, root.select(&n)));
            }
        }
        Ok(proofs)
    }

    fn components(&self, env: &Env, source: &[(T, T)]) -> Proofs {
        let mut out = source.to_vec();
        for (ty, term) in source {
            if let Some(atoms) = self.decisions(env, ty) {
                out.extend(
                    atoms
                        .into_iter()
                        .filter(|atom| atom != ty)
                        .map(|atom| (atom, term.clone())),
                );
            }
        }
        out
    }

    fn combine(
        &self,
        env: &Env,
        needed: &[T],
        locals: &Proofs,
        fields: &Proofs,
        span: Span,
    ) -> Result<Option<T>> {
        let mut premises = vec![];
        for atom in needed {
            if let Some(p) = self.unique_proof(env, atom, locals, span)? {
                premises.push(p)
            } else if let Some(p) = self.unique_proof(env, atom, fields, span)? {
                premises.push(p)
            } else if let Some(p) = self.converted_proof(env, atom, locals, span)? {
                premises.push(p)
            } else if let Some(p) = self.converted_proof(env, atom, fields, span)? {
                premises.push(p)
            } else {
                return Ok(None);
            }
        }
        Ok(Some(if premises.is_empty() {
            Unit.into()
        } else {
            Witness(premises).into()
        }))
    }

    pub(super) fn evidence(&mut self, env: &Env, want: &T, span: Span) -> Result<T> {
        let goal = self.reduce(env, want);
        if goal.is("builtin.Unit") {
            return Ok(Unit.into());
        }
        let atoms = self.decisions(env, &goal);
        let empty = goal.is("builtin.Empty");
        if atoms.is_none() && !empty && self.refuted(env, &goal).is_none() {
            return Err(error(
                span,
                "unsolved_hole",
                format!("{want} is not determined by local constraints"),
            ));
        }
        let mut locals = env.proofs.clone();
        locals.extend(env.locals.values().map(|v| (v.ty.clone(), v.term.clone())));
        locals.retain(|(ty, v)| {
            (!empty || ty.is("builtin.Empty") || !matches!(&**v, Unit))
                && (env.static_position || v.head().is_none_or(|n| !env.erased.contains(n)))
        });
        if let Some(t) = self.unique_proof(env, &goal, &locals, span)? {
            return Ok(t);
        }
        let fields = self.projected_proofs(env, &goal)?;
        if let Some(t) = self.unique_proof(env, &goal, &fields, span)? {
            return Ok(t);
        }
        let facts = self.components(env, &locals);
        let projected = self.components(env, &fields);
        let derive = |target: &T, atoms: Option<Vec<T>>| -> Result<Option<T>> {
            if let Some(needed) = atoms
                && let Some(p) = self.combine(env, &needed, &facts, &projected, span)?
            {
                return Ok(Some(p));
            }
            for source in [&facts, &projected] {
                if let Some(t) = self.converted_proof(env, target, source, span)? {
                    return Ok(Some(t));
                }
            }
            Ok(None)
        };
        if let Some(p) = derive(&goal, atoms)? {
            return Ok(p);
        }
        if empty {
            // Using an explicit refutation in both directions would count
            // the same contradiction twice.
            let mut direct = vec![];
            let mut converted = vec![];
            for (ty, f) in locals.iter().chain(&fields) {
                let explicit = self.refuted(env, ty);
                let domain = if let Some(domain) = &explicit {
                    domain.clone()
                } else if let Some((domain, true)) = self.decision_key(ty) {
                    domain
                } else {
                    continue;
                };
                let argument = if let Some(p) = self.unique_proof(env, &domain, &locals, span)? {
                    Some(p)
                } else {
                    derive(&domain, self.decisions(env, &domain))?
                };
                if let Some(p) = argument {
                    if explicit.is_some() {
                        direct.push((goal.clone(), f.call(vec![p])));
                    } else {
                        converted.push((goal.clone(), Impossible(vec![f.clone(), p]).into()));
                    }
                }
            }
            for proofs in [direct, converted] {
                if let Some(t) = self.unique_proof(env, &goal, &proofs, span)? {
                    return Ok(t);
                }
            }
        }
        Err(error(
            span,
            "missing_evidence",
            format!("no local evidence for {goal}"),
        ))
    }
}
