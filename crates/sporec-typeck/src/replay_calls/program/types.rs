//! Reconstruct the closed type vocabulary and constructor layouts. The
//! agreed representation for ordinary cases is a right-nested sum of
//! products. A recursive branch (I -> Self) needs the W rule instead.
use super::super::source::{bare, plain, user_name};
use crate::{
    Checker,
    core::{Form, Pat, Slot, T, plain_arm},
};
use sporec_parser::{ArrowPurity, Expr, Item, Kind, Param, Source, Term};

pub(super) fn list(expr: &Expr) -> Option<&Expr> {
    let Term::Specialize(base, args) = &expr.node else {
        return None;
    };
    let [ty] = args.as_slice() else { return None };
    (bare(base)? == "List").then_some(ty)
}

pub(super) fn binary(op: &str, parts: &[String], empty: &str) -> String {
    match parts {
        [] => empty.into(),
        [one] => one.clone(),
        [x, rest @ ..] => format!("({op} {x} {})", binary(op, rest, empty)),
    }
}

pub(super) fn ordinary(x: &Item, k: Kind) -> bool {
    x.levels.is_empty() && x.generics.is_empty() && parameterized(x, k)
}

pub(super) fn parameterized(x: &Item, k: Kind) -> bool {
    x.kind == k
        && x.source == Source::Ordinary
        && !x.erased
        && x.params.is_empty()
        && x.constraints.is_empty()
        && x.body.is_none()
        && x.parent.is_none()
        && !x.open
        && x.purity == ArrowPurity::Pure
}

#[derive(Clone)]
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
    // Ordinary alternatives use a right-nested sum. A tree instead
    // puts its recursive constructor on the right in either order.
    pub fn outer_tag(&self) -> &'static str {
        if self
            .family
            .branch
            .map_or(self.index != 0, |i| self.index == i)
        {
            "right"
        } else {
            "left"
        }
    }

    pub fn construct(&self, parts: &[String]) -> String {
        self.wrap(binary("put tuple", parts, "sole"), Encoding::Expression)
    }

    pub fn pattern(&self, payload: String) -> String {
        self.wrap(payload, Encoding::Pattern)
    }

    pub fn is_fork(&self) -> bool {
        self.family.branch == Some(self.index)
    }

    pub fn data(&self, parts: &[String]) -> String {
        self.wrap(binary("pack tuple", parts, "one"), Encoding::Data)
    }

    fn wrap(&self, payload: String, mode: Encoding) -> String {
        if let Some(i) = self.family.branch {
            let s = self.outer_tag();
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
pub(super) struct Types {
    families: Vec<Family>,
    parameters: Vec<String>,
}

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
                    let shape = Shape::checked(annotation, actual, &table.parameters)?;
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
            table.families.push(family);
        }
        Some(table)
    }

    // Check the generic declaration before substituting. A and B
    // can both be Int at a call without being the same binder.
    pub(super) fn bind(&self, slots: &[Slot]) -> Option<Self> {
        let mut parameters = vec![];
        for slot in slots {
            let name = slot.key.split_once('#')?.1;
            (!matches!(name, "Int" | "Bool" | "Nat" | "List")
                && !self.families.iter().any(|f| f.name == name))
            .then_some(())?;
            parameters.push(slot.key.clone());
        }
        Some(Self {
            families: self.families.clone(),
            parameters,
        })
    }

    pub(super) fn generic(&self) -> bool {
        !self.parameters.is_empty()
    }

    pub fn constructor(&self, name: &str, case: &str, tag: &str) -> Option<Constructor<'_>> {
        (tag == format!("#root.{name}.{case}")).then_some(())?;
        let family = self.families.iter().find(|f| f.name == name)?;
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

    fn family(&self, ty: &T) -> Option<&Family> {
        let Form::Nominal(root, args) = &**ty else {
            return None;
        };
        args.is_empty().then_some(())?;
        let name = root.strip_prefix("#root.")?;
        self.families.iter().find(|f| f.name == name)
    }

    pub fn binary(&self, ty: &T) -> bool {
        self.family(ty)
            .is_some_and(|f| f.branch.is_some_and(|i| f.fields[i] == "bool"))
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
        let root = ty.head()?;
        let family = self.family(ty)?;
        let index = match family.branch {
            Some(i) if self.binary(ty) => 1 - i,
            Some(_) => return None,
            None => sample.min(family.cases.len() - 1),
        };
        let (case, labels) = &family.cases[index];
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
        // Generate two genuinely different children. A leaf with a
        // zero label can select a different row from its sibling.
        let Some(i) = family.branch else {
            return Some(Form::Record(T::named(&tag), cells).into());
        };
        let (constructor, names) = &family.cases[i];
        let [name] = names.as_slice() else {
            return None;
        };
        let fork = |l: T, r: T| {
            let slot = Slot::new("#binary", T::builtin("Bool"));
            let body = Form::Match(
                slot.term(),
                vec![
                    plain_arm(Pat::Bool(true), l),
                    plain_arm(Pat::Bool(false), r),
                ],
            );
            let pair = T::from(Form::Lambda(vec![slot], body.into()));
            T::from(Form::Record(
                T::named(&format!("{root}.{constructor}")),
                vec![(name.clone(), pair)],
            ))
        };
        let leaf = |j: usize| {
            let mut fields = cells.clone();
            if let Some((_, t)) = fields.first_mut()
                && matches!(&**t, Form::Integer(_))
            {
                *t = Form::Integer(j.into()).into();
            }
            T::from(Form::Record(T::named(&tag), fields))
        };
        Some(match sample {
            0 => leaf(0),
            1 => fork(leaf(1), leaf(2)),
            2 => fork(leaf(0), leaf(1)),
            _ => fork(fork(leaf(1), leaf(2)), leaf(0)),
        })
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
        self.encode(&Shape::checked(e, t, &self.parameters)?)
    }

    // List literals and inferred lambda parameters may lack annotations.
    pub fn carrier(&self, t: &T) -> Option<String> {
        self.encode(&Shape::core(t, &self.parameters)?)
    }

    fn encode(&self, ty: &Shape<'_>) -> Option<String> {
        Some(match ty {
            Shape::Named("Int") => "int".into(),
            Shape::Named("Bool") => "bool".into(),
            Shape::Named("Nat") => "(list unit)".into(),
            Shape::Named(n) => {
                if let Some(i) = self
                    .parameters
                    .iter()
                    .position(|key| key.split_once('#').is_some_and(|(_, name)| name == *n))
                {
                    format!("param{i}")
                } else {
                    self.families.iter().find(|f| f.name == *n)?.ty()
                }
            }
            Shape::List(a) => format!("(list {})", self.encode(a)?),
            Shape::Tuple(xs) => {
                let parts = xs
                    .iter()
                    .map(|x| self.encode(x))
                    .collect::<Option<Vec<_>>>()?;
                binary("product", &parts, "unit")
            }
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
    Tuple(Vec<Self>),
    Arrow(Box<Self>, Box<Self>),
}

impl<'a> Shape<'a> {
    fn checked(e: &'a Expr, t: &T, params: &[String]) -> Option<Self> {
        let source = Self::source(e)?;
        (source == Shape::core(t, params)?).then_some(source)
    }

    fn source(e: &'a Expr) -> Option<Self> {
        match &e.node {
            Term::Name(..) => Some(Self::Named(bare(e)?)),
            Term::Specialize(..) => Some(Self::List(Box::new(Self::source(list(e)?)?))),
            Term::TupleType(xs) if xs.len() >= 2 => Some(Self::Tuple(
                xs.iter()
                    .map(|x| Self::source(plain(x)?))
                    .collect::<Option<_>>()?,
            )),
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

    fn core(t: &'a T, params: &[String]) -> Option<Self> {
        match &**t {
            Form::Local(key) if params.contains(key) => Some(Self::Named(key.split_once('#')?.1)),
            Form::Nominal(n, xs) if xs.is_empty() => {
                let (prefix, name) = n.split_once('.')?;
                let builtin = matches!(name, "Int" | "Bool" | "Nat");
                (prefix == if builtin { "builtin" } else { "#root" }).then_some(Self::Named(name))
            }
            Form::Nominal(n, xs) if n == "builtin.List" => {
                let [x] = xs.as_slice() else { return None };
                Some(Self::List(Box::new(Self::core(x, params)?)))
            }
            Form::Sigma(xs) if xs.len() >= 2 => {
                xs.iter().all(|x| !x.upper && !x.erased).then_some(())?;
                Some(Self::Tuple(
                    xs.iter()
                        .map(|x| Self::core(&x.ty, params))
                        .collect::<Option<_>>()?,
                ))
            }
            Form::Pi(xs, p, r) if p.is_pure() => {
                let [x] = xs.as_slice() else { return None };
                (!x.upper && !x.erased).then_some(())?;
                Some(Self::Arrow(
                    Box::new(Self::core(&x.ty, params)?),
                    Box::new(Self::core(r, params)?),
                ))
            }
            _ => None,
        }
    }
}
