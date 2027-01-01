//! Identify a transparent family in the source and check its own
//! result sites. Domain specialization and value checking must use
//! the same definition even if its two results happen to coincide.
use super::{
    Body, Head, Layout, ROWS, Shapes, audit, bare, certify, checked, formation, signature::Code,
    view,
};
use sporec_parser::{Expr, Item, Kind, Level, Term};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Direct,
    Whole,
    First,
}

// Keep only the constructor-specific arguments of the classifier.
// Building a module alias for each row would specialize all internal
// proofs, including branches this source program never uses.
pub(super) enum Split {
    Plain,
    Boolean(&'static str, &'static str),
    Cases(usize, usize),
}

impl Split {
    pub(super) fn kernel(&self) -> Option<(&'static str, String)> {
        Some(match self {
            Self::Plain => return None,
            Self::Boolean(low, high) => (
                "Indexed.Split",
                format!("specialized {{Γ = Γ}} {low} {high}"),
            ),
            Self::Cases(l, h) => (
                "Tagged.Cases",
                format!(
                    "specialized {{Γ = Γ}}
      (TypeArm{l}.Fields.schema {{Γ = Γ}}) (TypeArm{h}.Fields.schema {{Γ = Γ}})
      (TypeArm{l}.Fields.classifier {{Γ = Γ}}) (TypeArm{h}.Fields.classifier {{Γ = Γ}})"
                ),
            ),
        })
    }
}

pub(super) struct Family<'a> {
    item: &'a Item,
    layouts: Vec<Layout<'a>>,
    pub(super) body: Body,
    constants: &'static [&'static str],
    pub(super) indexed: bool,
}

fn call<'a>(x: &'a Expr, name: &str) -> Option<&'a Expr> {
    let Term::Apply(f, args) = &x.node else {
        return None;
    };
    let [arg] = args.as_slice() else { return None };
    (bare(f)? == name).then_some(arg)
}

pub(super) fn read<'a>(
    items: &'a [Item],
    item: &'a Item,
) -> Option<(Vec<Layout<'a>>, Option<Family<'a>>, Target)> {
    let p = item.params.first()?;
    let ty = p.ty.as_ref()?;
    let Some(i) = items.iter().position(|x| x.kind == Kind::Fn) else {
        return Some((Layout::read(items, ty)?, None, Target::Direct));
    };
    let f = &items[i];
    let [x] = f.params.as_slice() else {
        return None;
    };
    let domain = x.ty.as_ref()?;
    let Term::Name(ref name, ref levels) = f.annotation.as_ref()?.node else {
        return None;
    };
    (name == "Type"
        && matches!(levels.as_slice(),[Level::Number(l)] if l=="0")
        && f.generics.is_empty())
    .then_some(())?;
    let applied = call(item.annotation.as_ref()?, &f.name.node);
    let indexed = domain != ty;
    let (layouts, constructors, target, constants): (_, _, _, &[&str]) = if indexed {
        // Declare F before the record that uses it. Both tuple and
        // nominal fields have the same dependency on the first field.
        let constructors = Layout::read(&items[..i], domain)?;
        (constructors.len() == 2).then_some(())?;
        let layouts = Layout::read(&items[i + 1..], ty)?;
        let [shape] = layouts.as_slice() else {
            return None;
        };
        let [(tag, t), (_, value)] = shape.fields.as_slice() else {
            return None;
        };
        (*t == domain && bare(call(value, &f.name.node)?)? == *tag).then_some(())?;
        let target = if let Some(arg) = applied {
            let Term::Member(base, k, ls) = &arg.node else {
                return None;
            };
            (ls.is_empty() && bare(base)? == p.name.node && shape.index(k)? == 0).then_some(())?;
            Target::First
        } else {
            Target::Direct
        };
        (layouts, constructors, target, &["Unit", "Bool"])
    } else {
        (i + 1 == items.len() && bare(applied?)? == p.name.node).then_some(())?;
        let ds = &items[..i];
        (
            Layout::read(ds, ty)?,
            Layout::read(ds, ty)?,
            Target::Whole,
            &["Unit"],
        )
    };
    let body = Body::read(
        f,
        Shapes {
            layouts: &constructors,
            tags: &[],
        },
        constants,
    )?;
    let family = Family {
        item: f,
        layouts: constructors,
        body,
        constants,
        indexed,
    };
    Some((layouts, Some(family), target))
}

impl Family<'_> {
    pub(super) fn tags(&self) -> &[Layout<'_>] {
        if self.indexed { &self.layouts } else { &[] }
    }

    pub(super) fn declare(
        &self,
        out: &mut String,
        types: &[Vec<Code>],
        domains: &[String],
        visits: &[checked::Visit],
    ) -> Option<Split> {
        let nested = self.indexed && matches!(self.layouts[0].head, Head::Case(..));
        if self.indexed {
            let by = if nested {
                format!(
                    "Families.ByCases search-depth names clauses {} {}",
                    domains[0], domains[1]
                )
            } else {
                "Families.ByTag search-depth names clauses".to_owned()
            };
            writeln!(
                out,
                "  names = T.rigid unit-type ∷ T.rigid bool-type ∷ []
  clauses = {}
  module Tag = {by} using (definition; domains′; module Domains; first; at-first)
  family = Tag.definition",
                self.body.clauses
            )
            .ok()?;
        } else {
            writeln!(
                out,
                "  names = T.rigid unit-type ∷ []\n  family = {}",
                self.body.term()
            )
            .ok()?;
        }
        let shape = view(&self.layouts, domains)?;
        writeln!(
            out,
            "  typeQuery = Families.classify names family
  module Definition′ = Rows′.Check search-depth typeQuery {shape} {ROWS}"
        )
        .ok()?;
        let shapes = Shapes {
            layouts: &self.layouts,
            tags: &[],
        };
        let mut selected = [None, None];
        for (j, row) in self.body.rows.iter().enumerate() {
            let v = visits.get(j)?;
            (row.sites.len() == 1 && row.tested.is_none()).then_some(())?;
            let report = checked::report(
                self.item,
                shapes,
                j,
                row,
                std::slice::from_ref(v),
                self.constants,
                None,
            )?;
            report.ok.then_some(())?;
            let l = &self.layouts[row.shape];
            let ctor = format!("form {} {}", l.head.constructor(), domains[row.shape]);
            audit(out, &format!("TypeArm{j}"), "typeQuery", &ctor, &report)?;
            if nested {
                out.push_str(&formation::classifier(&types[row.shape], report.operator?)?);
            } else if let Head::Boolean(b) = l.head {
                let field = formation::primitive(report.operator?)?;
                selected[usize::from(b)]
                    .replace(field)
                    .is_none()
                    .then_some(())?;
            }
        }
        certify(
            out,
            "Definition′",
            "classified",
            "TypeArm",
            &self.body,
            self.layouts.len(),
        )?;
        if self.indexed {
            out.push_str("  specialized = Tag.domains′ classified tt tt\n  module Suffix = Tag.Domains specialized using (lower; upper; view)\n");
        }
        if nested {
            Some(Split::Cases(self.body.arm(0)?, self.body.arm(1)?))
        } else if self.indexed {
            let [Some(low), Some(high)] = selected else {
                return None;
            };
            Some(Split::Boolean(low, high))
        } else {
            Some(Split::Plain)
        }
    }
}
