//! Check each source prefix Bⱼ(i, p₀, …, pⱼ₋₁), including the result.
//! Resolve every written index against the same checked term later.
use super::super::super::source::{bare, ordinary_at_levels, plain, user_name};
use super::{
    Checker, Env, Height, Indexed,
    spine::{Families, Operation, Scope, Transfer},
};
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
        let prefix = fields.get(..j)?.get(..arity(f)?)?;
        (bare(operand(plain(x)?, f, prefix)?)? == i.name.node).then_some(())?;
    }
    Some((i, fields, result))
}

fn arity(p: &Param) -> Option<usize> {
    let Term::Arrow { params, .. } = &plain(p)?.node else {
        return None;
    };
    params.len().checked_sub(1)
}

fn names(params: &[Param]) -> Vec<&str> {
    params.iter().map(|p| p.name.node.as_str()).collect()
}

fn family<'a>(expr: &'a Expr, families: &[Param]) -> Option<(usize, &'a Expr, &'a [Expr])> {
    let Term::Apply(head, xs) = &expr.node else {
        return None;
    };
    let name = bare(head)?;
    let (i, args) = xs.split_first()?;
    Some((families.iter().position(|f| f.name.node == name)?, i, args))
}

impl Indexed {
    pub(in super::super) fn read(item: &Item) -> Option<(Self, Expr)> {
        let gs = &item.generics;
        // The return type selects C. Later families can quantify over
        // its values, without adding arguments to the recursive call.
        let (count, goal, args) = family(item.annotation.as_ref()?, gs)?;
        let families = gs.get(..count)?;
        let result_arity = arity(gs.get(count)?)?;
        (result_arity <= count).then_some(())?;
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
            let n = if j == count { result_arity } else { j };
            let (i, _, u) = arrow(f, gs.get(..n)?)?;
            let Term::Name(name, ls) = &u.node else {
                return None;
            };
            let [l] = ls.as_slice() else { return None };
            let height = levels.level(&env, l, u.span).ok()?;
            (name == "Type" && height.1.keys().all(|n| env.levels.contains_key(n))).then_some(())?;
            declared.push((f.name.node.clone(), height));
            domains.push(plain(i)?.clone());
        }
        let (_, params) = item.params.split_last()?;
        // B₀ marks the start of the dependent telescope. With no
        // fields take the trailing operations returning a declared family.
        let start = if let Some(first) = families.first() {
            params
                .iter()
                .position(|p| plain(p).and_then(|ty| operand(ty, first, &[])).is_some())?
        } else {
            item.params.len()
                - item
                    .params
                    .iter()
                    .rev()
                    .take_while(|p| {
                        arity(p)
                            .and_then(|a| arrow(p, gs.get(..a)?))
                            .and_then(|(_, _, out)| family(out, gs))
                            .is_some()
                    })
                    .count()
        };
        let (fields, functions) = item.params.get(start..)?.split_at_checked(families.len())?;
        let mut ops = Vec::new();
        for (j, p) in functions.iter().enumerate() {
            let a = arity(p)?;
            let (i, xs, output) = arrow(p, gs.get(..a)?)?;
            domains.push(plain(i)?.clone());
            let (f, index, actuals) = family(output, gs)?;
            (user_name(&i.name.node) && bare(index)? == i.name.node).then_some(())?;
            let scope = Scope {
                fields: names(xs),
                functions: names(&functions[..j]),
            };
            let indices = scope.indices(actuals, |x| bare(x) == Some(i.name.node.as_str()))?;
            ops.push(Operation {
                arity: a,
                family: f,
                indices,
            });
        }
        let last = ops.last()?;
        let scope = Scope {
            fields: names(fields),
            functions: names(functions),
        };
        (last.arity == count
            && last.family == count
            && last.indices == scope.indices(args, |x| x == goal)?)
        .then_some(())?;
        let mut indices = Vec::new();
        for (j, (p, f)) in fields.iter().zip(families).enumerate() {
            indices.push(operand(plain(p)?, f, &fields[..j])?.clone());
        }
        Some((
            Self {
                owner: format!("#root.{}", item.name.node),
                families: declared,
                fields: fields.iter().map(|p| p.name.node.clone()).collect(),
                functions: functions.iter().map(|p| p.name.node.clone()).collect(),
                result_arity,
                ops,
                levels: item.levels.clone(),
                domains,
                indices,
            },
            goal.clone(),
        ))
    }

    pub(in super::super) fn inputs<'a>(&self, xs: &'a [Param]) -> Option<&'a [Param]> {
        xs.get(..xs.len().checked_sub(self.count() + self.ops.len())?)
    }

    pub(in super::super) fn direct<'a>(&self, xs: &'a [Expr]) -> Option<&'a Expr> {
        let (i, fields) = xs.split_first()?;
        fields
            .iter()
            .map(bare)
            .eq(self.fields.iter().map(|s| Some(s.as_str())))
            .then_some(i)
    }

    pub(super) fn scope(&self) -> Scope<'_> {
        Scope {
            fields: self.fields.iter().map(String::as_str).collect(),
            functions: self.functions.iter().map(String::as_str).collect(),
        }
    }

    pub(in super::super) fn recursive<'a>(
        &self,
        f: &Expr,
        args: &'a [Expr],
        goal: &Expr,
    ) -> Option<(&'a [Expr], Families)> {
        let Term::Specialize(target, hidden) = &f.node else {
            return None;
        };
        let data = args.get(..args.len().checked_sub(self.width())?)?;
        (bare(target)? == self.owner.strip_prefix("#root.")?).then_some(())?;
        let families = self.scope().families(
            hidden,
            self.families.iter().map(|(s, _)| s.as_str()),
            self.result_arity,
            goal,
        )?;
        Some((data, families))
    }

    pub(in super::super) fn transfer(
        &self,
        families: Families,
        index: &Expr,
        args: &[Expr],
    ) -> Option<Transfer> {
        self.scope().transfer(families, index, args, &self.ops)
    }
}
