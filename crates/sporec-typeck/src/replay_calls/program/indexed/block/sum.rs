//! Identify a sum of unit and one abstract payload. Nominal keys
//! remain intact through pattern checking, construction and reduction.
//! Only this verified representation is erased to the two source tags.
use super::super::super::super::source::plain;
use super::super::super::{
    bare, project,
    types::{ordinary, parameterized},
};
use crate::{
    Checker,
    core::{Form, T},
};
use sporec_parser::{Expr, Item, Kind, Term};

#[derive(Clone)]
pub(in super::super::super) struct Sum {
    source: String,
    pub(super) root: String,
    pub(super) some: String,
    pub(super) none: String,
    pub(super) field: String,
    declaration: Option<usize>,
    levels: usize,
}

fn instance(t: &Expr) -> Option<(&str, &Expr)> {
    let Term::Specialize(f, xs) = &t.node else {
        return None;
    };
    let [arg] = xs.as_slice() else { return None };
    Some((bare(f)?, arg))
}

impl Sum {
    pub(in super::super) fn read<'t>(items: &[Item], out: &'t Expr) -> Option<(Self, &'t Expr)> {
        let (name, payload) = instance(out)?;
        let declaration = items.iter().position(|d| d.name.node == name);
        let (root, none, some, field) = if let Some(i) = declaration {
            let decl = &items[i];
            let [a] = decl.generics.as_slice() else {
                return None;
            };
            let Term::Name(universe, _) = &plain(a)?.node else {
                return None;
            };
            let [cases] = decl.members.as_slice() else {
                return None;
            };
            let [x, y] = cases.members.as_slice() else {
                return None;
            };
            let (empty, full) = if x.members.is_empty() { (x, y) } else { (y, x) };
            let [field] = full.members.as_slice() else {
                return None;
            };
            (parameterized(decl, Kind::Type)
                && universe == "Type"
                && ordinary(cases, Kind::Cases)
                && ordinary(empty, Kind::Case)
                && empty.members.is_empty()
                && ordinary(full, Kind::Case)
                && ordinary(field, Kind::Field)
                && field.members.is_empty()
                && bare(field.annotation.as_ref()?)? == a.name.node)
                .then_some(())?;
            (
                format!("#root.{name}"),
                empty.name.node.as_str(),
                full.name.node.as_str(),
                field.name.node.as_str(),
            )
        } else {
            (name == "Option").then_some(())?;
            ("builtin.Option".into(), "None", "Some", "value")
        };
        Some((
            Self {
                source: name.into(),
                some: format!("{root}.{some}"),
                none: format!("{root}.{none}"),
                root,
                field: field.into(),
                declaration,
                levels: declaration.map_or(0, |i| items[i].levels.len()),
            },
            payload,
        ))
    }

    // A local wrapper is a result family, not a closed data input.
    // Exclude it from the latter table only after checking its headers.
    pub(in super::super::super) fn verified(&self, c: &Checker) -> Option<Option<usize>> {
        let Some(i) = self.declaration else {
            return Some(None);
        };
        let family = c.headers.get(&self.root)?;
        let [param] = family.generics.as_slice() else {
            return None;
        };
        (matches!(&*param.ty, Form::Universe(_)) && family.params.is_empty()).then_some(())?;
        for case in [&self.some, &self.none] {
            let tag = c.headers.get(case)?;
            (tag.generics == family.generics && tag.params.is_empty()).then_some(())?;
        }
        let field = c.headers.get(&format!("{}.{}", self.some, self.field))?;
        let receiver = &field.env.receiver.as_ref()?.ty;
        (field.result.as_ref()? == &param.term()
            && receiver == &c.nominal(&self.some, vec![param.term()], &Default::default()))
            .then_some(Some(i))
    }

    pub(super) fn tag<'a>(&self, t: &'a Expr) -> Option<(&'a Expr, bool)> {
        let (base, case) = project::member(t)?;
        (instance(base)?.0 == self.source).then_some(())?;
        let name = format!("{}.{case}", self.root);
        (name == self.some || name == self.none).then_some((base, name == self.some))
    }

    fn argument<'a>(&self, ty: &'a T) -> Option<&'a T> {
        match ty.args() {
            [t] if self.levels == 0 => Some(t),
            [t, ls] if self.levels > 0 && ls.is("#levels") && ls.args().len() == self.levels => {
                Some(t)
            }
            _ => None,
        }
    }

    pub(in super::super) fn payload<'a>(&self, ty: &'a T) -> Option<&'a T> {
        ty.is(&self.root).then_some(())?;
        self.argument(ty)
    }

    pub(in super::super) fn fields<'a>(&self, t: &'a T) -> Option<(&'a T, Option<&'a T>)> {
        let Form::Record(tag, fields) = &**t else {
            return None;
        };
        let ty = self.argument(tag)?;
        match fields.as_slice() {
            [] if tag.is(&self.none) => Some((ty, None)),
            [(key, v)] if key == &self.field && tag.is(&self.some) => Some((ty, Some(v))),
            _ => None,
        }
    }

    pub(in super::super) fn carrier(&self, c: &Checker, result: &T, ty: T) -> T {
        c.nominal(&self.root, vec![ty], &c.member_subst(&self.root, result))
    }

    pub(in super::super) fn wrap(&self, c: &Checker, result: &T, target: T, value: Option<T>) -> T {
        let (name, fields) = match value {
            Some(v) => (&self.some, vec![(self.field.clone(), v)]),
            None => (&self.none, vec![]),
        };
        Form::Record(
            c.nominal(name, vec![target], &c.member_subst(&self.root, result)),
            fields,
        )
        .into()
    }
}
