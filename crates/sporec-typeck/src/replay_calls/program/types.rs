//! Reconstruct the closed type vocabulary and constructor layouts. The
//! agreed representation for ordinary cases is a right-nested sum of
//! products. A recursive branch (I -> Self) needs the W rule instead.
use super::super::source::{bare, plain, user_name};
use crate::{
    Checker,
    core::{Form, Slot, T},
};
use sporec_parser::{ArrowPurity, Expr, Item, Kind, Param, Source, Term};

pub(super) fn list(expr: &Expr) -> Option<&Expr> {
    let Term::Specialize(base, args) = &expr.node else {
        return None;
    };
    let [ty] = args.as_slice() else { return None };
    (bare(base)? == "List").then_some(ty)
}

fn binary(op: &str, parts: &[String], empty: &str) -> String {
    match parts {
        [] => empty.into(),
        [one] => one.clone(),
        [x, rest @ ..] => format!("({op} {x} {})", binary(op, rest, empty)),
    }
}

pub(super) fn ordinary(x: &Item, k: Kind) -> bool {
    x.kind == k
        && x.source == Source::Ordinary
        && !x.erased
        && x.levels.is_empty()
        && x.generics.is_empty()
        && x.params.is_empty()
        && x.constraints.is_empty()
        && x.body.is_none()
        && x.parent.is_none()
        && !x.open
        && x.purity == ArrowPurity::Pure
}

struct Family {
    name: String,
    cases: Vec<(String, Vec<String>)>,
    fields: Vec<String>,
    branch: Option<usize>,
}

impl Family {
    fn ty(&self) -> String {
        if let Some(i) = self.branch {
            format!("(tree {} {})", self.fields[1 - i], self.fields[i])
        } else {
            binary("sum", &self.fields, "unit")
        }
    }
}

pub(super) struct Constructor<'a> {
    family: &'a Family,
    index: usize,
    pub fields: &'a [String],
}

enum Encoding {
    Expression,
    Pattern,
    Data,
}

impl Constructor<'_> {
    pub fn construct(&self, parts: &[String]) -> String {
        self.wrap(binary("put tuple", parts, "sole"), Encoding::Expression)
    }

    pub fn pattern(&self, payload: String) -> String {
        self.wrap(payload, Encoding::Pattern)
    }

    pub fn data(&self, parts: &[String]) -> String {
        self.wrap(binary("pack tuple", parts, "one"), Encoding::Data)
    }

    fn wrap(&self, payload: String, mode: Encoding) -> String {
        if let Some(i) = self.family.branch {
            let s = if self.index == i { "right" } else { "left" };
            return match mode {
                Encoding::Pattern => format!("(tag {s} {payload})"),
                Encoding::Data => format!("(wrap {s} {payload})"),
                Encoding::Expression => format!(
                    "(grow {} {} {s} {payload})",
                    self.family.fields[1 - i],
                    self.family.fields[i]
                ),
            };
        }
        let alternatives = &self.family.fields;
        let wrap = |side: &str, other: &[String], x: String| match mode {
            Encoding::Pattern => format!("(tag {side} {x})"),
            Encoding::Data => format!("(wrap {side} {x})"),
            Encoding::Expression => format!("(inject {side} {} {x})", binary("sum", other, "unit")),
        };
        let rest = &alternatives[self.index + 1..];
        let mut value = if rest.is_empty() {
            payload
        } else {
            wrap("left", rest, payload)
        };
        for ty in alternatives[..self.index].iter().rev() {
            value = wrap("right", std::slice::from_ref(ty), value);
        }
        value
    }
}

#[derive(Default)]
pub(super) struct Types(Vec<Family>);

impl Types {
    pub fn read(items: &[Item], checker: &Checker) -> Option<Self> {
        let mut table = Self::default();
        for item in items {
            let name = &item.name.node;
            let [group] = item.members.as_slice() else {
                return None;
            };
            (ordinary(item, Kind::Type)
                && user_name(name)
                && ordinary(group, Kind::Cases)
                && group.members.len() >= 2)
                .then_some(())?;
            let root = format!("#root.{name}");
            let mut family = Family {
                name: name.clone(),
                cases: vec![],
                fields: vec![],
                branch: None,
            };
            for (i, case) in group.members.iter().enumerate() {
                ordinary(case, Kind::Case).then_some(())?;
                let mut labels = vec![];
                let mut types = vec![];
                for field in &case.members {
                    (ordinary(field, Kind::Field) && field.members.is_empty()).then_some(())?;
                    let key = format!("{root}.{}.{}", case.name.node, field.name.node);
                    let actual = checker.headers.get(&key)?.result.as_ref()?;
                    let annotation = field.annotation.as_ref()?;
                    let shape = Shape::checked(annotation, actual)?;
                    let ty = if let Shape::Arrow(input, result) = &shape
                        && **result == Shape::Named(name)
                    {
                        (group.members.len() == 2
                            && case.members.len() == 1
                            && family.branch.replace(i).is_none())
                        .then_some(())?;
                        table.encode(input)?
                    } else {
                        table.encode(&shape)?
                    };
                    labels.push(field.name.node.clone());
                    types.push(ty);
                }
                family.cases.push((case.name.node.clone(), labels));
                family.fields.push(binary("product", &types, "unit"));
            }
            table.0.push(family);
        }
        Some(table)
    }

    pub fn constructor(&self, name: &str, case: &str, tag: &str) -> Option<Constructor<'_>> {
        (tag == format!("#root.{name}.{case}")).then_some(())?;
        let family = self.0.iter().find(|f| f.name == name)?;
        let (index, (_, fields)) = family
            .cases
            .iter()
            .enumerate()
            .find(|(_, (q, _))| q == case)?;
        Some(Constructor {
            family,
            index,
            fields,
        })
    }

    // Choose an ordinary constructor for a closed probe. Its fields
    // use exactly the headers checked when reading the declaration.
    pub fn probe(
        &self,
        checker: &Checker,
        ty: &T,
        sample: usize,
        mut generate: impl FnMut(&T, usize) -> Option<T>,
    ) -> Option<T> {
        let Form::Nominal(root, args) = &**ty else {
            return None;
        };
        let name = root.strip_prefix("#root.")?;
        let family = self.0.iter().find(|f| f.name == name)?;
        (args.is_empty() && family.branch.is_none()).then_some(())?;
        let (case, labels) = &family.cases[sample.min(family.cases.len() - 1)];
        let tag = format!("{root}.{case}");
        let mut cells = vec![];
        for (j, label) in labels.iter().enumerate() {
            let field = checker
                .headers
                .get(&format!("{tag}.{label}"))?
                .result
                .as_ref()?;
            cells.push((label.clone(), generate(field, j)?));
        }
        Some(Form::Record(T::named(&tag), cells).into())
    }

    pub fn record(&self, tag: &T) -> Option<Constructor<'_>> {
        let Form::Nominal(q, args) = &**tag else {
            return None;
        };
        args.is_empty().then_some(())?;
        let (name, case) = q.strip_prefix("#root.")?.split_once('.')?;
        self.constructor(name, case, q)
    }

    pub fn parameter(&self, a: &Param, x: &Slot) -> Option<String> {
        (!x.erased && !x.upper).then_some(())?;
        self.annotated(plain(a)?, &x.ty)
    }

    // Pat has no type arguments. Retain the written specialization
    // and let Agda check it against the scrutinee.
    pub fn written(&self, e: &Expr) -> Option<String> {
        self.encode(&Shape::source(e)?)
    }

    pub fn annotated(&self, e: &Expr, t: &T) -> Option<String> {
        self.encode(&Shape::checked(e, t)?)
    }

    // List literals and inferred lambda parameters may lack annotations.
    pub fn carrier(&self, t: &T) -> Option<String> {
        self.encode(&Shape::core(t)?)
    }

    fn encode(&self, ty: &Shape<'_>) -> Option<String> {
        Some(match ty {
            Shape::Named("Int") => "int".into(),
            Shape::Named("Bool") => "bool".into(),
            Shape::Named("Nat") => "(list unit)".into(),
            Shape::Named(n) => self.0.iter().find(|f| f.name == *n)?.ty(),
            Shape::List(a) => format!("(list {})", self.encode(a)?),
            Shape::Pair(a, b) => format!("(product {} {})", self.encode(a)?, self.encode(b)?),
            Shape::Arrow(a, b) => format!("({} ⇒ {})", self.encode(a)?, self.encode(b)?),
        })
    }
}

// Compare nominal names *before* encoding. Distinct user types can
// have the same sum-of-products layout.
#[derive(PartialEq)]
enum Shape<'a> {
    Named(&'a str),
    List(Box<Self>),
    Pair(Box<Self>, Box<Self>),
    Arrow(Box<Self>, Box<Self>),
}

impl<'a> Shape<'a> {
    fn checked(e: &'a Expr, t: &T) -> Option<Self> {
        let source = Self::source(e)?;
        (source == Shape::core(t)?).then_some(source)
    }

    fn source(e: &'a Expr) -> Option<Self> {
        match &e.node {
            Term::Name(..) => Some(Self::Named(bare(e)?)),
            Term::Specialize(..) => Some(Self::List(Box::new(Self::source(list(e)?)?))),
            Term::TupleType(xs) => {
                let [a, b] = xs.as_slice() else { return None };
                Some(Self::Pair(
                    Box::new(Self::source(plain(a)?)?),
                    Box::new(Self::source(plain(b)?)?),
                ))
            }
            Term::Arrow {
                implicit: false,
                params,
                purity: ArrowPurity::Pure,
                result,
            } => {
                let [a] = params.as_slice() else { return None };
                Some(Self::Arrow(
                    Box::new(Self::source(plain(a)?)?),
                    Box::new(Self::source(result)?),
                ))
            }
            _ => None,
        }
    }

    fn core(t: &'a T) -> Option<Self> {
        match &**t {
            Form::Nominal(n, xs) if xs.is_empty() => {
                let (prefix, name) = n.split_once('.')?;
                let builtin = matches!(name, "Int" | "Bool" | "Nat");
                (prefix == if builtin { "builtin" } else { "#root" }).then_some(Self::Named(name))
            }
            Form::Nominal(n, xs) if n == "builtin.List" => {
                let [x] = xs.as_slice() else { return None };
                Some(Self::List(Box::new(Self::core(x)?)))
            }
            Form::Sigma(xs) => {
                let [x, y] = xs.as_slice() else { return None };
                (!x.upper && !x.erased && !y.upper && !y.erased).then_some(())?;
                Some(Self::Pair(
                    Box::new(Self::core(&x.ty)?),
                    Box::new(Self::core(&y.ty)?),
                ))
            }
            Form::Pi(xs, p, r) if p.is_pure() => {
                let [x] = xs.as_slice() else { return None };
                (!x.upper && !x.erased).then_some(())?;
                Some(Self::Arrow(
                    Box::new(Self::core(&x.ty)?),
                    Box::new(Self::core(r)?),
                ))
            }
            _ => None,
        }
    }
}
