//! A hole requests a decision already described by its expected type.
//! Search never inverts a function, ranges over records in the context, or
//! establishes an arithmetic implication.
use super::*;

type Proofs = Vec<(T, T)>;

// A failed guard does not refute its pattern.
fn plain_pair(arms: &[core::Arm]) -> Option<[(&Pat, &T); 2]> {
    let [(a, yes), (b, no)] = arms else {
        return None;
    };
    (a.guards.is_empty() && b.guards.is_empty()).then_some([(&a.pattern, yes), (&b.pattern, no)])
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Type(T),
    Test(Pat, T),
}

impl Checker {
    // Split only independent tests already present in the decision.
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
                            stack.extend(
                                tests
                                    .iter()
                                    .rev()
                                    .map(|(p, x)| Part::Test(p.clone(), x.clone())),
                            );
                            continue;
                        }
                        Match(x, arms) => {
                            let [(p, body), (_, other)] = plain_pair(arms)?;
                            if !self.whnf(other).is("builtin.Empty") {
                                return None;
                            }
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
            if let Pat::Record(tag, fields) = &pat
                && tag == "#tuple"
            {
                stack.extend(
                    fields
                        .iter()
                        .rev()
                        .map(|(k, p)| Part::Test(p.clone(), x.select(k))),
                );
                continue;
            }
            if pat == Pat::Bool(true)
                && let Match(subject, arms) = &*x
                && let Some([(p, body), (_, other)]) = plain_pair(arms)
                && matches!(&*self.whnf(other), Bool(false))
            {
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
    fn decision_key(&self, env: &Env, ty: &T) -> Option<(T, bool)> {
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
            if *pat == Pat::Bool(true) {
                let reduced = self.whnf(test);
                if let Match(first, _) = &*reduced
                    && let Call(_, args) = &**first
                    && let [n, literal] = args.as_slice()
                    && let Integer(k) = &*self.reduce(env, literal)
                    && self
                        .world
                        .defs
                        .get("builtin.Int.same")
                        .is_some_and(|d| d.trusted)
                    && self.equal(
                        &Env::default(),
                        test,
                        &T::global("builtin.Int.same").call(args.clone()),
                    )
                {
                    *pat = Pat::Integer(k.clone());
                    *test = n.clone();
                } else if let Call(f, args) = &*reduced
                    && let Global(q, _) = &**f
                    && let Some(owner) = q.strip_suffix(".same")
                    && let [a, b] = args.as_slice()
                    && self
                        .world
                        .defs
                        .get(q)
                        .is_some_and(|d| d.item.source == Source::Primitive)
                {
                    if numeric::Width::from_type_name(owner).is_some() {
                        if let MachineInt(k) = &*self.reduce(env, b) {
                            *pat = Pat::MachineInt(*k);
                            *test = a.clone();
                        } else if let MachineInt(k) = &*self.reduce(env, a) {
                            *pat = Pat::MachineInt(*k);
                            *test = b.clone();
                        }
                    } else if matches!(owner, "builtin.Rat" | "builtin.Scalar") {
                        let ra = self.reduce(env, a);
                        let rb = self.reduce(env, b);
                        if rb < ra {
                            *test = f.clone().call(vec![b.clone(), a.clone()]);
                        }
                    }
                }
            }
        }
        Some((Predicate(tests).into(), negative))
    }

    fn negated_tests(&self, test: &T) -> Option<Vec<(Pat, T)>> {
        let tree = self.whnf(test);
        let mut node = &tree;
        let mut group = vec![];
        while let Match(subject, arms) = &**node {
            let [(pat, yes), (Pat::Any, no)] = plain_pair(arms)? else {
                return None;
            };
            if !matches!(&*self.whnf(no), Bool(true)) {
                return None;
            }
            group.push((pat.clone(), subject.clone()));
            node = yes;
        }
        (!group.is_empty() && matches!(&*self.whnf(node), Bool(false))).then_some(group)
    }

    fn converted_proof(&self, env: &Env, goal: &T, source: &Proofs) -> Option<T> {
        let (key, negative) = self.decision_key(env, goal)?;
        let term = source.iter().find_map(|(ty, term)| {
            let (other, sign) = self.decision_key(env, ty)?;
            (sign == negative && self.equal(env, &key, &other)).then(|| term.clone())
        })?;
        // A refutation consumes its argument. Both premises must remain
        // visible to the safety check even if the result is erased.
        Some(if let Pi(xs, _, _) = &**goal {
            let input = Slot::new("#contradiction", xs[0].ty.clone());
            T::from(Impossible(vec![term, input.term()])).lambda(&[input])
        } else {
            Witness(vec![term]).into()
        })
    }

    fn first_proof(&self, env: &Env, goal: &T, source: &[(T, T)]) -> Option<T> {
        source
            .iter()
            .find(|(ty, _)| self.equal(env, goal, ty))
            .map(|(_, term)| term.clone())
    }

    // Collect actual projection chains, not the set of locals mentioned
    // anywhere in the goal. Do not descend into a neutral function's
    // implementation or its unselected arms to find a witness.
    fn projections_used(&self, env: &Env, t: &T) -> Vec<(T, String)> {
        let mut used = vec![];
        let mut stack = vec![t.clone()];
        let mut seen = BTreeSet::new();
        while let Some(t) = stack.pop() {
            if !seen.insert(t.clone()) {
                continue;
            }
            let term = self.whnf(&env.subject(&t));
            match &*term {
                Select(root, core::Projection { name: k, .. }) => {
                    used.push((root.clone(), k.clone()));
                    stack.push(root.clone());
                }
                Match(subject, _) => stack.push(subject.clone()),
                Call(_, xs) | Instantiate(_, xs) => stack.extend(xs.iter().rev().cloned()),
                Record(ty, fields) if ty.is("#tuple") => {
                    stack.extend(fields.iter().rev().map(|(_, field)| field.clone()))
                }
                Lambda(..) | Record(..) | Witness(..) => {}
                _ => {
                    let start = stack.len();
                    term.for_each_child(|child| stack.push(child.clone()));
                    stack[start..].reverse();
                }
            }
        }
        used
    }

    fn projected_proofs(&mut self, env: &Env, goal: &T) -> Result<Proofs> {
        let mut proofs = vec![];
        for (root, observed) in self.projections_used(env, goal) {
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
                let typ = self.member_type_at(env, &key, &view, &symbol, &owner)?;
                if !self
                    .projections_used(env, &typ)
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

    fn combine(&self, env: &Env, needed: &[T], locals: &Proofs, fields: &Proofs) -> Option<T> {
        let mut premises = vec![];
        for atom in needed {
            let p = self
                .first_proof(env, atom, locals)
                .or_else(|| self.first_proof(env, atom, fields))
                .or_else(|| self.converted_proof(env, atom, locals))
                .or_else(|| self.converted_proof(env, atom, fields))?;
            premises.push(p);
        }
        Some(if premises.is_empty() {
            Unit.into()
        } else {
            Witness(premises).into()
        })
    }

    pub(super) fn track_evidence(&mut self, env: &Env, slot: &Slot, span: Span) {
        let name = core::name(&slot.key);
        if env.trusted || name.starts_with(['_', '#']) || slot.upper {
            return;
        }
        let ty = self.whnf(&slot.ty);
        if matches!(&*ty, Predicate(_)) || self.uninhabited(&ty) || self.refuted(env, &ty).is_some()
        {
            self.unused_evidence.insert(
                slot.key.clone(),
                error(
                    span,
                    "W_UNUSED_EVIDENCE",
                    format!("unused evidence '{name}'"),
                )
                .at(env.file),
            );
        }
    }

    pub(super) fn evidence(&mut self, env: &Env, want: &T, span: Span) -> Result<T> {
        let proof = self.search(env, want, span)?;
        self.unused_evidence.retain(|key, _| !proof.contains(key));
        Ok(proof)
    }

    fn search(&mut self, env: &Env, want: &T, span: Span) -> Result<T> {
        // Standard bodies are lazy. Conversion must not depend on whether
        // another declaration happened to force either decision first.
        for q in [
            "builtin.Int.same",
            "builtin.Int.is_nonzero",
            "builtin.Rat.is_nonzero",
            "numeric.U8.is_nonzero",
            "numeric.U16.is_nonzero",
            "numeric.U32.is_nonzero",
            "numeric.U64.is_nonzero",
            "numeric.I8.is_nonzero",
            "numeric.I16.is_nonzero",
            "numeric.I32.is_nonzero",
            "numeric.I64.is_nonzero",
        ] {
            if self.world.defs.get(q).is_some_and(|d| d.trusted) {
                self.definition(q)?;
            }
        }
        let goal = self.reduce(env, want);
        if goal.is("builtin.Unit") {
            return Ok(Unit.into());
        }
        let atoms = self.decisions(env, &goal);
        let empty = goal.is("builtin.Empty");
        if atoms.is_none() && !self.uninhabited(&goal) && self.refuted(env, &goal).is_none() {
            return Err(error(
                span,
                "unsolved_hole",
                format!("{want} is not determined by local constraints"),
            ));
        }
        let mut locals: Proofs = env
            .local_order
            .iter()
            .filter_map(|n| env.locals.get(n))
            .map(|v| (v.ty.clone(), v.term.clone()))
            .collect();
        locals.extend_from_slice(&env.proofs);
        if !env.static_position {
            locals.retain(|(_, v)| v.head().is_none_or(|n| !env.erased.contains(n)));
        }
        if let Some(t) = self.first_proof(env, &goal, &locals) {
            return Ok(t);
        }
        // Specializing the entire goal can replace a pattern binding with
        // a projection of the checker-only subject, losing its source view.
        let fields = self.projected_proofs(env, want)?;
        if let Some(t) = self.first_proof(env, &goal, &fields) {
            return Ok(t);
        }
        let facts = self.components(env, &locals);
        let projected = self.components(env, &fields);
        let derive = |target: &T, atoms: Option<Vec<T>>| {
            atoms
                .and_then(|needed| self.combine(env, &needed, &facts, &projected))
                .or_else(|| self.converted_proof(env, target, &facts))
                .or_else(|| self.converted_proof(env, target, &projected))
        };
        if let Some(p) = derive(&goal, atoms) {
            return Ok(p);
        }
        if empty {
            let mut converted = None;
            for (ty, f) in locals.iter().chain(&fields) {
                let explicit = self.refuted(env, ty);
                let domain = if let Some(domain) = &explicit {
                    domain.clone()
                } else if let Some((domain, true)) = self.decision_key(env, ty) {
                    domain
                } else {
                    continue;
                };
                let argument = self
                    .first_proof(env, &domain, &locals)
                    .or_else(|| derive(&domain, self.decisions(env, &domain)));
                if let Some(p) = argument {
                    if explicit.is_some() {
                        return Ok(f.call(vec![p]));
                    }
                    converted.get_or_insert_with(|| Impossible(vec![f.clone(), p]).into());
                }
            }
            if let Some(t) = converted {
                return Ok(t);
            }
        }
        let mut err = error(
            span,
            "missing_evidence",
            format!("no local evidence for {goal}"),
        );
        if let Some(help) = missing_evidence_help(&goal) {
            err = err.with_help(help);
        }
        Err(err)
    }
}

fn missing_evidence_help(goal: &T) -> Option<String> {
    let Predicate(tests) = &**goal else {
        return None;
    };
    let [(Pat::Bool(true), test)] = tests.as_slice() else {
        return None;
    };
    let Call(f, args) = &**test else {
        return None;
    };
    let Global(q, _) = &**f else {
        return None;
    };
    let [arg] = args.as_slice() else {
        return None;
    };
    if !q.ends_with(".is_nonzero") {
        return None;
    }
    let pred = q.strip_prefix("builtin.").unwrap_or(q);
    if q == "builtin.Int.is_nonzero" {
        Some(format!(
            "guard the divisor with `if {pred}({arg}) {{ ... }} else {{ ... }}` or supply `Int.nonzero_of_pos({arg}, proof)`"
        ))
    } else {
        Some(format!(
            "guard the divisor with `if {pred}({arg}) {{ ... }} else {{ ... }}`"
        ))
    }
}
