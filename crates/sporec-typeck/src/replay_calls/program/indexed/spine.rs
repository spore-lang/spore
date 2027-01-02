//! Read the same fibre expressions from written names and checked
//! keys. Only positional data crosses the boundary to Agda. Every
//! application checks its leading index *before* projecting the tail.
use super::super::{bare, seq};
use super::{Form, T};
use sporec_parser::{Expr, Term};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) enum Operand {
    Arg(usize),
    Saved(usize),
    Use(usize, Vec<Self>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) enum Body {
    Reference(usize),
    Lambda(Operand),
}

// All family arguments use the same leading index. Each can
// independently recompute the field prefix supplied to that family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Pull {
    Inherit,
    Constant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) enum FamilyBody {
    Named(usize),
    Computed(Vec<Operand>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) enum Families {
    Retain,
    Reindex(Pull, Vec<FamilyBody>),
}

impl Families {
    pub(super) fn matches(&self, i: usize, (a, row): (Pull, FamilyBody)) -> bool {
        match self {
            Self::Retain => matches!(row, FamilyBody::Named(_)),
            Self::Reindex(b, rows) => a == *b && rows.get(i) == Some(&row),
        }
    }

    pub(in super::super) fn constant(&self) -> bool {
        matches!(self, Self::Reindex(Pull::Constant, _))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) struct Transfer {
    pub(super) families: Families,
    pub(in super::super) fields: Vec<Operand>,
    pub(in super::super) functions: Vec<Body>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Operation {
    pub(super) profile: Vec<usize>,
    pub(super) family: usize,
    pub(super) indices: Vec<Operand>,
}

impl Operand {
    pub(in super::super) fn code(&self) -> Option<String> {
        Some(match self {
            Self::Arg(j) => format!("(O.arg {j})"),
            Self::Saved(j) => format!("(O.saved {j})"),
            Self::Use(j, ts) => format!("(O.use {j} {})", seq(ts.iter().map(Self::code))?),
        })
    }
}

impl Operation {
    pub(super) fn code(&self) -> Option<String> {
        let arity = self.profile.len();
        let head = if self.profile.iter().copied().eq(0..arity) {
            "O.op".to_owned()
        } else {
            let order = seq(self.profile.iter().map(|i| Some(i.to_string())))?;
            format!("O.declared-op (O.listed {order})")
        };
        Some(format!(
            "({head} {arity} {} {})",
            self.family,
            seq(self.indices.iter().map(Operand::code))?
        ))
    }
}

impl Transfer {
    pub(in super::super) fn identity(&self) -> bool {
        self.families == Families::Retain
            && self
                .fields
                .iter()
                .enumerate()
                .all(|(j, x)| *x == Operand::Arg(j))
            && self
                .functions
                .iter()
                .enumerate()
                .all(|(j, f)| *f == Body::Reference(j))
    }

    fn substitution(&self) -> Option<(String, String, String)> {
        let fields = seq(self.fields.iter().map(Operand::code))?;
        let functions = seq(self.functions.iter().map(|body| match body {
            Body::Reference(j) => Some(format!("(O.ref {j})")),
            Body::Lambda(t) => Some(format!("(O.lambda {})", t.code()?)),
        }))?;
        let families = match &self.families {
            Families::Retain => String::new(),
            Families::Reindex(p, rows) => {
                let leading = match p {
                    Pull::Inherit => "O.inherit",
                    Pull::Constant => "O.constant",
                };
                let ts = seq(rows.iter().map(|row| match row {
                    FamilyBody::Named(n) => Some(format!("(O.named {n})")),
                    FamilyBody::Computed(xs) => Some(format!(
                        "(O.computed {})",
                        seq(xs.iter().map(Operand::code))?
                    )),
                }))?;
                format!("{leading} {ts}")
            }
        };
        Some((families, fields, functions))
    }

    pub(super) fn change(&self) -> Option<String> {
        let (families, fields, functions) = self.substitution()?;
        let m = if families.is_empty() {
            "O.retain".into()
        } else {
            format!("(O.redirect {families})")
        };
        Some(format!("(O.supply {m} {fields} {functions})"))
    }

    pub(in super::super) fn code(
        &self,
        data: Option<&str>,
        post: Option<&super::Continuation>,
    ) -> Option<String> {
        let (families, fields, functions) = self.substitution()?;
        let head = if let (Some(k), Some(d)) = (post, data) {
            let form = if k.inserted.is_some() {
                "Positions.inside"
            } else {
                "Positions.followed"
            };
            let m = if families.is_empty() {
                "O.retain".into()
            } else {
                format!("(O.redirect {families})")
            };
            format!("{form} {d} {m}")
        } else if families.is_empty() {
            format!("Positions.passing {}", data?)
        } else if let Some(d) = data {
            format!("Positions.reindex {d} {families}")
        } else {
            format!("Positions.preparing {families}")
        };
        let suffix = match post {
            Some(k) if data.is_some() => k.code()?,
            _ => String::new(),
        };
        Some(format!("({head} {fields} {functions}{suffix})"))
    }
}

pub(super) trait Node: Sized + PartialEq {
    fn local(&self) -> Option<&str>;
    fn application(&self) -> Option<(&str, &[Self])>;
    fn abstraction(&self) -> Option<(Vec<&str>, &Self)>;
}

impl Node for Expr {
    fn local(&self) -> Option<&str> {
        bare(self)
    }

    fn application(&self) -> Option<(&str, &[Self])> {
        let Term::Apply(f, xs) = &self.node else {
            return None;
        };
        Some((bare(f)?, xs))
    }

    fn abstraction(&self) -> Option<(Vec<&str>, &Self)> {
        let Term::Lambda {
            implicit: false,
            params,
            body,
        } = &self.node
        else {
            return None;
        };
        params
            .iter()
            .all(|p| {
                p.ty.is_none() && !p.erased && !p.upper && p.variance == 0 && p.generics.is_empty()
            })
            .then_some(())?;
        Some((params.iter().map(|p| p.name.node.as_str()).collect(), body))
    }
}

impl Node for T {
    fn local(&self) -> Option<&str> {
        let Form::Local(k) = &**self else { return None };
        Some(k)
    }

    fn application(&self) -> Option<(&str, &[Self])> {
        let Form::Call(f, xs) = &**self else {
            return None;
        };
        Some((Node::local(f)?, xs))
    }

    fn abstraction(&self) -> Option<(Vec<&str>, &Self)> {
        let Form::Lambda(params, body) = &**self else {
            return None;
        };
        params.iter().all(|p| !p.erased && !p.upper).then_some(())?;
        Some((params.iter().map(|p| p.key.as_str()).collect(), body))
    }
}

pub(super) struct Scope<'a> {
    pub(super) fields: Vec<&'a str>,
    pub(super) functions: Vec<&'a str>,
}

impl Scope<'_> {
    // First read the written argument, then apply the same check to
    // resolved keys. The callee's generic group precedes all fields.
    pub(super) fn families<'a, E: Node>(
        &self,
        hidden: &'a [E],
        families: impl ExactSizeIterator<Item = &'a str>,
        result_arity: usize,
        goal: &E,
    ) -> Option<Families> {
        let n = self.fields.len();
        (families.len() == hidden.len() && hidden.len() > n).then_some(())?;
        let mut leading = None;
        let mut rows = Vec::new();
        for (j, (arg, name)) in hidden.iter().zip(families).enumerate() {
            let arity = if j == n { result_arity } else { j };
            let (pull, row) = self.family(arg, name, arity, goal)?;
            (*leading.get_or_insert(pull) == pull).then_some(())?;
            rows.push(row);
        }
        Some(
            if rows.iter().all(|row| matches!(row, FamilyBody::Named(_))) {
                Families::Retain
            } else {
                Families::Reindex(leading?, rows)
            },
        )
    }

    // Read one actual independently: checking can stop in the implicit
    // group, before any data argument has been elaborated.
    pub(super) fn family<E: Node>(
        &self,
        arg: &E,
        name: &str,
        arity: usize,
        goal: &E,
    ) -> Option<(Pull, FamilyBody)> {
        if arg.local() == Some(name) {
            return Some((Pull::Inherit, FamilyBody::Named(arity)));
        }
        let (names, body) = arg.abstraction()?;
        let (i, vars) = names.split_first()?;
        let (head, args) = body.application()?;
        let (index, ts) = args.split_first()?;
        (head == name
            && !names.contains(&head)
            && !self.functions.contains(i)
            && vars.len() == arity
            && ts.len() == arity)
            .then_some(())?;
        let (pull, expected) = if index.local() == Some(*i) {
            (Pull::Inherit, *i)
        } else {
            let k = goal.local()?;
            (index.local() == Some(k) && !names.contains(&k)).then_some(())?;
            (Pull::Constant, k)
        };
        let row = ts
            .iter()
            .map(|x| {
                self.term(
                    x,
                    vars,
                    if pull == Pull::Constant {
                        &self.fields
                    } else {
                        &[]
                    },
                    &|x| x.local() == Some(expected),
                )
            })
            .collect::<Option<_>>()?;
        Some((pull, FamilyBody::Computed(row)))
    }

    fn function(&self, name: &str) -> Option<usize> {
        self.functions.iter().position(|k| *k == name)
    }

    pub(super) fn term<E: Node>(
        &self,
        t: &E,
        fields: &[&str],
        saved: &[&str],
        index: &impl Fn(&E) -> bool,
    ) -> Option<Operand> {
        self.expression(
            t,
            fields,
            &|k| saved.iter().position(|x| *x == k),
            index,
            &mut |_| None,
        )
    }

    // The regular operand language has only rigid local heads. For a
    // nested result the source and the image each locate the one
    // remaining subterm and check its full recursive call separately.
    pub(super) fn expression<'e, E: Node>(
        &self,
        t: &'e E,
        fields: &[&str],
        saved: &impl Fn(&str) -> Option<usize>,
        index: &impl Fn(&E) -> bool,
        other: &mut impl FnMut(&'e E) -> Option<Operand>,
    ) -> Option<Operand> {
        if let Some(k) = t.local() {
            if let Some(j) = fields.iter().position(|x| *x == k) {
                return Some(Operand::Arg(j));
            }
            return saved(k).map(Operand::Saved);
        }
        let Some((head, args)) = t.application() else {
            return other(t);
        };
        let (i, xs) = args.split_first()?;
        (index(i) && !fields.contains(&head) && saved(head).is_none()).then_some(())?;
        Some(Operand::Use(
            self.function(head)?,
            xs.iter()
                .map(|x| self.expression(x, fields, saved, index, other))
                .collect::<Option<_>>()?,
        ))
    }

    pub(super) fn indices<E: Node>(
        &self,
        ts: &[E],
        index: impl Fn(&E) -> bool,
    ) -> Option<Vec<Operand>> {
        ts.iter()
            .map(|t| self.term(t, &self.fields, &[], &index))
            .collect()
    }

    pub(super) fn body<E: Node>(&self, b: &E, arity: usize, saved: Option<&E>) -> Option<Body> {
        if let Some(k) = b.local() {
            return self.function(k).map(Body::Reference);
        }
        let (names, body) = b.abstraction()?;
        self.lambda(&names, body, arity, saved)
    }

    pub(super) fn lambda<E: Node>(
        &self,
        names: &[&str],
        body: &E,
        arity: usize,
        saved: Option<&E>,
    ) -> Option<Body> {
        let (i, fields) = names.split_first()?;
        (fields.len() == arity && !self.functions.contains(i)).then_some(())?;
        let expected = match saved {
            Some(t) => {
                let k = t.local()?;
                (!names.contains(&k)).then_some(k)?
            }
            None => *i,
        };
        self.term(
            body,
            fields,
            if saved.is_some() { &self.fields } else { &[] },
            &|x| x.local() == Some(expected),
        )
        .map(Body::Lambda)
    }

    pub(super) fn transfer<E: Node>(
        &self,
        families: Families,
        index: &E,
        args: &[E],
        ops: &[Operation],
    ) -> Option<Transfer> {
        let (fields, fs) = args.split_at_checked(self.fields.len())?;
        (ops.len() == fs.len()).then_some(())?;
        let saved = families.constant().then_some(index);
        Some(Transfer {
            families,
            fields: self.indices(fields, |x| x == index)?,
            functions: fs
                .iter()
                .zip(ops)
                .map(|(b, g)| self.body(b, g.profile.len(), saved))
                .collect::<Option<_>>()?,
        })
    }
}
