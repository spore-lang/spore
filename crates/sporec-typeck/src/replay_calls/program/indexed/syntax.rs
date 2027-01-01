//! Check each source prefix Bⱼ(i, p₀, …, pⱼ₋₁), including the result.
//! Resolve every written index against the same checked term later.
use super::super::super::source::{bare, ordinary_at_levels, plain, user_name};
use super::{Checker, Env, Height, Indexed};
use sporec_parser::{ArrowPurity, Expr, Item, Kind, Param, Term};

fn operand<'a>(expr: &'a Expr, family: &Param, prefix: &[Param]) -> Option<&'a Expr> {
    let Term::Apply(f, xs) = &expr.node else {
        return None;
    };
    let (x, fields) = xs.split_first()?;
    (bare(f)? == family.name.node
        && fields
            .iter()
            .map(bare)
            .eq(prefix.iter().map(|p| Some(p.name.node.as_str()))))
    .then_some(x)
}

fn arrow<'a>(p: &'a Param, families: &[Param]) -> Option<(&'a Param, &'a [Param], &'a Expr)> {
    let Term::Arrow {
        implicit: false,
        purity: ArrowPurity::Pure,
        params,
        result,
    } = &plain(p)?.node
    else {
        return None;
    };
    let (i, fields) = params.split_first()?;
    (fields.len() == families.len()).then_some(())?;
    for (j, (x, f)) in fields.iter().zip(families).enumerate() {
        (bare(operand(plain(x)?, f, &fields[..j])?)? == i.name.node).then_some(())?;
    }
    Some((i, fields, result))
}

impl Indexed {
    pub(in super::super) fn read(item: &Item) -> Option<(Self, Expr)> {
        let gs = &item.generics;
        let (result, families) = gs.split_last()?;
        let (k, params) = item.params.split_last()?;
        let fields = params.get(params.len().checked_sub(families.len())?..)?;
        (ordinary_at_levels(item)
            && item.kind == Kind::Fn
            && item.decreases.is_none()
            && user_name(&item.name.node))
        .then_some(())?;
        let env = Env {
            levels: item
                .levels
                .iter()
                .map(|n| (n.clone(), Height::variable(n)))
                .collect(),
            ..Env::default()
        };
        let mut levels = Checker::default();
        let mut declared = vec![];
        let mut domains = vec![];
        for (j, f) in gs.iter().enumerate() {
            let (i, _, u) = arrow(f, &gs[..j])?;
            let Term::Name(name, ls) = &u.node else {
                return None;
            };
            let [l] = ls.as_slice() else { return None };
            let height = levels.level(&env, l, u.span).ok()?;
            (name == "Type" && height.1.keys().all(|n| env.levels.contains_key(n))).then_some(())?;
            declared.push((f.name.node.clone(), height));
            domains.push(plain(i)?.clone());
        }
        let (i, xs, output) = arrow(k, families)?;
        domains.push(plain(i)?.clone());
        (user_name(&i.name.node) && bare(operand(output, result, xs)?)? == i.name.node)
            .then_some(())?;
        let goal = operand(item.annotation.as_ref()?, result, fields)?;
        let mut indices = Vec::new();
        for (j, (p, f)) in fields.iter().zip(families).enumerate() {
            indices.push(operand(plain(p)?, f, &fields[..j])?.clone());
        }
        Some((
            Self {
                owner: format!("#root.{}", item.name.node),
                families: declared,
                fields: fields.iter().map(|p| p.name.node.clone()).collect(),
                callback: k.name.node.clone(),
                levels: item.levels.clone(),
                domains,
                indices,
            },
            goal.clone(),
        ))
    }

    pub(in super::super) fn inputs<'a>(&self, xs: &'a [Param]) -> Option<&'a [Param]> {
        xs.get(..xs.len().checked_sub(self.count() + 1)?)
    }

    pub(in super::super) fn direct<'a>(&self, xs: &'a [Expr]) -> Option<&'a Expr> {
        let (i, fields) = xs.split_first()?;
        self.same_fields(fields)?;
        Some(i)
    }

    fn same_fields(&self, fields: &[Expr]) -> Option<()> {
        fields
            .iter()
            .map(bare)
            .eq(self.fields.iter().map(|s| Some(s.as_str())))
            .then_some(())
    }

    pub(in super::super) fn forwarded<'a>(&self, f: &Expr, args: &'a [Expr]) -> Option<&'a [Expr]> {
        let Term::Specialize(target, hidden) = &f.node else {
            return None;
        };
        let (k, xs) = args.split_last()?;
        let (data, fields) = xs.split_at(xs.len().checked_sub(self.count())?);
        self.same_fields(fields)?;
        (bare(target)? == self.owner.strip_prefix("#root.")?
            && bare(k)? == self.callback
            && hidden
                .iter()
                .map(bare)
                .eq(self.families.iter().map(|(s, _)| Some(s.as_str()))))
        .then_some(data)
    }
}
