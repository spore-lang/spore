use super::*;

pub(super) fn compatible(actual: &Ty, expected: &Ty) -> bool {
    match (actual, expected) {
        (Ty::Arrow(xs, e, x), Ty::Arrow(ys, f, y)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(a, b)| compatible(b, a))
                && e.is_subset(f)
                && compatible(x, y)
        }
        _ => actual == expected,
    }
}

pub(super) type Subst = BTreeMap<String, String>;
pub(super) type Rows = BTreeMap<String, Row>;
fn instance(label: &Label, names: &Subst) -> Label {
    let name = |n: &String| names.get(n).unwrap_or(n).clone();
    Label {
        name: label.name.clone(),
        args: label
            .args
            .iter()
            .map(|arg| match arg {
                Index::Name(n) => Index::Name(name(n)),
                call => call.clone(),
            })
            .collect(),
    }
}
pub(super) fn replace(row: &Row, names: &Subst, rows: &Rows) -> Row {
    let mut out = Row::new();
    for e in row {
        if let Some(set) = rows.get(&e.name) {
            out.extend(set.iter().cloned());
        } else {
            out.insert(instance(e, names));
        }
    }
    out
}
pub(super) fn substitute(ty: &Ty, names: &Subst, rows: &Rows) -> Ty {
    match ty {
        Ty::Named(n) => Ty::Named(instance(n, names)),
        Ty::Arrow(xs, e, y) => Ty::Arrow(
            xs.iter().map(|x| substitute(x, names, rows)).collect(),
            replace(e, names, rows),
            Box::new(substitute(y, names, rows)),
        ),
    }
}

/// Collect lower bounds from covariant callback rows. Defer ambiguous unions
/// until unique constraints from every argument have been applied.
pub(super) fn solve(inputs: &[Ty], args: &[Ty], vars: &[String], span: Span) -> Result<Rows> {
    let mut solution = Rows::new();
    let mut ambiguous = vec![];
    for (expected, actual) in inputs.iter().zip(args) {
        let mut pair = (expected, actual);
        while let (Ty::Arrow(_, formal, ret), Ty::Arrow(_, row, value)) = pair {
            let unknown = formal
                .iter()
                .filter(|e| vars.contains(&e.name))
                .collect::<Vec<_>>();
            let fixed = formal
                .iter()
                .filter(|e| !vars.contains(&e.name))
                .cloned()
                .collect::<Row>();
            for e in &unknown {
                solution.entry(e.name.clone()).or_default();
            }
            for label in row.difference(&fixed) {
                match unknown.as_slice() {
                    [only] => {
                        solution.get_mut(&only.name).unwrap().insert(label.clone());
                    }
                    [] => {}
                    _ => ambiguous.push((unknown.clone(), label.clone())),
                }
            }
            pair = (ret, value);
        }
    }
    if vars.iter().any(|v| !solution.contains_key(v))
        || ambiguous
            .iter()
            .any(|(vars, label)| !vars.iter().any(|v| solution[&v.name].contains(label)))
    {
        return Err(error(
            span,
            "ambiguous_effect",
            "cannot infer a unique least effect set",
        ));
    }
    Ok(solution)
}

#[derive(Clone, Copy, Default)]
struct Binders<'a> {
    types: &'a [String],
    effects: &'a [String],
}

impl Program<'_> {
    pub(super) fn validate_label(&self, e: &Label, variables: &[String], span: Span) -> Result<()> {
        self.check_instance(
            e,
            Binders {
                effects: variables,
                ..Default::default()
            },
            span,
        )
    }
    fn check_instance(&self, e: &Label, vars: Binders, span: Span) -> Result<()> {
        if e.args.is_empty() && (e.name == "Diverge" || vars.effects.contains(&e.name)) {
            return Ok(());
        }
        if let Some(def) = self.interfaces.get(&e.name)
            && def.parameters.len() == e.args.len()
        {
            for arg in &e.args {
                let Index::Name(arg) = arg else {
                    return Err(error(span, "invalid_instance", "expected a type argument"));
                };
                if self.aliases.contains_key(arg) {
                    return Err(error(
                        span,
                        "invalid_instance",
                        "expected a nominal type argument",
                    ));
                }
                self.expand(&Ty::named(arg), vars, span, &mut BTreeSet::new())?;
            }
            return Ok(());
        }
        Err(error(
            span,
            "unknown_effect",
            format!("invalid effect instance '{e}'"),
        ))
    }
    pub(super) fn resolve(&self, ty: &Ty, variables: &[String], span: Span) -> Result<Ty> {
        self.expand(
            ty,
            Binders {
                effects: variables,
                ..Default::default()
            },
            span,
            &mut BTreeSet::new(),
        )
    }
    pub(super) fn operation_type(&self, ty: &Ty, types: &[String], span: Span) -> Result<Ty> {
        self.expand(
            ty,
            Binders {
                types,
                ..Default::default()
            },
            span,
            &mut BTreeSet::new(),
        )
    }
    fn expand(
        &self,
        ty: &Ty,
        vars: Binders,
        span: Span,
        seen: &mut BTreeSet<String>,
    ) -> Result<Ty> {
        match ty {
            Ty::Named(label) => {
                let name = &label.name;
                if let Some(alias) = self.aliases.get(name)
                    && label.args.is_empty()
                {
                    if !seen.insert(name.clone()) {
                        return Err(error(span, "recursive_alias", "cyclic type alias"));
                    }
                    let ty = self.expand(alias, vars, span, seen)?;
                    seen.remove(name);
                    return Ok(ty);
                }
                for index in &label.args {
                    if let Index::Call(n) = index {
                        let Some((_, f)) = self.functions.get(n) else {
                            return Err(error(
                                span,
                                "unknown_value",
                                format!("unknown index function '{n}'"),
                            ));
                        };
                        if !f.params.is_empty()
                            || f.body.is_none()
                            || f.is_static
                            || !f.labels.is_empty()
                            || f.result.is_none()
                        {
                            return Err(error(
                                span,
                                "effectful_index",
                                format!("'{n}' must be a pure total function in a type"),
                            ));
                        }
                    }
                }
                let builtin = matches!(
                    name.as_str(),
                    "Int" | "Str" | "Bool" | "Unit" | "Empty" | "Nat"
                ) || vars.types.contains(name);
                if (builtin && label.args.is_empty())
                    || self.types.get(name) == Some(&label.args.len())
                {
                    return Ok(ty.clone());
                }
                Err(error(
                    span,
                    "unknown_type",
                    format!("unknown or ill-applied type '{label}'"),
                ))
            }
            Ty::Arrow(args, e, out) => {
                for label in e {
                    self.check_instance(label, vars, span)?;
                }
                let args = args
                    .iter()
                    .map(|t| self.expand(t, vars, span, seen))
                    .collect::<Result<_>>()?;
                Ok(Ty::Arrow(
                    args,
                    e.clone(),
                    Box::new(self.expand(out, vars, span, seen)?),
                ))
            }
        }
    }
    pub(super) fn operation(&self, label: &Label, op: &str, span: Span) -> Result<(Params, Ty)> {
        self.validate_label(label, &[], span)?;
        let Some(interface) = self.interfaces.get(&label.name) else {
            return Err(error(
                span,
                "invalid_operation",
                format!("'{label}' has no operations"),
            ));
        };
        let Some(def) = interface.operations.iter().find(|x| x.name == op) else {
            return Err(error(
                span,
                "invalid_operation",
                format!("unknown operation '{label}.{op}'"),
            ));
        };
        let vars = interface
            .parameters
            .iter()
            .cloned()
            .zip(label.args.iter().map(Index::to_string))
            .collect();
        let instantiate = |ty: &Ty| {
            // A type parameter can stand for a whole type, unlike a term index.
            fn apply(ty: &Ty, vars: &Subst) -> Ty {
                match ty {
                    Ty::Named(n) if n.args.is_empty() && vars.contains_key(&n.name) => {
                        Ty::named(&vars[&n.name])
                    }
                    Ty::Named(n) => Ty::Named(instance(n, vars)),
                    Ty::Arrow(xs, e, y) => Ty::Arrow(
                        xs.iter().map(|x| apply(x, vars)).collect(),
                        replace(e, vars, &Rows::new()),
                        Box::new(apply(y, vars)),
                    ),
                }
            }
            self.resolve(&apply(ty, &vars), &[], span)
        };
        let args = def
            .params
            .iter()
            .map(|(n, t)| Ok((n.clone(), instantiate(t)?)))
            .collect::<Result<_>>()?;
        Ok((args, instantiate(&def.reply)?))
    }
    /// Follow latent request dependencies. A negative occurrence or an
    /// unresolved higher-order dependency cannot certify a finite request tree.
    pub(super) fn recursive_interface(&self, root: &Label, span: Span) -> Result<bool> {
        fn latent(ty: &Ty, work: &mut Vec<Label>) {
            if let Ty::Arrow(xs, e, y) = ty {
                work.extend(e.iter().cloned());
                for x in xs {
                    latent(x, work);
                }
                latent(y, work);
            }
        }
        let mut work = vec![root.clone()];
        let mut seen = BTreeSet::new();
        while let Some(label) = work.pop() {
            if !seen.insert(label.clone()) {
                if label == *root {
                    return Ok(true);
                }
                continue;
            }
            if label.name == "Diverge" {
                return Ok(true);
            }
            let Some(interface) = self.interfaces.get(&label.name) else {
                return Ok(true);
            };
            for op in &interface.operations {
                let (params, reply) = self.operation(&label, &op.name, span)?;
                for (_, ty) in params {
                    latent(&ty, &mut work);
                }
                latent(&reply, &mut work);
            }
        }
        Ok(false)
    }
}
