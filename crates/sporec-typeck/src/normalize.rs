//! Definitional reduction for static positions. Stuck eliminators stay
//! neutral. In particular a proof of Id is never an equality reflection rule.
use super::*;
use num_bigint::{BigInt, Sign};
use std::{
    cell::{Cell, LazyCell, OnceCell, RefCell},
    rc::Weak,
};

pub use spore_numeric::divide;

pub(super) fn nat_spine(t: &T) -> Option<T> {
    if let Natural(k) = &**t {
        if k.sign() == Sign::NoSign {
            return Some(Record(T::builtin("Nat.Zero"), vec![]).into());
        }
        return Some(
            Record(
                T::builtin("Nat.Succ"),
                vec![("previous".into(), Natural(k - 1).into())],
            )
            .into(),
        );
    }
    None
}

pub fn nat_arithmetic(n: &str, x: &BigInt, y: &BigInt) -> Option<T> {
    Some(
        match n {
            "builtin.Nat.plus" => Natural(x + y),
            "builtin.Nat.multiply" => Natural(x * y),
            "builtin.Nat.same" => Bool(x == y),
            "builtin.Nat.le" => Bool(x <= y),
            "builtin.Nat.ge" => Bool(x >= y),
            "builtin.Nat.lt" => Bool(x < y),
            "builtin.Nat.gt" => Bool(x > y),
            _ => return None,
        }
        .into(),
    )
}

pub fn arithmetic(n: &str, x: &BigInt, y: &BigInt) -> Option<T> {
    Some(
        match n {
            "builtin.Int.add" => Integer(x + y),
            "builtin.Int.subtract" => Integer(x - y),
            "builtin.Int.multiply" => Integer(x * y),
            "builtin.Int.divide" => Integer(divide(x, y)?.0),
            "builtin.Int.remainder" => Integer(divide(x, y)?.1),
            "builtin.Int.same" => Bool(x == y),
            "builtin.Int.le" => Bool(x <= y),
            "builtin.Int.lt" => Bool(x < y),
            "builtin.Int.ge" => Bool(x >= y),
            "builtin.Int.gt" => Bool(x > y),
            _ => return None,
        }
        .into(),
    )
}

#[cfg(test)]
pub(super) enum ReductionEvent {
    Lookup(String, Vec<T>, bool),
    Commit(usize),
}

#[cfg(test)]
pub(super) type ReductionLog = RefCell<Vec<ReductionEvent>>;

// Reduction and the use of branch equations share the same rule:
// neither may discard a pending execution step.
fn executes(t: &T) -> bool {
    let marked = |arg: &T| matches!(&**arg, Argument { execute: true, .. });
    match &**t {
        Call(_, args) | Instantiate(_, args) => args.iter().any(marked),
        Let(_, value, _) => marked(value),
        _ => marked(t),
    }
}

// A transparent body may discriminate a call or projection already
// tested by this branch. Only look up this exact subject.
fn tested<'a>(facts: &'a [(T, T)], subject: &T) -> Option<&'a T> {
    if !matches!(&**subject, Call(..) | Match(..) | Select(..)) {
        return None;
    }
    facts
        .iter()
        .rev()
        .find_map(|(key, value)| {
            (key == subject
                && matches!(&**value, Bool(_) | Integer(_) | MachineInt(_) | Record(..)))
            .then_some(value)
        })
        .filter(|_| !executes(subject))
}

// Env::refine_case knows the constructor but leaves its unknown
// fields as projections of the same receiver. Re-expanding that
// record when comparing s.k with t.k would recreate the question.
fn projects_back(env: &Env, receiver: &T, key: &str, projection: &T) -> bool {
    matches!(tested(&env.facts, receiver).map(|t| &**t), Some(Record(_, parts))
        if parts.iter().any(|(name, value)| name == key && value == projection))
}

struct Reduction<'a> {
    locals: &'a Subst,
    facts: &'a [(T, T)],
    steps: Cell<usize>,
    exhausted: &'a Cell<bool>,
    client: Option<(&'a World, &'a str)>,
    #[cfg(test)]
    events: Option<&'a ReductionLog>,
}

impl<'a> Reduction<'a> {
    // Pending mutual definitions may still lack a termination proof.
    // Share the reduction allowance among branches. Exhaustion keeps
    // a neutral term and can never supply a missing equality proof.
    fn new(
        locals: &'a Subst,
        client: Option<(&'a World, &'a str)>,
        exhausted: &'a Cell<bool>,
    ) -> Self {
        Self {
            locals,
            facts: &[],
            client,
            steps: Cell::new(4096),
            exhausted,
            #[cfg(test)]
            events: None,
        }
    }

    fn tested_subject(&self, subject: &T) -> Option<T> {
        tested(self.facts, subject).cloned()
    }

    // A failed unguarded literal contributes precisely this negative
    // fact in patterns::assume. It can rule out one row of a later
    // match on the same neutral. Never infer a value for that local.
    fn excludes(&self, key: &str, literal: &Pat) -> bool {
        self.facts.iter().rev().any(|(test, result)| {
            let Predicate(parts) = &**test else {
                return false;
            };
            let [(pat, subject)] = parts.as_slice() else {
                return false;
            };
            pat == literal
                && matches!(&**subject, Local(k) if k == key)
                && result.is("builtin.Empty")
        })
    }

    fn stopped(&self, remaining: usize) -> bool {
        if remaining == 0 {
            self.exhausted.set(true);
            return true;
        }
        false
    }

    fn can_unfold(&self, name: &str) -> bool {
        // Keep the original client throughout reduction, even inside an open body.
        self.client.is_none_or(|(world, module)| {
            world.module(world::outer(name)) == module
                || world.defs.get(name).is_some_and(|d| d.item.open)
        })
    }
}

impl Image {
    pub fn whnf(&self, t: &T) -> T {
        self.whnf_in(t, Reduction::new(&Subst::new(), None, &Cell::new(false)))
    }
    fn whnf_in(&self, t: &T, budget: Reduction<'_>) -> T {
        let head = self.discriminate(t, &budget);
        // Canonicalize only at the requested head, not recursively in the
        // branches of every stuck match encountered while unfolding it.
        if let Match(x, arms) = &*head
            && let [(yes, hit), (no, miss)] = arms.as_slice()
            && yes.guards.is_empty()
            && no.guards.is_empty()
            && no.pattern == Pat::Any
            && self.head_step(miss, &budget).is("builtin.Empty")
            && self.head_step(hit, &budget).is("builtin.Unit")
        {
            return self.head_step(
                &Predicate(vec![(yes.pattern.clone(), x.clone())]).into(),
                &budget,
            );
        }
        head
    }
    fn head_step(&self, t: &T, budget: &Reduction<'_>) -> T {
        descend(|| self.reduce_head(t, budget))
    }

    // A saved test can resolve a later elimination of the same pure
    // subject. First compute the head. A known result wins even in an
    // impossible branch, and the premise of a when-type keeps its own
    // decision until conversion compares it with another premise.
    fn discriminate(&self, t: &T, budget: &Reduction<'_>) -> T {
        let head = self.head_step(t, budget);
        if !budget.facts.is_empty()
            && !budget.exhausted.get()
            && matches!(&*head, Call(..) | Match(..) | Select(..) | Local(_))
        {
            if let Some(v) = budget.tested_subject(&head) {
                return v;
            }
            if &head != t
                && let Some(v) = budget.tested_subject(t)
            {
                return v;
            }
        }
        head
    }

    fn reduce_head(&self, term: &T, budget: &Reduction<'_>) -> T {
        let mut current = term.clone();
        // A block or a beta step can expose another pure local. Follow
        // transparent heads without recursively expanding entire records.
        let mut remaining = self.definitions.len() + budget.locals.len();
        loop {
            let t = &current;
            let transparent = |body: &T| {
                !matches!(&**body, Lambda(ps, _) if !core::dimension_slots(ps))
                    && !budget.stopped(remaining)
            };
            current = match &**t {
                Local(n) => {
                    let Some(body) = budget.locals.get(n) else {
                        return t.clone();
                    };
                    // A constructor fact can refer back to the subject through
                    // unmatched fields. It is not a transparent definition.
                    if budget.stopped(remaining) || body.contains(n) {
                        return t.clone();
                    }
                    body.clone()
                }
                Global(n, levels) => {
                    if n == "builtin.true" || n == "builtin.false" {
                        return Bool(n == "builtin.true").into();
                    }
                    let Some(d) = self.definitions.get(n).filter(|_| budget.can_unfold(n)) else {
                        return t.clone();
                    };
                    if !transparent(&d.body) {
                        return t.clone();
                    }
                    d.at_levels(levels)
                }
                Specialized(q, args, body) => {
                    if !budget.can_unfold(q) || !self.definitions.contains_key(q) {
                        return t.clone();
                    }
                    let Some(resolved) = self.specialize_body(q, args, body) else {
                        return t.clone();
                    };
                    if !transparent(&resolved) {
                        return t.clone();
                    }
                    resolved
                }
                Block(body)
                | Argument {
                    value: body,
                    execute: false,
                    ..
                } => {
                    current = body.clone();
                    continue;
                }
                _ => break,
            };
            remaining -= 1;
        }
        let t = &current;
        let costs = matches!(
            &**t,
            Call(..)
                | Instantiate(..)
                | Select(..)
                | Let(..)
                | Rebuild { .. }
                | Match(..)
                | Predicate(..)
                | At(..)
        ) || matches!(&**t,Record(ty,_) if ty.is("builtin.Nat.Succ"));
        if budget.steps.get() == 0 {
            if costs || matches!(&**t, Record(ty,_) if ty.is("builtin.Nat.Zero")) {
                budget.exhausted.set(true);
            }
            return t.clone();
        }
        if costs {
            budget.steps.set(budget.steps.get() - 1);
        }
        if executes(t) {
            return t.clone();
        }
        let go = |x: &T| self.head_step(x, budget);
        let next = match &**t {
            Record(ty, _) if ty.is("builtin.Nat.Zero") => Natural(0.into()).into(),
            Record(ty, fs) if ty.is("builtin.Nat.Succ") => {
                let Some((_, p)) = fs.first() else {
                    return t.clone();
                };
                if let Natural(n) = &*go(p) {
                    Natural(n + 1).into()
                } else {
                    return t.clone();
                }
            }
            Instantiate(f, args) | Call(f, args) => {
                let base = if let Instantiate(x, _) = &**f { x } else { f };
                if let Global(n, _) | Specialized(n, _, _) = &**base
                    && (n.starts_with("builtin.") || n.starts_with("numeric."))
                {
                    if matches!(&**t, Call(..))
                        && let Some(v) = self.intrinsic(n, f, args, budget)
                    {
                        return go(&v);
                    }
                    // Keep the eliminator folded even during instantiation:
                    // an alias must reach the same head before its input is known.
                    if n.ends_with(".induct") || !self.definitions.contains_key(n) {
                        return t.clone();
                    }
                }
                let mut target = go(f);
                // Keep a reduced head even if the application is neutral.
                // Re-enter through the same primitive and purity checks as
                // a direct use, including for an alias with implicit arguments.
                if &target != f {
                    let applied = if matches!(&**t, Instantiate(..)) {
                        target.instantiate(args.clone())
                    } else {
                        target.call(args.clone())
                    };
                    return go(&applied);
                }
                let unfold = |name: &str| {
                    let body = self.definitions.get(name).filter(|d| {
                        budget.can_unfold(name)
                            && d.ty
                                .function()
                                .is_none_or(|(_, purity, _)| purity.is_pure())
                    });
                    #[cfg(test)]
                    if let Some(log) = budget.events {
                        let parameters = if matches!(&**t, Instantiate(..)) {
                            args.clone()
                        } else {
                            vec![]
                        };
                        log.borrow_mut().push(ReductionEvent::Lookup(
                            name.to_owned(),
                            parameters,
                            body.is_some(),
                        ));
                    }
                    body
                };
                match &*target {
                    Global(n, levels) => {
                        let Some(d) = unfold(n) else { return t.clone() };
                        target = d.at_levels(levels);
                    }
                    Specialized(n, spec_args, body) => {
                        let Some(resolved) =
                            unfold(n).and_then(|_| self.specialize_body(n, spec_args, body))
                        else {
                            return t.clone();
                        };
                        target = resolved;
                    }
                    _ => {}
                }
                if let Lambda(ps, body) = &*target
                    && ps.len() == args.len()
                {
                    body.sub(&bind(ps, args))
                } else {
                    return t.clone();
                }
            }
            Select(obj, core::Projection { name: k, .. }) => {
                let root = self.discriminate(obj, budget);
                let root = nat_spine(&root).unwrap_or(root);
                if let Record(ty, fs) = &*root {
                    if let Some((_, v)) = fs.iter().find(|(name, _)| name == k) {
                        v.clone()
                    } else if let Some(q) = ty.head().and_then(|n| self.method(n, k)) {
                        T::global(q).call(vec![root])
                    } else {
                        return t.clone();
                    }
                } else {
                    // Unfolding the receiver may have reached the
                    // tested local through any number of pure aliases.
                    if &root == obj {
                        return t.clone();
                    }
                    return root.select(k);
                }
            }
            Let(key, v, b) => b.sub(&BTreeMap::from([(key.clone(), go(v))])),
            Rebuild {
                recur,
                input,
                body,
                value,
            } => {
                let v = go(value);
                if !matches!(&*v, Record(..)) {
                    return t.clone();
                }
                let param = Slot::new(format!("{input}#child"), T::named("#child"));
                let recursive = T::from(Rebuild {
                    recur: recur.clone(),
                    input: input.clone(),
                    body: body.clone(),
                    value: param.term(),
                })
                .lambda(&[param]);
                body.sub(&Subst::from([
                    (input.clone(), v),
                    (recur.clone(), recursive),
                ]))
            }
            Match(x, arms) => {
                let value = self.discriminate(x, budget);
                'arms: for (arm, body) in arms {
                    let mut subst = Subst::new();
                    match self.match_known(&value, &arm.pattern, &mut subst, budget) {
                        Some(true) => {}
                        Some(false) => continue,
                        None => break,
                    }
                    for (pat, test) in &arm.guards {
                        let v = self.discriminate(&test.sub(&subst), budget);
                        match self.match_known(&v, pat, &mut subst, budget) {
                            Some(true) => {}
                            Some(false) => continue 'arms,
                            None => break 'arms,
                        }
                    }
                    #[cfg(test)]
                    if let Some(log) = budget.events {
                        let index = arms.iter().position(|(a, _)| std::ptr::eq(a, arm)).unwrap();
                        log.borrow_mut().push(ReductionEvent::Commit(index));
                    }
                    return go(&body.sub(&subst));
                }
                return t.clone();
            }
            Predicate(cs) => {
                // Only the pure decision decomposes; runtime matching always
                // consumes the already constructed tuple.
                if let [(p @ Pat::Record(tag, _), x)] = cs.as_slice()
                    && tag == "#tuple"
                    && let Some(tests) = go(x).tuple_tests(p)
                {
                    return go(&Predicate(tests).into());
                }
                let mut subst = Subst::new();
                for (i, (p, x)) in cs.iter().enumerate() {
                    let v = go(&x.sub(&subst));
                    match self.match_known(&v, p, &mut subst, budget) {
                        Some(true) => {}
                        Some(false) => return T::builtin("Empty"),
                        None if i != 0 => {
                            return Predicate(
                                cs[i..]
                                    .iter()
                                    .map(|(p, x)| (p.clone(), x.sub(&subst)))
                                    .collect(),
                            )
                            .into();
                        }
                        None => return t.clone(),
                    }
                }
                return T::builtin("Unit");
            }
            At(p, coords, view) => {
                if let Some(v) = Checker::boundary(view, coords) {
                    return go(&v);
                }
                let path = go(p);
                match &*path {
                    Lambda(vars, b) if vars.len() == coords.len() => {
                        let sub = vars
                            .iter()
                            .zip(coords)
                            .map(|(x, y)| (x.key.clone(), T::local(y)))
                            .collect();
                        b.sub(&sub)
                    }
                    _ if &path != p => return At(path, coords.clone(), view.clone()).into(),
                    _ => return t.clone(),
                }
            }
            _ => return t.clone(),
        };
        if &next == t { next } else { go(&next) }
    }
    fn intrinsic(&self, n: &str, operator: &T, args: &[T], budget: &Reduction<'_>) -> Option<T> {
        if !n.starts_with("builtin.") && !n.starts_with("numeric.") {
            return None;
        }
        let go = |x: &T| self.discriminate(x, budget);
        let base = |t: &T| {
            let x = go(t);
            if let Record(ty, fs) = &*x
                && ty.is("builtin.Refined")
                && let Some((_, v)) = fs.iter().find(|(name, _)| name == "value")
            {
                go(v)
            } else {
                x
            }
        };
        match (n, args) {
            ("builtin.Int.negate", [a]) => {
                if let Integer(x) = &*base(a) {
                    return Some(Integer(-x).into());
                }
            }
            ("builtin.Int.is_nonzero", [a]) => {
                if let Integer(x) = &*base(a) {
                    return Some(Bool(x.sign() != Sign::NoSign).into());
                }
            }
            ("builtin.Str.scalars", [s]) => {
                if let Text(text) = &*go(s) {
                    let branch = |name: &str| {
                        T::from(Nominal(
                            format!("builtin.List.{name}"),
                            vec![T::builtin("Scalar")],
                        ))
                    };
                    // Only expose the requested constructor. The shared
                    // conversion budget also governs the literal's tail.
                    let mut chars = text.chars();
                    let Some(c) = chars.next() else {
                        return Some(Record(branch("Empty"), vec![]).into());
                    };
                    let rest = operator.call(vec![Text(chars.as_str().into()).into()]);
                    return Some(
                        Record(
                            branch("Item"),
                            vec![("value".into(), Scalar(c).into()), ("rest".into(), rest)],
                        )
                        .into(),
                    );
                }
            }
            ("builtin.Str.from_scalars", [xs]) => {
                let mut cur = go(xs);
                let mut out = String::new();
                loop {
                    match &*cur {
                        Record(tag, fs) if tag.is("builtin.List.Item") => {
                            let head = go(&fs.iter().find(|(k, _)| k == "value")?.1);
                            let Scalar(c) = &*head else {
                                return None;
                            };
                            out.push(*c);
                            cur = go(&fs.iter().find(|(k, _)| k == "rest")?.1);
                        }
                        Record(tag, _) if tag.is("builtin.List.Empty") => {
                            return Some(Text(out).into());
                        }
                        _ => return None,
                    }
                }
            }
            ("builtin.Str.same", [a, b]) => {
                if let (Text(x), Text(y)) = (&*go(a), &*go(b)) {
                    return Some(Bool(x == y).into());
                }
            }
            ("builtin.Int.of_nat" | "builtin.Int.neg_succ", [a]) => {
                if let Natural(k) = &*go(a) {
                    return Some(
                        Integer(if n.ends_with("of_nat") {
                            k.clone()
                        } else {
                            -k - 1
                        })
                        .into(),
                    );
                }
            }
            ("builtin.Int.induct", [_, pos, neg, x]) => {
                let v = go(x);
                if let Integer(a) = &*v {
                    let (branch, k) = if a.sign() == Sign::Minus {
                        (neg, -a - 1)
                    } else {
                        (pos, a.clone())
                    };
                    return Some(branch.call(vec![Natural(k).into()]));
                }
                if let Call(f, xs) = &*v
                    && let Some(head) = f.head()
                {
                    return match head {
                        "builtin.Int.of_nat" => Some(pos.call(xs.clone())),
                        "builtin.Int.neg_succ" => Some(neg.call(xs.clone())),
                        _ => None,
                    };
                }
            }
            ("builtin.Unit.induct", [_, u, _]) => return Some(u.clone()),
            ("builtin.Bool.induct", [_, no, yes, b]) => {
                if let Bool(v) = &*go(b) {
                    return Some(if *v { yes } else { no }.clone());
                }
            }
            ("builtin.Nat.induct", [m, z, step, x]) => {
                let x = go(x);
                if let Record(tag, fs) = &*nat_spine(&x).unwrap_or(x) {
                    if tag.is("builtin.Nat.Zero") {
                        return Some(z.clone());
                    }
                    if tag.is("builtin.Nat.Succ") {
                        let child = fs.first()?.1.clone();
                        let ih =
                            operator.call(vec![m.clone(), z.clone(), step.clone(), child.clone()]);
                        return Some(step.call(vec![child, ih]));
                    }
                }
            }
            ("builtin.List.induct", [m, z, step, x]) => {
                if let Record(tag, fs) = &*go(x) {
                    if tag.is("builtin.List.Empty") {
                        return Some(z.clone());
                    }
                    if tag.is("builtin.List.Item") {
                        let tail = fs.iter().find(|(k, _)| k == "rest")?.1.clone();
                        let head = fs.iter().find(|(k, _)| k == "value")?.1.clone();
                        let ih =
                            operator.call(vec![m.clone(), z.clone(), step.clone(), tail.clone()]);
                        return Some(step.call(vec![head, tail, ih]));
                    }
                }
            }
            ("builtin.WellFoundedTree.induct", [m, step, x]) => {
                if let Record(tag, fs) = &*go(x)
                    && tag.is("builtin.WellFoundedTree.Node")
                {
                    let label = fs.iter().find(|(k, _)| k == "label")?.1.clone();
                    let children = fs.iter().find(|(k, _)| k == "children")?.1.clone();
                    let domain = tag.args().get(1)?.call(vec![label.clone()]);
                    let i = Slot::new("#subtree", domain);
                    let ih = operator
                        .call(vec![m.clone(), step.clone(), children.call(vec![i.term()])])
                        .lambda(&[i]);
                    return Some(step.call(vec![label, children, ih]));
                }
            }
            ("builtin.Option.induct", [_, none, some, x]) => {
                if let Record(tag, fs) = &*go(x) {
                    if tag.is("builtin.Option.None") {
                        return Some(none.clone());
                    }
                    if tag.is("builtin.Option.Some") {
                        return Some(
                            some.call(vec![fs.iter().find(|(k, _)| k == "value")?.1.clone()]),
                        );
                    }
                }
            }
            ("builtin.Either.induct", [_, l, r, x]) => {
                if let Record(tag, fs) = &*go(x) {
                    return Some(
                        if tag.is("builtin.Either.Left") { l } else { r }
                            .call(vec![fs.first()?.1.clone()]),
                    );
                }
            }
            ("builtin.Id.induct", [_, base, proof]) if is_refl(&go(proof), "builtin.Id.refl") => {
                return Some(base.clone());
            }
            (_, [a, b]) if n.starts_with("builtin.Int.") => {
                if let (Integer(x), Integer(y)) = (&*base(a), &*base(b)) {
                    return arithmetic(n, x, y);
                }
            }
            (_, [a, b]) if n.starts_with("builtin.Nat.") => {
                if let (Natural(x), Natural(y)) = (&*go(a), &*go(b)) {
                    return nat_arithmetic(n, x, y);
                }
            }
            _ if n.starts_with("builtin.Rat.") => {
                return numeric::rational_primitive(n, args, &mut |t| go(t));
            }
            _ if n.starts_with("builtin.Scalar.") => {
                return numeric::scalar_primitive(n, args, &mut |t| go(t));
            }
            _ if n.starts_with("numeric.") => {
                return numeric::machine_primitive(n, args, &mut |t| go(t));
            }
            _ => {}
        }
        None
    }
    fn match_known(&self, t: &T, p: &Pat, s: &mut Subst, fuel: &Reduction<'_>) -> Option<bool> {
        if fuel.stopped(fuel.steps.get()) {
            return None;
        }
        Some(match p {
            Pat::Never => false,
            Pat::Any => true,
            Pat::Bind(n) => {
                s.insert(n.clone(), t.clone());
                true
            }
            Pat::Integer(x) => match &**t {
                Integer(y) => x == y,
                Local(key) if fuel.excludes(key, p) => false,
                _ => return None,
            },
            Pat::MachineInt(x) => match &**t {
                MachineInt(y) => x == y,
                Local(key) if fuel.excludes(key, p) => false,
                _ => return None,
            },
            Pat::Bool(x) => match &**t {
                Bool(y) => x == y,
                _ => return None,
            },
            Pat::Record(tag, parts) => {
                let spine = nat_spine(t);
                let Record(ty, fields) = &**spine.as_ref().unwrap_or(t) else {
                    return None;
                };
                if ty.head() != Some(tag.as_str())
                    && !self
                        .parents
                        .get(ty.head()?)
                        .is_some_and(|ps| ps.contains(tag))
                {
                    return Some(false);
                }
                let indices = self.case_arguments(ty);
                for (n, p) in parts {
                    let value = &fields.iter().chain(&indices).find(|(k, _)| k == n)?.1;
                    if !self.match_known(&self.discriminate(value, fuel), p, s, fuel)? {
                        return Some(false);
                    }
                }
                true
            }
        })
    }
    pub fn method(&self, head: &str, k: &str) -> Option<&str> {
        std::iter::once(head)
            .chain(
                self.parents
                    .get(head)
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            )
            .find_map(|n| self.methods.get(&(n.into(), k.into())).map(String::as_str))
    }
}

// A weak key keeps the allocation address unique without retaining the input.
#[derive(Default)]
pub(super) struct FactHeads {
    module: String,
    entries: Vec<FactHead>,
}

struct FactHead {
    key: Weak<core::Form>,
    head: T,
    exhausted: bool,
}

// Replay follows the actual recursive comparisons, including cache hits.
// Only the selected test invocation keeps references to core terms.
#[cfg(test)]
pub(super) struct Visit {
    pub credits: (usize, usize),
    pub inputs: [T; 2],
    pub heads: [T; 2],
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct ComparisonTrace {
    pub visits: Vec<Visit>,
    // A failed comparison may instead have run out of reduction fuel.
    // Only the expansion guard starts a path, unwound innermost first.
    // (visit, row) skips successful siblings of the exhausted branch.
    pub cutoff: Option<Vec<(usize, usize)>>,
}

// The environment stays fixed for a conversion. A bare fact comparison
// gets its own empty environment and never shares the caller's reductions.
struct Conversion<'a> {
    env: &'a Env,
    locals: OnceCell<core::LocalSubst>,
    exhausted: &'a Cell<bool>,
    heads: Option<&'a RefCell<ConversionHeads>>,
    #[cfg(test)]
    trace: Option<RefCell<ComparisonTrace>>,
}

impl<'a> Conversion<'a> {
    fn new(
        env: &'a Env,
        heads: Option<&'a RefCell<ConversionHeads>>,
        exhausted: &'a Cell<bool>,
    ) -> Self {
        Self {
            env,
            locals: OnceCell::new(),
            exhausted,
            heads,
            #[cfg(test)]
            trace: None,
        }
    }
}

// Only reuse whole reductions, never the outcome of conversion.
#[derive(Default)]
struct ConversionHeads {
    skipped: usize,
    entries: BTreeMap<T, T>,
}

impl ConversionHeads {
    // Count pairs that need reduction across the whole comparison, not
    // recursion depth. Short comparisons never populate the map.
    const WARMUP: usize = 4;
    const MAX_ENTRIES: usize = 512;
    const MAX_KEY_NODES: usize = 512;

    fn pair(&mut self, x: &T, y: &T, reduce: impl Fn(&T) -> T) -> (T, T) {
        if self.skipped < Self::WARMUP {
            self.skipped += 1;
            return (reduce(x), reduce(y));
        }
        let mut head = |t: &T| {
            if let Some(value) = self.entries.get(t) {
                return value.clone();
            }
            let value = reduce(t);
            if self.entries.len() < Self::MAX_ENTRIES && Self::small_key(t) {
                self.entries.insert(t.clone(), value.clone());
            }
            value
        };
        (head(x), head(y))
    }

    // Structural ordering can traverse a shared subterm once per occurrence.
    // Bound that work even for a small graph with a large tree expansion.
    fn small_key(t: &T) -> bool {
        let nodes = Cell::new(0);
        !t.any(&|_| {
            nodes.set(nodes.get() + 1);
            nodes.get() > Self::MAX_KEY_NODES
        })
    }
}

/// Only a positive comparison may discharge a conversion obligation.
/// A stopped search is not evidence that the terms are apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Comparison {
    Equal,
    Mismatch,
    Exhausted,
}

pub(super) const EXPANSIONS: usize = 48;

// Reducing an unchecked recursive call can generate another copy of
// itself. Bound those steps independently on each side. If neither
// counter drops, an operand with credit must strictly decrease in height.
// Switching sides never replenishes either counter.
#[derive(Clone, Copy)]
struct Guard<'a> {
    left: usize,
    right: usize,
    known: Option<&'a Heights>,
}

impl<'a> Guard<'a> {
    fn new(n: usize) -> Self {
        Self {
            left: n,
            right: n,
            known: None,
        }
    }

    // Renaming, eta and branch alignment can manufacture obligations.
    fn generated(self) -> Self {
        Self {
            left: self.left.saturating_sub(1),
            right: self.right.saturating_sub(1),
            known: None,
        }
    }

    // The first measured pair stays live while its children are compared.
    // Borrow only its heights, never extend that table with shorter-lived
    // terms. Each later step needs scratch space just for the new nodes.
    fn children(
        self,
        x: &'a T,
        y: &'a T,
        a: &'a T,
        b: &'a T,
        measured: &'a OnceCell<Heights>,
    ) -> Self {
        let mut fresh = Heights::default();
        let mut next = |n: usize, term: &T, head: &T| {
            if n == 0
                || term == head
                || (n == 1 && fresh.height(head, self.known) <= fresh.height(term, self.known))
            {
                n
            } else {
                n - 1
            }
        };
        let left = next(self.left, x, a);
        let right = next(self.right, y, b);
        let known = self
            .known
            .or_else(|| (!fresh.0.is_empty()).then(|| measured.get_or_init(|| fresh)));
        Self { left, right, known }
    }
}

// Pointer identity is valid only within the lifetime of the input roots.
// The height of a shared node is independent of its position or context.
#[derive(Default)]
struct Heights(BTreeMap<*const core::Form, usize>);

impl Heights {
    fn height(&mut self, t: &T, known: Option<&Heights>) -> usize {
        let key = Rc::as_ptr(&t.0);
        if let Some(n) = self.0.get(&key).or_else(|| known?.0.get(&key)) {
            return *n;
        }
        let mut n = 0;
        descend(|| t.for_each_child(|c| n = n.max(1 + self.height(c, known))));
        self.0.insert(key, n);
        n
    }
}

#[cfg(test)]
pub(super) fn heights(term: &T, head: &T) -> (usize, usize) {
    let mut fresh = Heights::default();
    (fresh.height(term, None), fresh.height(head, None))
}

impl Checker {
    // Nested declarations may publish new definitions. Resume an enclosing
    // body with an empty table even when the nested check returns an error.
    pub(super) fn with_fact_heads<A>(&mut self, check: impl FnOnce(&mut Self) -> A) -> A {
        let nested = self.fact_heads.replace(Default::default()).is_some();
        let result = check(self);
        self.fact_heads = nested.then(Default::default);
        result
    }

    pub(super) fn invalidate_fact_heads(&mut self) {
        if let Some(heads) = &mut self.fact_heads {
            heads.get_mut().entries.clear();
        }
    }

    // Publish all changes visible to reduction through this accessor.
    pub(super) fn image_mut(&mut self) -> &mut Image {
        self.invalidate_fact_heads();
        &mut self.report.image
    }

    fn reduction_module<'a>(&'a self, scope: &'a str) -> &'a str {
        // A deferred obligation outlives the declaration's in_scope frame.
        // Never fall back to unrestricted unfolding when no module is active.
        let module = if self.module.is_empty() {
            self.world.module(scope)
        } else {
            &self.module
        };
        debug_assert!(
            !module.is_empty(),
            "Checker::whnf called without an active module scope"
        );
        module
    }

    pub(super) fn whnf_in(&self, scope: &str, t: &T, locals: &Subst) -> T {
        self.tracked_head(scope, t, locals, &Cell::new(false))
    }

    fn tracked_head(&self, scope: &str, t: &T, locals: &Subst, exhausted: &Cell<bool>) -> T {
        let module = self.reduction_module(scope);
        let budget = Reduction::new(locals, Some((&self.world, module)), exhausted);
        self.report.image.whnf_in(t, budget)
    }

    fn in_branch<'a>(
        &'a self,
        env: &'a Env,
        locals: &'a Subst,
        exhausted: &'a Cell<bool>,
    ) -> Reduction<'a> {
        let module = self.reduction_module(&env.scope);
        Reduction {
            facts: &env.facts,
            ..Reduction::new(locals, Some((&self.world, module)), exhausted)
        }
    }

    pub(super) fn whnf(&self, t: &T) -> T {
        self.whnf_in("", t, &Subst::new())
    }

    // Cache only whole fact reductions with an empty substitution and
    // their own full budget. Conversion still runs at its original depth.
    fn fact_head(&self, scope: &str, fact: &T, exhausted: &Cell<bool>) -> T {
        const LIMIT: usize = 32;
        let reduce = |limit: &Cell<bool>| self.tracked_head(scope, fact, &Subst::new(), limit);
        let Some(cache) = &self.fact_heads else {
            return reduce(exhausted);
        };
        let module = self.reduction_module(scope);
        let mut cache = cache.borrow_mut();
        if cache.module != module {
            cache.entries.clear();
            module.clone_into(&mut cache.module);
        }
        if let Some(hit) = cache
            .entries
            .iter()
            .find(|e| e.key.as_ptr() == Rc::as_ptr(&fact.0))
        {
            exhausted.set(exhausted.get() || hit.exhausted);
            return hit.head.clone();
        }
        // A cutoff in another branch must not poison this entry. Save the
        // status of this reduction alone and replay it on every cache hit.
        let stopped = Cell::new(false);
        let head = reduce(&stopped);
        exhausted.set(exhausted.get() || stopped.get());
        if cache.entries.len() == LIMIT {
            cache.entries.clear();
        }
        cache.entries.push(FactHead {
            key: Rc::downgrade(&fact.0),
            head: head.clone(),
            exhausted: stopped.get(),
        });
        head
    }

    pub(super) fn reduce(&self, env: &Env, t: &T) -> T {
        self.reduce_in(&Conversion::new(env, None, &Cell::new(false)), t)
    }

    // A partial head is still a reduct, but is not a stable key for
    // later pattern tests. Keep the original call at the cutoff.
    pub(super) fn pattern_subject(&self, env: &Env, t: T) -> T {
        if !matches!(&*t, Call(..)) {
            return t;
        }
        let exhausted = Cell::new(false);
        let head = self.reduce_in(&Conversion::new(env, None, &exhausted), &t);
        if exhausted.get() { t } else { head }
    }

    fn reduce_in(&self, cx: &Conversion<'_>, t: &T) -> T {
        let env = cx.env;
        if env.facts.is_empty() {
            return self.tracked_head(&env.scope, t, &Subst::new(), cx.exhausted);
        }
        let locals = cx.locals.get_or_init(|| {
            core::LocalSubst::new(
                env.facts
                    .iter()
                    .filter_map(|(x, y)| match &**x {
                        Local(n) => Some((n.clone(), y.clone())),
                        _ => None,
                    })
                    .collect(),
            )
        });
        let subst = locals.terms();
        let mut value = if cx.heads.is_some() {
            locals.apply(t)
        } else {
            t.sub(subst)
        };
        let mut subject = None;
        for (x, y) in env.facts.iter().rev() {
            if &value != x {
                if !matches!(&**x, Call(..) | Select(..)) || &value == y {
                    continue;
                }
                let (bare, head) = subject.get_or_insert_with(|| {
                    let bare = Env {
                        scope: env.scope.clone(),
                        ..Env::default()
                    };
                    let head = self.tracked_head(&bare.scope, &value, &Subst::new(), cx.exhausted);
                    (bare, head)
                });
                let fact = self.fact_head(&env.scope, x, cx.exhausted);
                if !self.compare_heads(
                    &Conversion::new(bare, None, cx.exhausted),
                    (head.clone(), fact),
                    None,
                    Guard::new(16),
                ) {
                    continue;
                }
            }
            if !executes(&value) {
                value = y.clone();
            }
            break;
        }
        self.report
            .image
            .whnf_in(&value, self.in_branch(env, subst, cx.exhausted))
    }
    pub(super) fn equal(&self, env: &Env, x: &T, y: &T) -> bool {
        self.compare(env, x, y) == Comparison::Equal
    }
    pub(super) fn compare(&self, env: &Env, x: &T, y: &T) -> Comparison {
        if x == y {
            return Comparison::Equal;
        }
        let cache = RefCell::new(ConversionHeads::default());
        self.compare_in(&Conversion::new(env, Some(&cache), &Cell::new(false)), x, y)
    }

    // Observe the same pure head reduction on each demanded data
    // field. Record a row only after all its guards have succeeded.
    #[cfg(test)]
    pub(super) fn observe_head(&self, env: &Env, t: &T, events: &ReductionLog) -> Option<T> {
        let exhausted = Cell::new(false);
        let locals = Subst::new();
        let mut budget = self.in_branch(env, &locals, &exhausted);
        budget.events = Some(events);
        let head = self.report.image.whnf_in(t, budget);
        (!exhausted.get() && head == self.reduce(env, t)).then_some(head)
    }

    #[cfg(test)]
    pub(super) fn observe_conversion(&self, env: &Env, x: &T, y: &T) -> Option<Vec<Visit>> {
        let (decision, trace) = self.inspect_comparison(env, x, y);
        (decision == Comparison::Equal).then_some(trace.visits)
    }

    #[cfg(test)]
    pub(super) fn inspect_comparison(
        &self,
        env: &Env,
        x: &T,
        y: &T,
    ) -> (Comparison, ComparisonTrace) {
        let cache = RefCell::new(ConversionHeads::default());
        let exhausted = Cell::new(false);
        let mut cx = Conversion::new(env, Some(&cache), &exhausted);
        cx.trace = Some(RefCell::default());
        let result = self.compare_in(&cx, x, y);
        (result, cx.trace.expect("active trace").into_inner())
    }

    fn compare_in(&self, cx: &Conversion<'_>, x: &T, y: &T) -> Comparison {
        // Equal recursive calls may contain different holes solved to the same
        // level. Compare their instances before unfolding either body.
        if self.conv(
            cx,
            &self.resolve_levels(x),
            &self.resolve_levels(y),
            Guard::new(EXPANSIONS),
        ) {
            Comparison::Equal
        } else if cx.exhausted.get() {
            Comparison::Exhausted
        } else {
            Comparison::Mismatch
        }
    }

    fn conv(&self, cx: &Conversion<'_>, x: &T, y: &T, guard: Guard<'_>) -> bool {
        if x == y {
            return true;
        }
        if guard.left == 0 && guard.right == 0 {
            #[cfg(test)]
            if let Some(log) = &cx.trace {
                log.borrow_mut().cutoff = Some(vec![]);
            }
            cx.exhausted.set(true);
            return false;
        }
        let reduce = |t: &T| self.reduce_in(cx, t);
        let (a, b) = match cx.heads {
            Some(cache) => cache.borrow_mut().pair(x, y, reduce),
            None => (reduce(x), reduce(y)),
        };
        #[cfg(test)]
        if let Some(log) = &cx.trace {
            log.borrow_mut().visits.push(Visit {
                credits: (guard.left, guard.right),
                inputs: [x.clone(), y.clone()],
                heads: [a.clone(), b.clone()],
            });
        }
        self.compare_heads(cx, (a, b), Some((x, y)), guard)
    }

    fn compare_heads(
        &self,
        cx: &Conversion<'_>,
        (a, b): (T, T),
        originals: Option<(&T, &T)>,
        guard: Guard<'_>,
    ) -> bool {
        let env = cx.env;
        fn independent(fields: &[(String, T)]) -> impl Iterator<Item = &(String, T)> {
            fields.iter().filter(|(k, _)| !core::is_index(k))
        }
        if a == b {
            return true;
        }
        // Do not walk the inputs to measure height on a rigid mismatch.
        // The fact lookup has already reduced its roots separately.
        let measured = OnceCell::new();
        let children = LazyCell::new(|| match originals {
            Some((x, y)) => guard.children(x, y, &a, &b, &measured),
            None => guard.generated(),
        });
        let child = |x: &T, y: &T| descend(|| self.conv(cx, x, y, *children));
        let same = |x: &T, y: &T| descend(|| self.conv(cx, x, y, guard.generated()));
        let eta = |ps: &[Slot], body: &T, other: &T| {
            let Call(f, xs) = &**body else { return false };
            xs.len() == ps.len()
                && xs.iter().zip(ps).all(|(x, p)| matches!(&**x, Local(key) if key == &p.key))
                && self.neutral_type(env, f)
                    .is_some_and(|ty| matches!(&*self.tracked_head("", &ty, &Subst::new(), cx.exhausted), Pi(_, p, _) if p.is_pure()))
                && same(f, other)
        };
        let all =
            |a: &[T], b: &[T]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| child(x, y));
        match (&*a, &*b) {
            (Cube(..), _) | (_, Cube(..)) => self.same_cube(env, &a, &b),
            (Nominal(x, xs), Nominal(y, ys)) => x == y && all(xs, ys),
            (Universe(x), Universe(y)) => self.resolve_height(x) == self.resolve_height(y),
            (Global(x, l), Global(y, r)) | (Specialized(x, l, _), Specialized(y, r, _)) => {
                x == y && all(l, r)
            }
            (Select(x, k), Select(y, l)) if k == l => {
                if projects_back(env, x, &k.name, &a) && projects_back(env, y, &l.name, &b) {
                    // These receivers have already reached their tested
                    // heads. Recurse on their strictly smaller spines.
                    descend(|| {
                        self.compare_heads(cx, (x.clone(), y.clone()), Some((x, y)), *children)
                    })
                } else {
                    child(x, y)
                }
            }
            (Call(x, xs), Call(y, ys)) | (Instantiate(x, xs), Instantiate(y, ys)) => {
                child(x, y) && all(xs, ys)
            }
            (Lambda(xs, r), Lambda(ys, s)) | (Forall(xs, r), Forall(ys, s)) => self
                .align_slots(xs, ys, same)
                .is_some_and(|(left, right)| same(&r.sub(&left), &s.sub(&right))),
            // Contract a dimension eta expansion only for comparison.
            // Its projection may retain faces absent from the inferred type.
            (Lambda(ps, body), _) | (_, Lambda(ps, body)) if core::dimension_slots(ps) => {
                let other = if matches!(&*a, Lambda(..)) { &b } else { &a };
                let projects = |t: &T| {
                    matches!(&**t, At(p, coords, _)
                        if coords.iter().eq(ps.iter().map(|x| &x.key))
                            && !coords.iter().any(|i| p.contains(i))
                            && same(p, other))
                };
                projects(body) || projects(&self.reduce_in(cx, body))
            }
            (Lambda(ps, body), _) if eta(ps, body, &b) => true,
            (_, Lambda(ps, body)) if eta(ps, body, &a) => true,
            (Pi(..), Pi(..)) => self.compatible(env, &a, &b) && self.compatible(env, &b, &a),
            (Record(t, fs), Record(u, gs)) => {
                // The tag determines the hidden conversions. Only independent
                // fields participate in record equality and eta.
                child(t, u)
                    && independent(fs).count() == independent(gs).count()
                    && independent(fs).all(|(k, x)| gs.iter().any(|(l, y)| l == k && child(x, y)))
            }
            (Record(tag, fs), _) | (_, Record(tag, fs)) => {
                let other = if matches!(&*a, Record(..)) { &b } else { &a };
                // Fields alone never determine which case of a sum was
                // chosen. In particular an existential index is part of
                // the tag even if no field mentions it.
                let branch = tag
                    .head()
                    .and_then(|k| self.world.defs.get(k))
                    .is_some_and(|d| d.item.kind == Kind::Case);
                if branch || independent(fs).next().is_none() {
                    let Some(ty) = self.neutral_type(env, other) else {
                        return false;
                    };
                    if !same(tag, &ty) {
                        return false;
                    }
                }
                independent(fs).all(|(k, v)| same(v, &other.select(k)))
            }
            (Predicate(xs), Predicate(ys)) => self.alignment().tests(xs, ys, same),
            (Match(x, xs), Match(y, ys)) => {
                #[cfg(test)]
                let parent = cx
                    .trace
                    .as_ref()
                    .and_then(|log| log.borrow().visits.len().checked_sub(1).map(|i| (log, i)));
                #[cfg(test)]
                let mut row = 0;
                same(x, y)
                    && xs.len() == ys.len()
                    && xs.iter().zip(ys).all(|((a, left), (b, right))| {
                        let mut names = self.alignment();
                        if !names.patterns(&a.pattern, &b.pattern)
                            || !names.tests(&a.guards, &b.guards, same)
                        {
                            return false;
                        }
                        let ok = same(&left.sub(&names.left), &right.sub(&names.right));
                        #[cfg(test)]
                        if ok {
                            row += 1;
                        } else if let Some((log, visit)) = parent
                            && let Some(path) = &mut log.borrow_mut().cutoff
                        {
                            path.push((visit, row));
                        }
                        ok
                    })
            }
            (At(p, is, _), At(q, js, _)) => is == js && child(p, q),
            (Rec(xs, a), Rec(ys, b)) if xs.len() == ys.len() => {
                let mut rename = Subst::new();
                for ((x, _), (y, _)) in xs.iter().zip(ys) {
                    if x != "_" {
                        rename.insert(x.clone(), T::local(y));
                    }
                }
                xs.iter()
                    .zip(ys)
                    .all(|((_, x), (_, y))| same(&x.sub(&rename), y))
                    && same(&a.sub(&rename), b)
            }
            _ => false,
        }
    }
}
fn is_refl(t: &T, n: &str) -> bool {
    matches!(&**t,Call(f,_) if f.head()==Some(n) || matches!(&**f,Instantiate(g,_) if g.head()==Some(n)))
}

// Open both binders with one new rigid local. Renaming only the
// left side to the right binder is unsound: unfolding a recursive
// call can reintroduce that binder and capture an outer argument.
// This is the named counterpart of Congruence.fresh in the replay.
struct Alignment<'a> {
    supply: &'a Cell<usize>,
    left: Subst,
    right: Subst,
}

impl Checker {
    fn alignment(&self) -> Alignment<'_> {
        Alignment {
            supply: &self.comparison_locals,
            left: Subst::new(),
            right: Subst::new(),
        }
    }

    pub(super) fn align_slots(
        &self,
        xs: &[Slot],
        ys: &[Slot],
        mut domains: impl FnMut(&T, &T) -> bool,
    ) -> Option<(Subst, Subst)> {
        (xs.len() == ys.len()).then_some(())?;
        let mut names = self.alignment();
        for (x, y) in xs.iter().zip(ys) {
            // A dependent domain sees exactly the preceding pairs.
            if !x.same_mode(y) || !domains(&x.ty.sub(&names.left), &y.ty.sub(&names.right)) {
                return None;
            }
            names.bind(&x.key, &y.key);
        }
        Some((names.left, names.right))
    }
}

impl Alignment<'_> {
    fn bind(&mut self, x: &str, y: &str) {
        if x == "_" && y == "_" {
            return;
        }
        let id = self.supply.get();
        self.supply.set(id + 1);
        let value = T::local(&format!("#compare:{id}"));
        if x != "_" {
            self.left.insert(x.to_owned(), value.clone());
        }
        if y != "_" {
            self.right.insert(y.to_owned(), value);
        }
    }

    fn tests(&mut self, xs: &[(Pat, T)], ys: &[(Pat, T)], same: impl Fn(&T, &T) -> bool) -> bool {
        xs.len() == ys.len()
            && xs.iter().zip(ys).all(|((p, x), (q, y))| {
                same(&x.sub(&self.left), &y.sub(&self.right)) && self.patterns(p, q)
            })
    }

    fn patterns(&mut self, a: &Pat, b: &Pat) -> bool {
        match (a, b) {
            (Pat::Bind(x), Pat::Bind(y)) => {
                self.bind(x, y);
                true
            }
            (Pat::Record(x, fs), Pat::Record(y, gs)) => {
                x == y
                    && fs.len() == gs.len()
                    && fs
                        .iter()
                        .zip(gs)
                        .all(|((k, x), (l, y))| k == l && self.patterns(x, y))
            }
            _ => a == b,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_reuses_heads_only_after_warmup_and_with_depth_left() {
        let checker = Checker {
            module: "#root".into(),
            ..Checker::default()
        };
        let env = Env::default();
        let cache = RefCell::new(ConversionHeads::default());
        let wrapped = || T::from(Let("b".into(), Bool(true).into(), T::local("b")));
        let exhausted = Cell::new(false);
        let cx = Conversion::new(&env, Some(&cache), &exhausted);
        let compare = |n| checker.conv(&cx, &wrapped(), &Bool(true).into(), Guard::new(n));
        for _ in 0..ConversionHeads::WARMUP {
            assert!(compare(1));
        }
        assert!(cache.borrow().entries.is_empty());
        assert!(compare(1));
        assert_eq!(cache.borrow().entries.len(), 2);
        assert!(!exhausted.get());
        assert!(!compare(0));
        assert!(exhausted.get());
        cache
            .borrow_mut()
            .pair(&wrapped(), &Bool(true).into(), |_| {
                panic!("structurally equal operands should hit")
            });
    }

    #[test]
    fn conversion_bounds_both_key_expansion_and_entry_count() {
        let mut cache = ConversionHeads {
            skipped: ConversionHeads::WARMUP,
            ..ConversionHeads::default()
        };
        let mut shared = T::local("x");
        for _ in 0..30 {
            shared = Nominal("Pair".into(), vec![shared.clone(), shared]).into();
        }
        cache.pair(&shared, &T::local("y"), Clone::clone);
        assert_eq!(cache.entries.len(), 1);
        for i in 0..ConversionHeads::MAX_ENTRIES {
            cache.pair(&Integer(i.into()).into(), &T::local("y"), Clone::clone);
        }
        assert_eq!(cache.entries.len(), ConversionHeads::MAX_ENTRIES);
    }

    #[test]
    fn recursive_heads_on_both_sides_can_descend_past_the_guard() {
        let copy = "fn copy(xs: List[Int]) -> List[Int] {
            match xs {
                List[Int].Empty {} => [],
                List[Int].Item { value: let x, rest: let tail } =>
                    List[Int].Item { value: x, rest: copy(tail) },
            }
        }";
        // The local alias forces a simultaneous substitution at every
        // comparison. Both the literal and its untouched tails stay shared.
        let prefix = "x, ".repeat(2047);
        let proof = |last| {
            let source = format!(
                "{copy}\n{}
                fn proof(x: Int, y: Int) -> (copy([{prefix}y]) ~= rebuild([{prefix}{last}])) {{
                    let xs = [{prefix}y];
                    refl(copy(xs))
                }}",
                copy.replace("copy", "rebuild")
            );
            check(&[ast::parse(&source).unwrap()])
        };
        proof("y").unwrap();
        assert_eq!(proof("x").unwrap_err().code, "type_mismatch");
    }

    #[test]
    fn growing_cyclic_facts_stop_without_proving_a_disequality() {
        let checker = Checker {
            module: "#root".into(),
            ..Checker::default()
        };
        let x = T::local("x");
        let y = T::local("y");
        let wrap = |v: &T| T::from(Record(T::named("Box"), vec![("value".into(), v.clone())]));
        let env = Env {
            facts: vec![(x.clone(), wrap(&x)), (y.clone(), wrap(&y))],
            ..Env::default()
        };
        assert_eq!(checker.compare(&env, &x, &y), Comparison::Exhausted);
        assert!(!checker.equal(&env, &x, &y));
        assert_eq!(checker.compare(&env, &x, &x), Comparison::Equal);
        assert_eq!(
            checker.compare(&Env::default(), &x, &y),
            Comparison::Mismatch
        );
    }

    #[test]
    fn a_finite_operand_can_finish_after_the_other_guard_is_spent() {
        let checker = Checker {
            module: "#root".into(),
            ..Checker::default()
        };
        let x = T::local("x");
        let next = |t| T::from(Nominal("Next".into(), vec![t]));
        let env = Env {
            facts: vec![(x.clone(), next(x.clone()))],
            ..Env::default()
        };
        let mut finite = T::named("End");
        for _ in 0..EXPANSIONS + 2 {
            finite = next(finite);
        }
        // One side keeps growing, but the last rigid tags differ.
        for (a, b) in [(&x, &finite), (&finite, &x)] {
            assert_eq!(checker.compare(&env, a, b), Comparison::Mismatch);
        }
    }

    #[test]
    fn height_counts_shared_children_without_expanding_their_tree() {
        let mut t = T::local("x");
        for _ in 0..40 {
            t = Nominal("Pair".into(), vec![t.clone(), t]).into();
        }
        let parent = T::from(Nominal("Root".into(), vec![t.clone()]));
        let measured = OnceCell::new();
        let guard = Guard::new(1).children(&parent, &t, &t, &parent, &measured);
        assert_eq!((guard.left, guard.right), (1, 0));
        assert_eq!(measured.get().unwrap().0.len(), 42);

        // Only the new root needs measuring. Its entry must not survive
        // into the parent's table, even when the shared subtree is huge.
        let child = T::from(Nominal("Other".into(), vec![t.clone()]));
        let mut fresh = Heights::default();
        assert_eq!(fresh.height(&child, guard.known), 41);
        assert_eq!(fresh.0.len(), 1);
        assert_eq!(measured.get().unwrap().0.len(), 42);
    }

    #[test]
    fn long_conversions_keep_branch_assumptions_separate() {
        let tuple = |item| [item; ConversionHeads::WARMUP + 4].join(", ");
        let proof = |expected| {
            let source = format!(
                "fn id(b: Bool) -> Bool {{ b }}
                 fn proof(b: Bool) -> Unit {{
                     if b {{
                         let yes: ({xs}) ~= ({ts}) = refl(({ts}));
                         ()
                     }} else {{
                         let no: ({xs}) ~= ({fs}) = refl(({fs}));
                         ()
                     }}
                 }}",
                xs = tuple("id(b)"),
                ts = tuple("true"),
                fs = tuple(expected),
            );
            check(&[ast::parse(&source).unwrap()])
        };
        proof("false").unwrap();
        assert_eq!(proof("true").unwrap_err().code, "type_mismatch");
    }

    #[test]
    fn head_cutoffs_are_visible_even_across_cached_fact_lookups() {
        // During checking, mutual definitions can be visible before
        // their termination certificate is established.
        let source = "fn a() -> Bool { true } fn b() -> Bool { false }";
        let mut checker =
            elaborate(World::collect(&[ast::parse(source).unwrap()]).unwrap()).unwrap();
        checker.module = "#root".into();
        let a = T::global("#root.a");
        let b = T::global("#root.b");
        let call = a.call(vec![]);
        for (name, next) in [("#root.a", &b), ("#root.b", &a)] {
            checker.image_mut().definitions.get_mut(name).unwrap().body =
                next.call(vec![]).lambda(&[]);
        }
        let env = Env::default();
        let bit = T::from(Bool(true));
        assert_eq!(checker.compare(&env, &call, &bit), Comparison::Exhausted);
        // The alias-chain bound is independent of the beta-step limit.
        checker
            .image_mut()
            .definitions
            .get_mut("#root.a")
            .unwrap()
            .body = b.clone();
        checker
            .image_mut()
            .definitions
            .get_mut("#root.b")
            .unwrap()
            .body = a.clone();
        checker.with_fact_heads(|c| {
            for _ in 0..2 {
                let exhausted = Cell::new(false);
                c.fact_head("#root", &a, &exhausted);
                assert!(exhausted.get());
            }
            assert_eq!(c.fact_heads.as_ref().unwrap().borrow().entries.len(), 1);
            assert_eq!(c.compare(&env, &a, &bit), Comparison::Exhausted);
            let exhausted = Cell::new(true);
            c.fact_head("#root", &bit, &exhausted);
            assert!(exhausted.replace(false));
            c.fact_head("#root", &bit, &exhausted);
            assert!(!exhausted.get());
        });
    }

    #[test]
    fn fact_heads_follow_publication_and_module_visibility() {
        let source = "module api { pub fn answer() -> Bool { true } }";
        let world = World::collect(&[ast::parse(source).unwrap()]).unwrap();
        let mut checker = elaborate(world).unwrap();
        let name = "#root.api.answer";
        let fact = T::global(name).call(vec![]);
        let answer = checker.image_mut().definitions.remove(name).unwrap();

        checker.with_fact_heads(|c| {
            assert_eq!(c.fact_head("#root.api", &fact, &Cell::new(false)), fact);
            c.image_mut().definitions.insert(name.into(), answer);
            assert_eq!(
                c.fact_head("#root.api", &fact, &Cell::new(false)),
                Bool(true).into()
            );
            assert_eq!(c.fact_head("#root", &fact, &Cell::new(false)), fact);
        });
    }

    #[test]
    fn nested_failure_resumes_an_empty_fact_cache() {
        let mut checker = Checker {
            module: "#root".into(),
            ..Checker::default()
        };
        let fact = T::global("#root.test").call(vec![]);
        let count = |c: &Checker| c.fact_heads.as_ref().unwrap().borrow().entries.len();
        checker.with_fact_heads(|outer| {
            outer.fact_head("", &fact, &Cell::new(false));
            let result = outer.with_fact_heads(|inner| {
                assert_eq!(count(inner), 0);
                inner.fact_head("", &fact, &Cell::new(false));
                Err::<(), _>("failed declaration")
            });
            assert!(result.is_err());
            assert_eq!(count(outer), 0);
            outer.fact_head("", &fact, &Cell::new(false));
            outer.fact_head("", &fact, &Cell::new(false));
            assert_eq!(count(outer), 1);
        });
        assert!(checker.fact_heads.is_none());
    }

    #[test]
    fn branch_facts_compare_reduced_subjects_without_leaking_evidence() {
        let proof = |subject| {
            let source = format!(
                "fn test(b: Bool) -> Bool {{ b }}
                 fn use(x: Bool, y: Bool) -> Unit {{
                     if test(x) {{
                         let a: x ~= true = refl(true);
                         let b: {subject} ~= true = refl(true);
                         ()
                     }} else {{ () }}
                 }}"
            );
            check(&[ast::parse(&source).unwrap()])
        };
        proof("x").unwrap();
        assert_eq!(proof("y").unwrap_err().code, "type_mismatch");
    }

    #[test]
    fn a_deferred_type_check_keeps_the_original_clients_scope() {
        let source = "module api {
            pub static T: Type@<0> = Int;
            pub fn local(x:T) -> T { x }
        }
        fn client(x:api.T) -> api.T { x }";
        let world = World::collect(&[ast::parse(source).unwrap()]).unwrap();
        let checker = elaborate(world).unwrap();
        let client = &checker.headers["#root.client"];
        let local = &checker.headers["#root.api.local"];
        let ty = &client.params[0].ty;
        assert_eq!(checker.reduce(&client.env, ty), *ty);
        assert_eq!(checker.reduce(&local.env, ty), T::builtin("Int"));
        assert_eq!(checker.report.image.whnf(ty), T::builtin("Int"));
    }

    #[test]
    fn reduction_projects_every_branch_and_ignores_erased_field_order() {
        let source = "type Box { pub field raw: Int; as super = raw; }
            static b = Box { raw: 2 };
            static x = if true { b } else { 0 };
            static y = match true { Bool.True {} => b, _ => 0 };
            static sum: x + y ~= 4 = refl(4);
            static d: Int.NonZero = Int.NonZero { valid: (), value: 2 };
            static div: Int.divide(8, d) ~= 4 = refl(4);
            static R = Refined[Int, _ => Int];
            static r: R = R { valid: 100, value: 2 };
            static z = if true { r } else { 0 };";
        let proof = |n| {
            let program = format!("{source} static p: z + 1 ~= {n} = refl({n});");
            check(&[ast::parse(&program).unwrap()])
        };
        proof(3).unwrap();
        assert_eq!(proof(101).unwrap_err().code, "type_mismatch");
    }

    #[test]
    fn execute_markers_survive_definitional_reduction_even_if_the_value_is_unused() {
        let image = Image::default();
        let effect = T::global("action").call(vec![]).argument(true, false);
        let body = T::from(Integer(42.into()));
        let drop = body.lambda(&[Slot::new("x", T::builtin("Int"))]);
        let call = drop.call(vec![effect.clone()]);
        let block = T::from(Let("x".into(), effect, body.clone()));
        assert_eq!(image.whnf(&call), call);
        assert_eq!(image.whnf(&block), block);
        // Even an exact match at the root or inside a consumer
        // cannot turn an executing argument into a pure value.
        let checker = Checker {
            module: "#root".into(),
            ..Checker::default()
        };
        let env = Env {
            facts: vec![(call.clone(), body.clone()), (block.clone(), body.clone())],
            ..Env::default()
        };
        let exhausted = Cell::new(false);
        let cx = Conversion::new(&env, None, &exhausted);
        let locals = Subst::new();
        for term in [&call, &block] {
            assert_eq!(&checker.reduce_in(&cx, term), term);
            let budget = checker.in_branch(&env, &locals, &exhausted);
            assert_eq!(&image.whnf_in(term, budget), term);
        }
        assert_eq!(image.whnf(&drop.call(vec![Integer(1.into()).into()])), body);
    }
}
