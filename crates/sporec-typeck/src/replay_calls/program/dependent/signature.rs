//! Encode resolved type heads and references, never user spellings.
//! A prior index in a field or callback denotes a preceding argument.
//! A prior index in the motive denotes the subject or one of its fields.
use super::{Head, Layout, Shapes, path};
use crate::replay_calls::{seq, source::bare};
use sporec_parser::{ArrowPurity, Expr, Level, Param, Term};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Code {
    Data(usize),
    Unit,
    Named(usize),
    Prior(usize),
    Apply(Box<Self>, Box<Self>),
}

impl Code {
    pub(super) const TYPE: Self = Self::Named(0);
    pub(super) const ARROW: Self = Self::Named(1);
    pub(super) const ID: Self = Self::Named(2);

    pub(super) const BOOL: Self = Self::Named(3);
    pub(super) const GENERIC: usize = 4;
    pub(super) const FRESH: usize = 5;

    pub(super) fn spine(&self) -> (&Code, Vec<&Code>) {
        let mut t = self;
        let mut args = vec![];
        while let Self::Apply(f, x) = t {
            args.push(x.as_ref());
            t = f;
        }
        args.reverse();
        (t, args)
    }

    pub(super) fn generic(i: usize) -> Self {
        Self::Named(Self::GENERIC + i)
    }

    pub(super) fn neutral(i: usize) -> Self {
        Self::Data(Self::FRESH + i)
    }

    pub(super) fn apply(self, x: Self) -> Self {
        Self::Apply(Box::new(self), Box::new(x))
    }

    pub(super) fn product(mut fields: Vec<Code>) -> Self {
        let last = fields.pop().unwrap_or(Self::Data(2));
        fields
            .into_iter()
            .rev()
            .fold(last, |tail, x| Self::Data(1).apply(x).apply(tail))
    }

    fn print(&self, pattern: bool) -> Option<String> {
        Some(match (self, pattern) {
            (Self::Prior(i), true) => format!("(T.prior {i})"),
            (Self::Prior(_), false) => return None,
            (Self::Data(i), true) => format!("(node {i})"),
            (Self::Data(i), false) => format!("(T.ref (inl {i}))"),
            (Self::Unit, true) => "(T.rigid unit-type)".into(),
            (Self::Unit, false) => "unit-type".into(),
            (Self::Named(i), true) => format!("(abstract-name {i})"),
            (Self::Named(i), false) => format!("(T.ref (inr {}))", i + 1),
            (Self::Apply(f, x), _) => {
                let op = if pattern { "T.∗" } else { "T.∙" };
                format!("({} {op} {})", f.print(pattern)?, x.print(pattern)?)
            }
        })
    }

    pub(super) fn concrete(&self) -> Option<String> {
        self.print(false)
    }

    pub(super) fn pattern(&self) -> Option<String> {
        self.print(true)
    }
}

impl Layout<'_> {
    pub(super) fn construct(&self, slots: Vec<Code>) -> Option<Code> {
        (slots.len() == self.fields.len()).then_some(())?;
        Some(match &self.head {
            Head::Tuple | Head::Record(_) => Code::product(slots),
            Head::Case(_, right) => Code::Data(3 + usize::from(*right)).apply(Code::product(slots)),
            Head::Boolean(b) => Code::Data(usize::from(*b)),
        })
    }
}

pub(super) struct Motive {
    pub(super) goal: Code,
    pub(super) projection: Option<Projection>,
}

pub(super) struct Projection {
    pub(super) family: usize,
    pub(super) positions: Vec<usize>,
    pub(super) domains: Vec<Code>,
}

pub(super) struct Scope<'a> {
    pub(super) generics: &'a [Param],
    pub(super) shapes: Shapes<'a>,
}

impl Scope<'_> {
    // Names in this group start at zero. The declaration of an argument
    // cannot see itself or subsequent arguments, even through a call.
    pub(super) fn telescope<'a>(
        &self,
        fields: impl IntoIterator<Item = (&'a str, &'a Expr)>,
    ) -> Option<(Vec<&'a str>, Vec<Code>)> {
        let mut prior = vec![];
        let mut slots = vec![];
        for (name, ty) in fields {
            slots.push(self.read(ty, &prior, None)?);
            prior.push(name);
        }
        Some((prior, slots))
    }

    pub(super) fn declaration(&self, t: &Expr) -> Option<String> {
        let (ps, result) = match &t.node {
            Term::Arrow {
                implicit: false,
                params,
                purity: ArrowPurity::Pure,
                result,
            } => (params.as_slice(), result),
            _ => (&[][..], t),
        };
        let (names, slots) = self.telescope(parameters(ps)?)?;
        let slots = seq(slots.iter().map(Code::pattern))?;
        let result = self.read(result, &names, None)?.pattern()?;
        Some(format!("(T.fn [] {slots} {result})"))
    }

    pub(super) fn motive(&self, t: &Expr, subject: &str) -> Option<Motive> {
        let goal = self.read(t, &[], Some(subject))?;
        let mut projection = None;
        // Read the family telescope before substituting its arguments.
        // Repeated uses of the same type can otherwise hide a reference
        // to a different binder in the declaration.
        if let (Code::Named(i), args) = goal.spine()
            && let Some(j) = i.checked_sub(Code::GENERIC)
            && !args.is_empty()
            && args.iter().all(|a| matches!(a, Code::Prior(n) if *n > 0))
        {
            let [layout] = self.shapes.layouts else {
                return None;
            };
            let Term::Arrow {
                implicit: false,
                purity: ArrowPurity::Pure,
                params,
                result,
            } = &self.generics.get(j)?.ty.as_ref()?.node
            else {
                return None;
            };
            matches!(&result.node, Term::Name(n, _) if n == "Type").then_some(())?;
            let (_, declared) = self.telescope(parameters(params)?)?;
            let (_, fields) = self.telescope(layout.fields.iter().copied())?;
            (args.len() == declared.len()).then_some(())?;
            let mut positions = Vec::new();
            for (arg, ty) in args.into_iter().zip(&declared) {
                let Code::Prior(n) = arg else { return None };
                let i = n.checked_sub(1)?;
                let field = fields.get(i)?;
                match ty {
                    Code::Prior(b) => {
                        (field == &Code::Prior(*positions.get(*b)?)).then_some(())?;
                    }
                    _ if field == ty => (),
                    _ => return None,
                }
                positions.push(i);
            }
            projection = Some(Projection {
                family: j,
                positions,
                domains: declared,
            });
        }
        Some(Motive { goal, projection })
    }

    fn read(&self, t: &Expr, prior: &[&str], subject: Option<&str>) -> Option<Code> {
        let go = |x| self.read(x, prior, subject);
        Some(match &t.node {
            Term::Name(n, levels)
                if n == "Type" && matches!(levels.as_slice(), [Level::Number(i)] if i == "0") =>
            {
                Code::TYPE
            }
            Term::Name(_, _) => {
                let name = bare(t)?;
                if Some(name) == subject {
                    Code::Prior(0)
                } else if let Some(i) = prior.iter().position(|x| *x == name) {
                    Code::Prior(i)
                } else {
                    match name {
                        "true" => Code::Data(1),
                        "false" => Code::Data(0),
                        "Unit" => Code::Unit,
                        "Bool" => Code::BOOL,
                        _ => Code::generic(self.generics.iter().position(|p| p.name.node == name)?),
                    }
                }
            }
            Term::Member(x, name, levels) if levels.is_empty() && bare(x)? == subject? => {
                let [record] = self.shapes.layouts else {
                    return None;
                };
                Code::Prior(1 + record.index(name)?)
            }
            Term::Apply(f, args) => args.iter().try_fold(go(f)?, |c, a| Some(c.apply(go(a)?)))?,
            Term::Tuple(xs) => Code::product(xs.iter().map(go).collect::<Option<_>>()?),
            Term::Record(tag, xs) => {
                let name = path(tag)?;
                let shape = self.shapes.named(&name)?;
                (shape.fields.len() == xs.len()).then_some(())?;
                let fields = shape
                    .fields
                    .iter()
                    .map(|(n, _)| go(&xs.iter().find(|(k, _)| k.node == *n)?.1))
                    .collect::<Option<_>>()?;
                shape.construct(fields)?
            }
            Term::Arrow {
                implicit: false,
                params,
                purity: ArrowPurity::Pure,
                result,
            } => {
                let ps = parameters(params)?;
                let [(_, ty)] = ps.as_slice() else {
                    return None;
                };
                // Only a nondependent arrow here. Dependent parameter
                // groups are consumed by declaration, with their own prior.
                (go(result)? == Code::TYPE).then_some(())?;
                Code::ARROW.apply(go(ty)?).apply(Code::TYPE)
            }
            Term::Operator(op, xs) if op == "~=" => {
                let [x, y] = xs.as_slice() else { return None };
                Code::ID.apply(go(x)?).apply(go(y)?)
            }
            _ => return None,
        })
    }
}

pub(super) fn parameters(ps: &[Param]) -> Option<Vec<(&str, &Expr)>> {
    ps.iter()
        .map(|p| Some((p.name.node.as_str(), crate::replay_calls::source::plain(p)?)))
        .collect()
}
