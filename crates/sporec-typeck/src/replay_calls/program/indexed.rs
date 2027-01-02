//! A checked family may depend on the selected index and on every
//! preceding field. Validate the telescope in source, in the live
//! header, and again in the published definition on acceptance.
pub(super) mod block;
mod continuation;
mod spine;
mod syntax;
use super::{Endpoints, Probe, Source, compare, recursion, seq, types::Types};
use crate::{
    Checker, Env, Value,
    core::{Form, Height, Slot, Subst, T, bind},
};
pub(super) use continuation::{Continuation, ReturnState, Stack};
use spine::{Body, Operation, Scope};
pub(super) use spine::{Families, Operand, Transfer};
use sporec_parser::Expr;
use std::cell::RefCell;

// Family and field ordinals are read from the synthesized type.
// Do not regenerate the application by counting successful checks.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Parameter {
    pub(super) family: usize,
    pub(super) fields: Vec<Operand>,
    pub(super) equal: bool,
    pub(super) same_family_and_fields: bool,
}

#[derive(Clone)]
pub(super) struct Indexed {
    pub(super) sum: Option<block::Sum>,
    pub(super) branching: bool,
    output: Expr,
    owner: String,
    families: Vec<(String, Height)>,
    fields: Vec<String>,
    functions: Vec<String>,
    result_arity: usize,
    ops: Vec<Operation>,
    levels: Vec<String>,
    domains: Vec<Expr>,
    pub(super) indices: Vec<Expr>,
}

// Both groups are filled in order by actual pre-expect hooks.
#[derive(Default)]
pub(super) struct Actuals {
    pub(super) hidden: Vec<T>,
    pub(super) explicit: Vec<T>,
    pending: Option<(T, T)>,
}

impl Actuals {
    // expect solves universe variables after the observation. Compare
    // the preceding target as soon as the next argument is visited.
    fn check_previous(&self, c: &Checker, env: &Env) -> Option<()> {
        if let Some((declared, target)) = &self.pending {
            compare(c, env, declared, &c.resolve_levels(target))?.then_some(())?;
        }
        Some(())
    }
}

// Keep the actual arguments for the next call. Its result may have
// different field indices under the same leading data index.
pub(super) struct Response {
    substitution: Subst,
    pub(super) leading: T,
    indices: Vec<Operand>,
    pub(super) value: Option<Operand>,
}

#[derive(Clone, Copy)]
pub(super) struct Callee<'a> {
    source: &'a Indexed,
    families: &'a [Slot],
    fields: &'a [Slot],
    functions: &'a [Slot],
    params: &'a [Slot],
    result: &'a T,
    formals: &'a [Slot],
    goal: &'a T,
    domain: &'a T,
}

fn application<'a>(t: &'a T, head: &Slot, fields: &[Slot]) -> Option<&'a T> {
    let Form::Call(f, xs) = &**t else { return None };
    let (index, args) = xs.split_first()?;
    (f == &head.term() && args.iter().cloned().eq(fields.iter().map(Slot::term))).then_some(index)
}

fn pi(t: &T) -> Option<(&[Slot], &T)> {
    let Form::Pi(xs, purity, result) = &**t else {
        return None;
    };
    (purity.is_pure() && xs.iter().all(|s| !s.upper && !s.erased)).then_some((xs, result))
}

// The domains of the ith family and of k itself have this shape.
// Compare keys in each binder's own scope, even for equal types.
fn parameters<'a>(
    f: &'a Slot,
    families: &[&Slot],
    domain: &T,
) -> Option<(&'a Slot, &'a [Slot], &'a T)> {
    let (params, result) = pi(&f.ty)?;
    let (i, fields) = params.split_first()?;
    (&i.ty == domain && fields.len() == families.len()).then_some(())?;
    for (j, (x, g)) in fields.iter().zip(families).enumerate() {
        let count = pi(&g.ty)?.0.len().checked_sub(1)?;
        let prefix = fields.get(..j)?.get(..count)?;
        (application(&x.ty, g, prefix)? == &i.term()).then_some(())?;
    }
    Some((i, fields, result))
}

fn named(slot: &Slot, name: &str) -> bool {
    !slot.upper && !slot.erased && slot.key.split_once('#').is_some_and(|(_, n)| n == name)
}

fn scope<'a>(fields: &'a [Slot], functions: &'a [Slot]) -> Scope<'a> {
    Scope {
        fields: fields.iter().map(|s| s.key.as_str()).collect(),
        functions: functions.iter().map(|s| s.key.as_str()).collect(),
    }
}

fn output<'a>(
    ty: &'a T,
    family: &Slot,
    fields: &[Slot],
    functions: &[Slot],
    indices: &[Operand],
) -> Option<&'a T> {
    let Form::Call(f, xs) = &**ty else {
        return None;
    };
    let (index, args) = xs.split_first()?;
    (f == &family.term() && scope(fields, functions).indices(args, |x| x == index)? == indices)
        .then_some(index)
}

impl Indexed {
    pub(super) fn payload<'t>(&self, ty: &'t T) -> Option<&'t T> {
        match &self.sum {
            None => Some(ty),
            Some(sum) => sum.payload(ty),
        }
    }

    pub(super) fn mode(&self) -> &'static str {
        if self.sum.is_some() {
            "Branch.optional"
        } else {
            "Branch.direct"
        }
    }

    pub(super) fn count(&self) -> usize {
        self.fields.len()
    }

    // Include the leading index, then pad every closure to the
    // widest prefix bound by a family or an operation.
    pub(super) fn closure_inputs(&self) -> usize {
        self.ops
            .iter()
            .fold(self.families.len(), |n, op| n.max(1 + op.profile.len()))
    }

    pub(super) fn domain(&self) -> &Expr {
        &self.domains[0]
    }
    pub(super) fn carrier(&self, schema: &Types, ty: &T) -> Option<String> {
        for d in &self.domains {
            schema.annotated(d, ty)?;
        }
        schema.carrier(ty)
    }

    fn levels(&self) -> Vec<T> {
        self.levels
            .iter()
            .map(|l| T::from(Form::Universe(Height::variable(l))))
            .collect()
    }

    pub(super) fn callback(&self) -> &str {
        self.functions
            .last()
            .expect("indexed declaration has a callback")
    }

    pub(super) fn width(&self) -> usize {
        self.count() + self.ops.len()
    }

    pub(super) fn unchanged(&self, actual: &Operand) -> Option<()> {
        (*actual
            == Operand::Use(
                self.ops.len().checked_sub(1)?,
                (0..self.count()).map(Operand::Arg).collect(),
            ))
        .then_some(())
    }

    pub(super) fn standard(&self) -> bool {
        matches!(self.ops.as_slice(), [k] if k.indices.iter().enumerate().all(|(j,t)| *t==Operand::Arg(j)))
            && self.result_arity == self.count()
            && self.families.len() == self.count() + 1
    }

    pub(super) fn signature_code(&self) -> Option<String> {
        let (k, ops) = self.ops.split_last()?;
        let r = self.result_arity;
        let header = match self.families.len().checked_sub(self.count() + 1)? {
            0 => format!("O.signature fieldCount {r}"),
            extra => format!("O.telescope fieldCount {r} {extra}"),
        };
        Some(format!(
            "({header} {} {})",
            seq(ops.iter().map(Operation::code))?,
            seq(k.indices.iter().map(Operand::code))?
        ))
    }

    fn signature<'a>(
        &'a self,
        gs: &'a [Slot],
        params: &'a [Slot],
        result: &'a T,
    ) -> Option<Callee<'a>> {
        let prior = gs.get(..self.count())?;
        let family = gs.get(self.count())?;
        let (formals, tail) = params.split_at_checked(params.len().checked_sub(self.width())?)?;
        let (fields, functions) = tail.split_at_checked(self.count())?;
        (gs.len() == self.families.len()).then_some(())?;
        let domain = &pi(&gs.first()?.ty)?.0.first()?.ty;
        for (j, (g, (name, level))) in gs.iter().zip(&self.families).enumerate() {
            let args = if j == self.count() {
                prior.get(..self.result_arity)?
            } else {
                &gs[..j]
            };
            let (_, _, u) = parameters(g, &args.iter().collect::<Vec<_>>(), domain)?;
            (named(g, name) && matches!(&**u,Form::Universe(l) if l==level)).then_some(())?;
        }
        for (j, (f, op)) in functions.iter().zip(&self.ops).enumerate() {
            let fields = op
                .profile
                .iter()
                .map(|i| gs.get(*i))
                .collect::<Option<Vec<_>>>()?;
            let (i, xs, ty) = parameters(f, &fields, domain)?;
            (named(f, &self.functions[j])
                && output(ty, gs.get(op.family)?, xs, &functions[..j], &op.indices)? == &i.term())
                .then_some(())?;
        }
        let payload = self.payload(result)?;
        let goal = output(
            payload,
            family,
            fields,
            functions,
            &self.ops.last()?.indices,
        )?;
        for (j, (p, g)) in fields.iter().zip(prior).enumerate() {
            (named(p, &self.fields[j]) && application(&p.ty, g, &fields[..j])? == goal)
                .then_some(())?;
        }
        Some(Callee {
            source: self,
            families: gs,
            fields,
            functions,
            params,
            result,
            formals,
            goal,
            domain,
        })
    }

    pub(super) fn header<'a>(&'a self, c: &'a Checker) -> Option<Callee<'a>> {
        let h = c.headers.get(&self.owner)?;
        self.signature(&h.generics, &h.params, h.result.as_ref()?)
    }

    pub(super) fn accepted(&self, c: Checker, source: &Source) -> Option<Endpoints> {
        let def = c.report.image.definitions.get(&self.owner)?;
        let (Form::Forall(gs, ty), Form::Lambda(fs, value)) = (&*def.ty, &*def.body) else {
            return None;
        };
        let (params, result) = pi(ty)?;
        let Form::Lambda(xs, body) = &**value else {
            return None;
        };
        (def.levels == self.levels && fs == gs && xs == params).then_some(())?;
        let caller = self.signature(gs, params, result)?;
        let z = source.indexed_return(caller, body, |_, _, index| Some(index))?;
        // Keep the checked terminal call intact behind the tag. Taking
        // the head of this pair selects the branch without forcing it.
        let selector = if self.branching || source.leaves.iter().any(|l| l.post.is_some()) {
            Some(source.indexed_return(caller, body, |i, call, _| Some(block::tagged(i, call)))?)
        } else {
            None
        };
        Some(Endpoints {
            slots: caller.formals.to_vec(),
            ty: caller.domain.clone(),
            terms: [caller.goal.clone(), caller.goal.clone(), z],
            selector,
            checker: c,
        })
    }

    pub(super) fn delivered(
        &self,
        run: &Probe<'_>,
        mut values: Vec<T>,
        goal: &T,
    ) -> Option<Response> {
        let c = &run.ends.checker;
        let actual = self.header(c)?;
        values.extend(actual.fields.iter().chain(actual.functions).map(Slot::term));
        let call = T::from(Form::Global(self.owner.clone(), self.levels()))
            .instantiate(actual.families.iter().map(Slot::term).collect())
            .call(values);
        actual.response(run, goal, &call)
    }
}

impl<'a> Callee<'a> {
    pub(super) fn abstracted(&self) -> impl Iterator<Item = &'a Slot> {
        self.families
            .iter()
            .chain(self.fields)
            .chain(self.functions)
    }

    pub(super) fn leading(&self) -> &'a T {
        self.goal
    }

    pub(super) fn output(&self) -> Option<&'a T> {
        self.source.payload(self.result)
    }

    pub(super) fn constructor(
        &self,
        c: &Checker,
        env: &Env,
        ty: &T,
        v: &Value,
        some: bool,
    ) -> Option<()> {
        let (target, payload) = self.source.sum.as_ref()?.fields(&v.term)?;
        (some == payload.is_some()
            && compare(c, env, target, self.output()?)?
            && compare(c, env, self.result, ty)?
            && c.compatible(env, &v.ty, ty))
        .then_some(())
    }

    pub(super) fn data_count(&self) -> usize {
        self.formals.len()
    }

    fn callback(&self) -> &'a Slot {
        self.functions
            .last()
            .expect("indexed declaration has a callback")
    }

    // Force beta redexes down to the actual rigid head. Check every
    // nested leading index against the same result independently.
    fn read(&self, c: &Checker, env: &Env, goal: &T, t: &T) -> Option<Operand> {
        self.read_at(c, env, goal, t, &[])
    }

    fn read_at(
        &self,
        c: &Checker,
        env: &Env,
        goal: &T,
        t: &T,
        bound: &[(T, &Operand)],
    ) -> Option<Operand> {
        if let Some((_, operand)) = bound.iter().find(|(key, _)| key == t) {
            return Some((*operand).clone());
        }
        // A rigid head is already the source operand. Forcing its
        // arguments here could rewrite an open index with branch facts.
        // Compare each index in the branch and force only actual redexes.
        let reduced;
        let term = match &**t {
            Form::Local(_) => t,
            Form::Call(f, _) if matches!(&**f, Form::Local(_)) => t,
            _ => {
                reduced = c.observe_head(env, t, &RefCell::default())?;
                &reduced
            }
        };
        if let Some(i) = self.fields.iter().position(|p| p.term() == *term) {
            return Some(Operand::Arg(i));
        }
        let Form::Call(f, args) = &**term else {
            return None;
        };
        let j = self.functions.iter().position(|p| p.term() == *f)?;
        let (i, xs) = args.split_first()?;
        (compare(c, env, i, goal)? && xs.len() == self.source.ops.get(j)?.profile.len())
            .then_some(())?;
        Some(Operand::Use(
            j,
            xs.iter()
                .map(|x| self.read_at(c, env, goal, x, bound))
                .collect::<Option<_>>()?,
        ))
    }

    fn invocation<'t>(&self, value: &'t T) -> Option<(&'t [T], &'t [T])> {
        let Form::Call(fun, args) = &**value else {
            return None;
        };
        let Form::Instantiate(target, hidden) = &**fun else {
            return None;
        };
        let Form::Global(q, levels) = &**target else {
            return None;
        };
        (q == &self.source.owner && levels == &self.source.levels()).then_some((hidden, args))
    }

    fn substitution(&self, hidden: &[T], args: &[T]) -> Option<Subst> {
        let mut sub = recursion::specialize(self.params, args)?;
        sub.extend(recursion::specialize(self.families, hidden)?);
        Some(sub)
    }

    // Reconstruct an application from the same positional syntax Agda
    // receives. A completed result cannot depend on an unfilled slot.
    fn apply_at(&self, goal: &T, f: &Slot, args: &[Operand]) -> Option<T> {
        let mut xs = Vec::with_capacity(args.len() + 1);
        xs.push(goal.clone());
        for arg in args {
            xs.push(match arg {
                Operand::Arg(i) => self.fields.get(*i)?.term(),
                Operand::Saved(_) => return None,
                Operand::Use(i, ts) => self.apply_at(goal, self.functions.get(*i)?, ts)?,
            });
        }
        Some(f.term().call(xs))
    }

    // Each projection must convert back to the original call and its
    // declared type, in both directions. This also checks a child whose
    // value the caller discards before producing the final result.
    fn response(&self, run: &Probe<'_>, goal: &T, call: &T) -> Option<Response> {
        let c = &run.ends.checker;
        let (hidden, args) = self.invocation(call)?;
        let substitution = self.substitution(hidden, args)?;
        let declared = self.result.sub(&substitution);
        let ty = c.observe_head(
            run.env,
            self.source.payload(&declared)?,
            &RefCell::default(),
        )?;
        let (family, index, indices) = self.projected(c, run.env, &ty, &[])?;
        (family == self.fields.len() && run.compare(goal, &index)?).then_some(())?;
        let target = self.apply_at(goal, self.families.get(family)?, &indices)?;
        let head = c.observe_head(run.env, call, &RefCell::default())?;
        let (ty, payload) = if let Some(sum) = &self.source.sum {
            let (observed, payload) = sum.fields(&head)?;
            run.compare(observed, &target)?.then_some(())?;
            (sum.carrier(c, &declared, target.clone()), payload)
        } else {
            (target.clone(), Some(&head))
        };
        run.compare(&declared, &ty)?.then_some(())?;
        let mut leading = index;
        let value = if let Some(x) = payload {
            let reduced = c.observe_head(run.env, x, &RefCell::default())?;
            // A supplied callback may itself return a captured field.
            if let Form::Call(_, actual) = &*reduced {
                leading = actual.first()?.clone();
            }
            Some(self.read(c, run.env, goal, x)?)
        } else {
            None
        };
        let reconstructed = match &value {
            Some(Operand::Use(i, ts)) => Some(self.apply_at(goal, self.functions.get(*i)?, ts)?),
            Some(Operand::Arg(i)) => Some(self.fields.get(*i)?.term()),
            Some(Operand::Saved(_)) => return None,
            None => None,
        };
        let term = if let Some(sum) = &self.source.sum {
            sum.wrap(c, &declared, target, reconstructed)
        } else {
            reconstructed?
        };
        run.compare(call, &term)?.then_some(())?;
        Some(Response {
            substitution,
            leading,
            indices,
            value,
        })
    }

    pub(super) fn child(&self, run: &Probe<'_>, goal: &T, call: &T) -> Option<(Subst, String)> {
        let response = self.response(run, goal, call)?;
        let indices = seq(response.indices.iter().map(Operand::code))?;
        let value = response.value?.code()?;
        Some((response.substitution, format!("({indices} , {value})")))
    }

    pub(super) fn index(
        &self,
        value: &T,
        transfer: Option<&Transfer>,
    ) -> Option<(Option<Vec<T>>, T)> {
        let Some(written) = transfer else {
            return Some((
                None,
                application(value, self.callback(), self.fields)?.clone(),
            ));
        };
        let (hidden, args) = self.invocation(value)?;
        let families = self.reindex(hidden)?;
        let (xs, rest) = args.split_at_checked(self.formals.len())?;
        let goal = if families.constant() {
            self.goal.clone()
        } else {
            self.goal.sub(&recursion::specialize(self.formals, xs)?)
        };
        let observed =
            scope(self.fields, self.functions).transfer(families, &goal, rest, &self.source.ops)?;
        (&observed == written).then_some((Some(xs.to_vec()), goal))
    }

    fn reindex(&self, hidden: &[T]) -> Option<Families> {
        scope(self.fields, self.functions).families(
            hidden,
            self.families.iter().map(|s| s.key.as_str()),
            self.source.result_arity,
            self.goal,
        )
    }

    pub(super) fn implicit(
        &self,
        c: &Checker,
        env: &Env,
        site: &Transfer,
        actual: &mut Actuals,
        expected: &T,
        v: &Value,
    ) -> Option<bool> {
        actual.check_previous(c, env)?;
        let j = actual.hidden.len();
        let slot = self.families.get(j)?;
        let arity = if j == self.fields.len() {
            self.source.result_arity
        } else {
            j
        };
        let observed =
            scope(self.fields, self.functions).family(&v.term, &slot.key, arity, self.goal)?;
        site.families.matches(j, observed).then_some(())?;
        let declared = slot.ty.sub(&bind(&self.families[..j], &actual.hidden));
        if let Form::Lambda(xs, _) = &*v.term {
            (xs == pi(&v.ty)?.0).then_some(())?;
        }
        let equal = compare(c, env, &declared, &v.ty)?;
        if !equal {
            // A failed domain leaves the output universe unsolved.
            // Check the entire dependent domain against the live one
            // and isolate its mismatch from that unsolved variable.
            let (inputs, goal) = pi(expected)?;
            let (_, end) = pi(&declared)?;
            (matches!(&**goal, Form::Universe(_))
                && matches!(&**end, Form::Universe(_))
                && pi(&v.ty)?.1 == end)
                .then_some(())?;
            let target = T::from(Form::Pi(inputs.to_vec(), Default::default(), end.clone()));
            (compare(c, env, &declared, &target)? && !compare(c, env, &v.ty, &target)?)
                .then_some(())?;
        }
        actual.pending = Some((declared, expected.clone()));
        actual.hidden.push(v.term.clone());
        Some(equal)
    }

    // Expose exactly the family application. Its arguments still
    // belong to the live branch, where comparison may use local facts.
    fn expose(ty: &T) -> Option<T> {
        let Form::Call(f, xs) = &**ty else {
            return None;
        };
        match &**f {
            Form::Local(_) => Some(ty.clone()),
            Form::Lambda(params, body) => Some(body.sub(&recursion::specialize(params, xs)?)),
            _ => None,
        }
    }

    fn projected(
        &self,
        c: &Checker,
        env: &Env,
        ty: &T,
        bound: &[(T, &Operand)],
    ) -> Option<(usize, T, Vec<Operand>)> {
        let Form::Call(f, xs) = &*Self::expose(ty)? else {
            return None;
        };
        let (index, args) = xs.split_first()?;
        let family = self.families.iter().position(|s| s.term() == *f)?;
        let fields = args
            .iter()
            .map(|x| self.read_at(c, env, index, x, bound))
            .collect::<Option<_>>()?;
        Some((family, index.clone(), fields))
    }

    pub(super) fn classified(
        &self,
        c: &Checker,
        env: &Env,
        v: &Value,
        expected: &T,
        bound: &[(T, &Operand)],
    ) -> Option<(Parameter, usize)> {
        let (family, index, fields) = self.projected(c, env, &v.ty, bound)?;
        let (wanted, goal, target) = self.projected(c, env, expected, bound)?;
        let equal = compare(c, env, &v.ty, expected)?;
        // A rigid dependent application agrees exactly when the family,
        // leading index and all normalized arguments agree.
        let same_family_and_fields = family == wanted && fields == target;
        let same_index = family == wanted && compare(c, env, &index, &goal)?;
        (equal == (same_family_and_fields && same_index)).then_some(())?;
        Some((
            Parameter {
                family,
                fields,
                equal,
                same_family_and_fields,
            },
            wanted,
        ))
    }

    fn family(
        &self,
        c: &Checker,
        env: &Env,
        v: &Value,
        expected: &T,
        j: usize,
    ) -> Option<Parameter> {
        let (value, wanted) = self.classified(c, env, v, expected, &[])?;
        (value.family == j && wanted == j).then_some(value)
    }

    fn expected(&self, site: Option<&Transfer>, actual: &Actuals) -> Option<(usize, T)> {
        let (params, inputs) = if site.is_some() {
            (self.params, self.formals.len())
        } else {
            (pi(&self.callback().ty)?.0, 1)
        };
        let j = actual.explicit.len();
        let slot = params.get(j)?;
        let mut sub = bind(&params[..j], &actual.explicit);
        if site.is_some() {
            sub.extend(recursion::specialize(self.families, &actual.hidden)?);
        }
        Some((inputs, slot.ty.sub(&sub)))
    }

    // A rejected lambda stops inside its body. Read the actual inner
    // bindings in insertion order and independently instantiate each
    // domain and the codomain. No completed lambda exists in that case.
    pub(super) fn inside(
        &self,
        c: &Checker,
        env: &Env,
        site: &Transfer,
        args: &Actuals,
        scope_slots: &mut Vec<(&str, &T)>,
        (expected, v): (&T, &Value),
    ) -> Option<bool> {
        let (inputs, ty) = self.expected(Some(site), args)?;
        let k = args
            .explicit
            .len()
            .checked_sub(inputs + self.fields.len())?;
        let op = self.source.ops.get(k)?;
        let (slots, output) = pi(&ty)?;
        let split = scope_slots.len().checked_sub(slots.len())?;
        let names = scope_slots.split_off(split);
        let mut rename = Subst::new();
        for (slot, (key, domain)) in slots.iter().zip(&names) {
            compare(c, env, &slot.ty.sub(&rename), domain)?.then_some(())?;
            if slot.key != "_" {
                rename.insert(slot.key.clone(), T::local(key));
            }
        }
        compare(c, env, &output.sub(&rename), expected)?.then_some(())?;
        let names = names.iter().map(|(k, _)| *k).collect::<Vec<_>>();
        let actual = scope(self.fields, self.functions).lambda(
            &names,
            &v.term,
            op.profile.len(),
            site.families.constant().then_some(self.goal),
        )?;
        (&actual == site.functions.get(k)?).then_some(())?;
        compare(c, env, &v.ty, expected)
    }

    // Each operand is observed *before* expect. Rebuild the domain
    // independently from the earlier checked terms, including the
    // preceding functions in an operation's codomain.
    pub(super) fn observe(
        &self,
        c: &Checker,
        env: &Env,
        site: Option<&Transfer>,
        args: &Actuals,
        expected: &T,
        v: &Value,
    ) -> Option<(bool, Option<Parameter>)> {
        let j = args.explicit.len();
        if site.is_some() && j == 0 {
            args.check_previous(c, env)?;
        }
        let (inputs, ty) = self.expected(site, args)?;
        (ty == *expected || compare(c, env, &ty, expected)?).then_some(())?;
        if j < inputs {
            // A constructor such as List.Item can inhabit the declared
            // List domain by the same inclusion used by Checker::expect.
            // The final call below still has to retain this exact term.
            return c.compatible(env, &v.ty, expected).then_some((true, None));
        }
        let i = j - inputs;
        if i < self.fields.len() {
            // Also compare the *written* operand here: a later type
            // error may prevent the checker from constructing the call.
            let value = self.read(c, env, self.goal, &v.term)?;
            if let Some(change) = site {
                (&value == change.fields.get(i)?).then_some(())?;
            } else {
                (value == Operand::Arg(i)).then_some(())?;
            }
            // The expected family is fixed by this slot. A rejected
            // operand may synthesize a different family entirely.
            let (parameter, wanted) = self.classified(c, env, v, expected, &[])?;
            (wanted == i).then_some(())?;
            return Some((parameter.equal, Some(parameter)));
        }
        let k = i - self.fields.len();
        let op = self.source.ops.get(k)?;
        let actual = scope(self.fields, self.functions).body(
            &v.term,
            op.profile.len(),
            site?.families.constant().then_some(self.goal),
        )?;
        if matches!(actual, Body::Lambda(_)) {
            let Form::Lambda(slots, _) = &*v.term else {
                return None;
            };
            (slots == pi(&v.ty)?.0).then_some(())?;
        }
        (&actual == site?.functions.get(k)?).then_some(())?;
        Some((compare(c, env, &v.ty, expected)?, None))
    }

    pub(super) fn forward(
        &self,
        c: &Checker,
        env: &Env,
        v: &Value,
        expected: &T,
    ) -> Option<Parameter> {
        compare(c, env, expected, self.result)?.then_some(())?;
        let inner = Value::new(v.term.clone(), self.source.payload(&v.ty)?.clone());
        let p = self.family(c, env, &inner, self.output()?, self.fields.len())?;
        (p.equal == compare(c, env, &v.ty, expected)?).then_some(p)
    }

    pub(super) fn result(
        &self,
        c: &Checker,
        env: &Env,
        site: Option<&Transfer>,
        args: &Actuals,
        expected: Option<&T>,
        v: &Value,
    ) -> Option<(Option<Vec<T>>, Parameter)> {
        let resolved = c.resolve_levels(&v.term);
        let Form::Call(fun, supplied) = &*resolved else {
            return None;
        };
        if site.is_some() {
            let Form::Instantiate(_, hidden) = &**fun else {
                return None;
            };
            hidden
                .iter()
                .cloned()
                .eq(args.hidden.iter().map(|t| c.resolve_levels(t)))
                .then_some(())?;
        }
        supplied
            .iter()
            .cloned()
            .eq(args.explicit.iter().map(|t| c.resolve_levels(t)))
            .then_some(())?;
        let (data, index) = self.index(&resolved, site)?;
        let payload = self.source.payload(&v.ty)?;
        let Form::Call(_, xs) = &*Self::expose(payload)? else {
            return None;
        };
        (xs.first()? == &index).then_some(())?;
        // Reconstruct the child type from both groups, even without
        // a target. Imposing the caller's motive here would lose the
        // very difference the continuation is meant to eliminate.
        let declared = if site.is_some() {
            self.result.sub(&self.substitution(&args.hidden, supplied)?)
        } else {
            let (ps, out) = pi(&self.callback().ty)?;
            out.sub(&recursion::specialize(ps, supplied)?)
        };
        compare(c, env, &declared, &v.ty)?.then_some(())?;
        if let Some(target) = expected {
            compare(c, env, self.result, target)?.then_some(())?;
        }
        // A child used in a return block contributes to the very
        // same leading fibre. Check this even when no field mentions it.
        if self.source.branching {
            compare(c, env, &index, self.goal)?.then_some(())?;
        }
        let parameter = if self.source.sum.is_some() {
            if let Some(target) = expected {
                self.forward(c, env, v, target)?
            } else {
                let inner = Value::new(v.term.clone(), payload.clone());
                self.family(
                    c,
                    env,
                    &inner,
                    self.source.payload(&declared)?,
                    self.fields.len(),
                )?
            }
        } else {
            self.family(c, env, v, expected.unwrap_or(&declared), self.fields.len())?
        };
        Some((data, parameter))
    }
}

// Both levels of the result consume the same checked conversion.
pub(super) const KERNEL: &str =
    "  module Result = Family.Application using (call; computes; module After)
  module Branch = Family.AtSite.Indexed using (call; computes)
  module Suffix = Family.WithFields fieldCount refl using (module Bind; module Supply; checked-fields)
";
