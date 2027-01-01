//! Project the checker observations independently of the source types.
//! A binder's position comes from its actual equation, never its spelling
//! or type. Reading a failed branch does not require a published body.
use super::super::{compare, local, project, seq};
use super::{Head, Layout, Shapes, signature::Code, syntax::Row};
use crate::{
    Checker, Env, Value,
    core::{Form, Subst, T},
};
use sporec_parser::{Item, Module};
use std::collections::BTreeMap;

#[derive(Clone, PartialEq)]
pub(super) struct Visit {
    slots: Vec<(String, T)>,
    fields: BTreeMap<String, T>,
    reductions: Vec<(T, T)>,
    facts: Vec<(T, T)>,
    term: T,
    inferred: T,
    expected: T,
    equal: bool,
}

impl Visit {
    fn application(&self) -> (&T, &[T]) {
        match &*self.term {
            Form::Call(f, xs) => (f, xs),
            _ => (&self.term, &[]),
        }
    }

    fn capture(c: &Checker, env: &Env, want: &T, v: &Value) -> Option<Self> {
        let slots: Vec<_> = local::slots(env)?
            .into_iter()
            .map(|(key, t)| (key.to_owned(), c.resolve_levels(t)))
            .collect();
        let fields = c
            .headers
            .iter()
            .filter(|(k, _)| k.starts_with("#root."))
            .filter_map(|(k, h)| Some((k.clone(), c.resolve_levels(h.result.as_ref()?))))
            .collect();
        let inferred = c.resolve_levels(&v.ty);
        let expected = c.resolve_levels(want);
        let equal = compare(c, env, &inferred, &expected)?;
        // Retain both the original term and the result of demanding a
        // transparent family at this exact branch. Abstract applications
        // and ordinary locals must retain their original spine.
        let reductions = slots
            .iter()
            .map(|(_, t)| t)
            .chain([&inferred, &expected])
            .filter(|t| matches!(&***t,Form::Call(f,_) if matches!(&**f,Form::Global(..))))
            .map(|t| (t.clone(), c.reduce(env, t)))
            .collect();
        Some(Self {
            reductions,
            slots,
            fields,
            facts: env.facts.clone(),
            term: v.term.clone(),
            inferred,
            expected,
            equal,
        })
    }
}

pub(super) fn observe<'a>(
    module: &Module,
    rows: impl Iterator<Item = &'a Row>,
    accept: bool,
) -> Option<Vec<Visit>> {
    let spans: Vec<_> = rows.flat_map(|r| r.sites.iter().copied()).collect();
    let (result, trace) = local::Trace::collect(module, spans.clone(), |_, c, env, ty, v| {
        Visit::capture(c, env, ty, v)
    });
    let failed = match result {
        Ok(_) if accept => None,
        Err(e) if !accept && e.code == "type_mismatch" && e.file.is_none_or(|f| f == 0) => {
            Some(spans.iter().position(|s| *s == e.span)?)
        }
        _ => return None,
    };
    trace.verified(failed, |v| v.equal)
}

// Resolve positions independently of the source bindings. The test of
// the first field replaces that field by all slots of its constructor.
// A nested projection is meaningful only at that exact receiver.
struct Opened<'a> {
    shape: &'a Layout<'a>,
    subject: T,
    tested: Option<(&'a Layout<'a>, T)>,
    fields: Vec<Code>,
    arity: usize,
}

impl<'a> Opened<'a> {
    fn new(shapes: Shapes<'a>, row: &Row, subject: T) -> Option<Self> {
        let shape = shapes.layouts.get(row.shape)?;
        let mut fields = vec![];
        let mut arity = 0;
        let tested = if row.tested.is_some() {
            let tag = shapes.tag(row)?;
            arity = tag.fields.len();
            fields.push(tag.construct((0..arity).map(Code::neutral).collect())?);
            let key = if matches!(shape.head, Head::Tuple) {
                "0"
            } else {
                shape.fields.first()?.0
            };
            Some((tag, subject.select(key)))
        } else {
            None
        };
        let width = arity;
        arity += shape.fields.len().checked_sub(fields.len())?;
        fields.extend((width..arity).map(Code::neutral));
        Some(Self {
            shape,
            subject,
            tested,
            fields,
            arity,
        })
    }

    fn project(&self, root: &T, key: &str) -> Option<Code> {
        if root == &self.subject {
            return self.fields.get(self.shape.index(key)?).cloned();
        }
        let (tag, actual) = self.tested.as_ref()?;
        (root == actual).then_some(Code::neutral(tag.index(key)?))
    }
}

impl Visit {
    fn rhs(&self, x: &T) -> Option<&T> {
        self.facts
            .iter()
            .rev()
            .find(|(a, _)| a == x)
            .map(|(_, b)| b)
    }

    fn declared(&self, layout: &Layout<'_>, subject: &T, ty: &T) -> Option<Vec<T>> {
        let slots = match &layout.head {
            Head::Tuple => {
                let Form::Sigma(slots) = &**ty else {
                    return None;
                };
                let mut sub = Subst::new();
                slots
                    .iter()
                    .enumerate()
                    .map(|(i, x)| {
                        let t = x.ty.sub(&sub);
                        sub.insert(x.key.clone(), subject.select(&i.to_string()));
                        t
                    })
                    .collect::<Vec<_>>()
            }
            Head::Record(n) | Head::Case(n, _) => {
                let parent = match layout.head {
                    Head::Case(..) => n.rsplit_once('.')?.0,
                    _ => n,
                };
                (ty.is(&format!("#root.{parent}")) && ty.args().is_empty()).then_some(())?;
                let owner = format!("#root.{n}");
                let sub = Subst::from([(format!("{owner}#self"), subject.clone())]);
                layout
                    .fields
                    .iter()
                    .map(|(k, _)| Some(self.fields.get(&format!("{owner}.{k}"))?.sub(&sub)))
                    .collect::<Option<_>>()?
            }
            Head::Boolean(_) => {
                ty.is("builtin.Bool").then_some(())?;
                vec![]
            }
        };
        (slots.len() == layout.fields.len()).then_some(())?;
        Some(slots)
    }
}

// The code of the whole subject is fixed by its constructor. This map
// also includes the parameters of the resolved caller and its captures.
struct Context<'a> {
    shapes: Shapes<'a>,
    opened: Opened<'a>,
    names: BTreeMap<String, Code>,
    constants: &'a [&'a str],
    types: Vec<Code>,
    reductions: &'a [(T, T)],
}

impl Context<'_> {
    fn read(&self, t: &T) -> Option<Code> {
        let t = self
            .reductions
            .iter()
            .find_map(|(a, b)| (a == t).then_some(b))
            .unwrap_or(t);
        let go = |x| self.read(x);
        Some(match &**t {
            Form::Universe(l) if l == &Default::default() => Code::TYPE,
            Form::Local(key) => self.names.get(key)?.clone(),
            Form::Select(x, k) => self.opened.project(x, &k.name)?,
            Form::Pi(xs, flow, result) if flow.is_pure() => {
                let [x] = xs.as_slice() else { return None };
                (!x.erased && !x.upper && !result.contains(&x.key)).then_some(())?;
                Code::ARROW.apply(go(&x.ty)?).apply(go(result)?)
            }
            Form::Global(n, ls) if ls.is_empty() && n == "builtin.true" => Code::Data(1),
            Form::Global(n, ls) if ls.is_empty() && n == "builtin.false" => Code::Data(0),
            Form::Bool(b) => Code::Data(usize::from(*b)),
            Form::Nominal(n, xs) if n == "builtin.Id" => {
                let [ty, x, y] = xs.as_slice() else {
                    return None;
                };
                let carrier = go(ty)?;
                let endpoint = |t| {
                    let Code::Data(k) = go(t)? else { return None };
                    (self.types.get(k.checked_sub(Code::FRESH)?)? == &carrier)
                        .then_some(Code::Data(k))
                };
                Code::ID.apply(endpoint(x)?).apply(endpoint(y)?)
            }
            Form::Nominal(n, xs) if n == "builtin.Bool" && xs.is_empty() => Code::BOOL,
            Form::Nominal(n, xs) if n == "builtin.Unit" && xs.is_empty() => Code::Unit,
            Form::Call(f, xs) => xs.iter().try_fold(go(f)?, |f, x| Some(f.apply(go(x)?)))?,
            Form::Record(tag, fields) => {
                let Form::Nominal(n, xs) = &**tag else {
                    return None;
                };
                let name = n.strip_prefix("#root.").unwrap_or(n);
                let layout = self.shapes.named(name)?;
                xs.is_empty().then_some(())?;
                let args = fields
                    .iter()
                    .enumerate()
                    .map(|(i, (n, x))| {
                        (layout.index(n)? == i).then_some(())?;
                        go(x)
                    })
                    .collect::<Option<_>>()?;
                layout.construct(args)?
            }
            Form::Let(..) if matches!(self.opened.shape.head, Head::Tuple) => {
                let input = project::tuple_view(t, self.opened.shape.fields.len())?;
                (input == &self.opened.subject
                    || matches!(&**input,Form::Record(tag, _) if tag.is("#tuple")))
                .then_some(())?;
                go(input)?
            }
            _ => return None,
        })
    }

    fn variable(&self, t: &T) -> Option<usize> {
        if let Form::Nominal(n, args) = &**t
            && args.is_empty()
        {
            let key = n.strip_prefix("builtin.")?;
            return Some(self.opened.arity + self.constants.iter().position(|name| *name == key)?);
        }
        let Form::Local(_) = &**t else { return None };
        let Code::Data(n) = self.read(t)? else {
            return None;
        };
        n.checked_sub(Code::FRESH)
    }

    fn value(&self, t: &T) -> Option<String> {
        if matches!(&**t, Form::Unit) {
            return Some("one".to_owned());
        }
        Some(format!("(neutral {})", self.variable(t)?))
    }

    fn result(&self, v: &Visit, last: bool) -> Option<String> {
        let types = format!(
            "{} {} {}",
            self.read(&v.inferred)?.concrete()?,
            self.read(&v.expected)?.concrete()?,
            v.equal
        );
        if !last {
            return Some(format!("(argument {} {types})", self.value(&v.term)?));
        }
        let (op, xs) = v.application();
        Some(format!(
            "(result {} {} {types})",
            self.value(op)?,
            seq(xs.iter().map(|x| self.value(x)))?
        ))
    }

    fn domains(&mut self, v: &Visit, ty: &T) -> Option<String> {
        // The declaration order, including omitted fields, is also
        // the scope used to check the carrier of an identity.
        let o = &self.opened;
        let slots = v.declared(o.shape, &o.subject, ty)?;
        for (i, x) in slots.iter().enumerate() {
            if i == 0
                && let Some((tag, root)) = &o.tested
            {
                (self.read(v.rhs(root)?)? == o.fields[0]).then_some(())?;
                for u in v.declared(tag, root, x)? {
                    self.types.push(self.read(&u)?);
                }
            } else {
                self.types.push(self.read(x)?);
            }
        }
        (self.types.len() == o.arity).then_some(())?;
        seq(self.types.iter().map(Code::concrete))
    }

    // Read the actual Pi in the caller's scope, before applying it.
    // The result of that application can identify two distinct binders.
    fn family_domains(&mut self, ty: &T) -> Option<Vec<Code>> {
        let Form::Pi(ps, flow, result) = &**ty else {
            return None;
        };
        (flow.is_pure() && matches!(&**result, Form::Universe(_))).then_some(())?;
        let mut types = Vec::with_capacity(ps.len());
        for (i, p) in ps.iter().enumerate() {
            (!p.erased && !p.upper).then_some(())?;
            types.push(self.read(&p.ty)?);
            self.names
                .insert(p.key.clone(), Code::Prior(i))
                .is_none()
                .then_some(())?;
        }
        for p in ps {
            self.names.remove(&p.key);
        }
        Some(types)
    }

    fn captures(&mut self, v: &Visit, bindings: &[(String, T)]) -> Option<String> {
        let o = &self.opened;
        let whole = v.rhs(&o.subject);
        let mut found = vec![];
        for (key, _) in bindings {
            let var = T::local(key);
            let value = if let Some(actual) = v.rhs(&var) {
                let Form::Select(x, proj) = &**actual else {
                    return None;
                };
                o.project(x, &proj.name)?
            } else {
                let Form::Record(_, fields) = &**whole? else {
                    return None;
                };
                o.project(&o.subject, &fields.iter().find(|(_, x)| *x == var)?.0)?
            };
            let Code::Data(slot) = value else { return None };
            let i = slot.checked_sub(Code::FRESH)?;
            self.names.insert(key.clone(), Code::neutral(i));
            found.push(i);
        }
        if !matches!(o.shape.head, Head::Record(_)) {
            (self.read(whole?)? == self.read(&o.subject)?).then_some(())?;
        }
        seq(bindings
            .iter()
            .zip(found)
            .map(|((_, ty), i)| Some(format!("((neutral {i}) , {})", self.read(ty)?.concrete()?))))
    }
}

pub(super) struct Report {
    pub(super) term: String,
    pub(super) header: Option<Vec<Code>>,
    pub(super) ok: bool,
    pub(super) operator: Option<usize>,
    pub(super) operands: Vec<usize>,
}

pub(super) fn report(
    item: &Item,
    shapes: Shapes<'_>,
    i: usize,
    row: &Row,
    visits: &[Visit],
    constants: &[&str],
    family: Option<usize>,
) -> Option<Report> {
    let v = visits.last()?;
    let n = item.generics.len();
    let outer = n + item.params.len();
    let (params, bound) = v.slots.split_at_checked(outer)?;
    let names = item
        .generics
        .iter()
        .chain(&item.params)
        .map(|x| x.name.node.as_str())
        .chain(row.bindings.iter().map(String::as_str));
    if !names
        .map(Some)
        .eq(v.slots.iter().map(|(k, _)| k.split_once('#').map(|p| p.1)))
    {
        return None;
    }
    let (key, ty) = params.get(n)?;
    let opened = Opened::new(shapes, row, T::local(key))?;
    let mut names = BTreeMap::new();
    for (j, (key, _)) in params.iter().enumerate() {
        let code = if j < n {
            Code::generic(j)
        } else if j == n {
            opened.shape.construct(opened.fields.clone())?
        } else {
            Code::neutral(opened.arity + j - n - 1)
        };
        names.insert(key.clone(), code);
    }
    let mut ctx = Context {
        shapes,
        opened,
        names,
        types: vec![],
        constants,
        reductions: &v.reductions,
    };
    let domains = ctx.domains(v, ty)?;
    let header = match family {
        Some(j) if j < n => Some(ctx.family_domains(&params[j].1)?),
        Some(_) => return None,
        None => None,
    };
    let locals = ctx.captures(v, bound)?;
    let checks = seq(visits.iter().enumerate().map(|(j, q)| {
        (q.slots == v.slots && q.facts == v.facts).then_some(())?;
        ctx.result(q, j + 1 == row.sites.len())
    }))?;
    let ok = v.equal;
    let input = ctx.read(&ctx.opened.subject)?.concrete()?;
    let term = format!("(report ({i} ∷ []) {input} {domains} {locals} {checks} {ok})");
    let (op, xs) = v.application();
    Some(Report {
        term,
        header,
        ok,
        operator: ctx.variable(op),
        operands: xs.iter().map(|x| ctx.variable(x)).collect::<Option<_>>()?,
    })
}

#[test]
fn the_same_type_argument_can_fill_two_distinct_binders() {
    let check = |binder| {
        let m = sporec_parser::parse(&format!(
            "fn@<u> apply[C: (A: Type@<0>, B: Type@<0>, a: {binder}) -> Type@<u>](
                 p: (T: Type@<0>, : T),
                 k: (T: Type@<0>, x: T) -> C(T, T, x)
             ) -> C(p.0, p.0, p.1) {{
                 match p {{ (let T, let v) => k(T, v) }}
             }}"
        ))
        .unwrap();
        let item = &m.items[0];
        let layouts = Layout::read(&[], item.params[0].ty.as_ref().unwrap()).unwrap();
        let shapes = Shapes {
            layouts: &layouts,
            tags: &[],
        };
        let body = super::Body::read(item, shapes, &[]).unwrap();
        let visits = observe(&m, body.rows.iter(), true).unwrap();
        report(item, shapes, 0, &body.rows[0], &visits, &[], Some(0)).unwrap()
    };
    let a = check("A");
    let b = check("B");
    assert_eq!(a.term, b.term);
    assert_eq!(a.header.unwrap(), [Code::TYPE, Code::TYPE, Code::Prior(0)]);
    assert_eq!(b.header.unwrap(), [Code::TYPE, Code::TYPE, Code::Prior(1)]);
}

#[test]
fn evidence_uses_the_checked_receiver_and_slot_even_for_equal_domains() {
    let m = sporec_parser::parse(
        "type Pair { pub field x: Bool; pub field y: Bool; }
         fn pick(p: Pair) -> Bool { match p { Pair { y: let v, ... } => v } }",
    )
    .unwrap();
    let (item, items) = m.items.split_last().unwrap();
    let layouts = Layout::read(items, item.params[0].ty.as_ref().unwrap()).unwrap();
    let shapes = Shapes {
        layouts: &layouts,
        tags: &[],
    };
    let body = super::Body::read(item, shapes, &[]).unwrap();
    let mut visits = observe(&m, body.rows.iter(), true).unwrap();
    let read = |vs: &[Visit]| report(item, shapes, 0, &body.rows[0], vs, &[], None);
    let original = read(&visits).unwrap().term;
    let subject = T::local(&visits[0].slots[0].0);
    let key = T::local(&visits[0].slots[1].0);
    let index = visits[0]
        .facts
        .iter()
        .rposition(|(lhs, _)| lhs == &key)
        .unwrap();
    visits[0].facts[index].1 = subject.select("x");
    assert_ne!(read(&visits).unwrap().term, original);
    visits[0].facts[index].1 = T::local("other").select("y");
    assert!(read(&visits).is_none());
    visits[0].facts.remove(index);
    assert!(read(&visits).is_none());
}
