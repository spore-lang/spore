use super::*;
use types::{Rows, Subst, replace, solve};

pub(super) struct Analysis {
    pub ty: Ty,
    pub row: Row,
    // The only resource tracked linearly is a scoped resumption.
    used: BTreeSet<String>,
}
impl Analysis {
    fn pure(ty: Ty) -> Self {
        Self {
            ty,
            row: Row::new(),
            used: BTreeSet::new(),
        }
    }
    fn then(&mut self, other: Self, span: Span) -> Result<()> {
        if let Some(k) = self.used.intersection(&other.used).next() {
            return Err(error(
                span,
                "resume_twice",
                format!("continuation '{k}' already consumed"),
            ));
        }
        self.row.extend(other.row);
        self.used.extend(other.used);
        Ok(())
    }
    fn branch(&mut self, other: Self, span: Span) -> Result<()> {
        if compatible(&self.ty, &other.ty) {
            self.ty = other.ty;
        } else {
            require(&other.ty, &self.ty, span)?;
        }
        self.row.extend(other.row);
        self.used.extend(other.used);
        Ok(())
    }
}
fn require(actual: &Ty, expected: &Ty, span: Span) -> Result<()> {
    if compatible(actual, expected) {
        Ok(())
    } else {
        Err(error(
            span,
            "type_mismatch",
            format!("expected {expected}, found {actual}"),
        ))
    }
}
#[derive(Default, Clone)]
struct Scope {
    values: BTreeMap<String, Ty>,
    resumes: BTreeMap<String, (Ty, Ty)>,
    forbidden: BTreeSet<String>,
}
impl Scope {
    fn bind(&mut self, name: &str, ty: Ty, span: Span) -> Result<()> {
        if self.resumes.contains_key(name) || self.forbidden.contains(name) {
            return Err(error(
                span,
                "resume_escape",
                "cannot rebind a scoped continuation",
            ));
        }
        if name != "_" {
            self.values.insert(name.into(), ty);
        }
        Ok(())
    }
    fn nested(&self) -> Self {
        let mut inner = self.clone();
        inner
            .forbidden
            .extend(std::mem::take(&mut inner.resumes).into_keys());
        inner
    }
}
struct Context<'a, 'p> {
    program: &'a Program<'p>,
    recursive: &'a BTreeMap<String, Row>,
}

pub(super) fn result_constraint(expr: &Expr) -> Option<Ty> {
    match &expr.node {
        Term::Binary(op, ..) if matches!(op.as_str(), "+" | "-" | "*") => Some(Ty::named("Int")),
        Term::Binary(..) | Term::Bool(_) => Some(Ty::named("Bool")),
        Term::Int(_) => Some(Ty::named("Int")),
        Term::Nat(_) => Some(Ty::named("Nat")),
        Term::Str(_) => Some(Ty::named("Str")),
        Term::Unit => Some(Ty::named("Unit")),
        Term::If(_, a, b)
        | Term::MatchNat {
            zero: a, succ: b, ..
        } => result_constraint(a).or_else(|| result_constraint(b)),
        Term::Let(_, _, x) => result_constraint(x),
        _ => None,
    }
}

pub(super) fn body(
    program: &Program,
    f: &Function,
    recursive: &BTreeMap<String, Row>,
    total: bool,
) -> Result<Analysis> {
    let mut scope = Scope::default();
    for (n, t) in &f.params {
        scope.bind(n, program.resolve(t, &f.variables, f.span)?, f.span)?;
    }
    let result = program
        .declarations
        .get(&f.name)
        .copied()
        .unwrap_or(f)
        .result
        .as_ref()
        .map(|t| program.resolve(t, &f.variables, f.span))
        .transpose()?;
    let ctx = Context { program, recursive };
    let body = f.body.as_ref().unwrap();
    let mut value = ctx.expr(body, &scope, result.as_ref())?;
    // Constructing a returned closure finishes immediately. An unproved
    // recursive cycle through its body belongs on the latent arrow.
    if !total
        && matches!(body.node, Term::Lambda(..))
        && let Ty::Arrow(_, row, _) = &mut value.ty
    {
        row.insert(Label::plain("Diverge"));
    }
    if let Some(t) = &result {
        require(&value.ty, t, f.span)?;
    }
    Ok(value)
}

impl Context<'_, '_> {
    fn expr(&self, expr: &Expr, env: &Scope, expected: Option<&Ty>) -> Result<Analysis> {
        let span = expr.span;
        let pure = |n| Ok(Analysis::pure(Ty::named(n)));
        match &expr.node {
            Term::Unit => pure("Unit"),
            Term::Int(_) => pure("Int"),
            Term::Bool(_) => pure("Bool"),
            Term::Str(_) => pure("Str"),
            Term::Nat(None) => pure("Nat"),
            Term::Nat(Some(previous)) => {
                let value = self.expr(previous, env, None)?;
                require(&value.ty, &Ty::named("Nat"), span)?;
                Ok(value)
            }
            Term::Var(n) => {
                if env.resumes.contains_key(n) || env.forbidden.contains(n) {
                    return Err(error(
                        span,
                        "resume_escape",
                        "continuation may only be called directly inside its arm",
                    ));
                }
                let ty = env
                    .values
                    .get(n)
                    .or_else(|| self.program.report.signatures.get(n))
                    .ok_or_else(|| {
                        error(
                            span,
                            "unknown_value",
                            format!("unknown value '{n}' or missing recursive result annotation"),
                        )
                    })?;
                Ok(Analysis::pure(ty.clone()))
            }
            Term::Let(n, value, body) => {
                let value = self.expr(value, env, None)?;
                let mut locals = env.clone();
                locals.bind(n, value.ty.clone(), span)?;
                let mut result = self.expr(body, &locals, expected)?;
                result.then(value, span)?;
                Ok(result)
            }
            Term::Lambda(names, body) => {
                let (inputs, out) = match expected {
                    Some(Ty::Arrow(xs, _, y)) if xs.len() == names.len() => {
                        (xs.clone(), Some(y.as_ref()))
                    }
                    _ if names.is_empty() => (vec![], None),
                    _ => {
                        return Err(error(
                            span,
                            "lambda_type",
                            "cannot determine lambda parameters",
                        ));
                    }
                };
                let mut scope = env.nested();
                for (n, t) in names.iter().zip(&inputs) {
                    scope.bind(n, t.clone(), span)?;
                }
                let result = self.expr(body, &scope, out)?;
                Ok(Analysis::pure(Ty::Arrow(
                    inputs,
                    result.row,
                    Box::new(result.ty),
                )))
            }
            Term::Call(f, args) => self.call(f, args, env, span),
            Term::Binary(op, a, b) => {
                let mut x = self.expr(a, env, None)?;
                let y = self.expr(b, env, None)?;
                require(&x.ty, &Ty::named("Int"), a.span)?;
                require(&y.ty, &x.ty, b.span)?;
                x.then(y, span)?;
                if !matches!(op.as_str(), "+" | "-" | "*") {
                    x.ty = Ty::named("Bool");
                }
                Ok(x)
            }
            Term::If(test, yes, no) => {
                let cond = self.expr(test, env, None)?;
                require(&cond.ty, &Ty::named("Bool"), test.span)?;
                let mut out = self.expr(yes, env, expected)?;
                out.branch(self.expr(no, env, expected)?, span)?;
                out.then(cond, span)?;
                Ok(out)
            }
            Term::MatchNat {
                value,
                zero,
                previous,
                succ,
            } => {
                let input = self.expr(value, env, None)?;
                require(&input.ty, &Ty::named("Nat"), value.span)?;
                let mut local = env.clone();
                local.bind(previous, input.ty.clone(), span)?;
                let mut out = self.expr(zero, env, expected)?;
                out.branch(self.expr(succ, &local, expected)?, span)?;
                out.then(input, span)?;
                Ok(out)
            }
            Term::Perform(label, name, args) => {
                let (params, reply) = self.program.operation(label, name, span)?;
                let mut result = Analysis::pure(reply);
                let names = self.arguments(&params, args, env, &mut result, span)?;
                result.ty = substitute(&result.ty, &names, &Rows::new());
                result.row.insert(label.clone());
                Ok(result)
            }
            Term::Handle(value, handler) => self.handle(value, handler, env, span, expected),
        }
    }
    fn arguments(
        &self,
        params: &Params,
        args: &[Expr],
        env: &Scope,
        result: &mut Analysis,
        span: Span,
    ) -> Result<Subst> {
        if args.len() != params.len() {
            return Err(error(span, "arity", "wrong operation arity"));
        }
        let mut names = Subst::new();
        for ((n, t), arg) in params.iter().zip(args) {
            let t = substitute(t, &names, &Rows::new());
            let v = self.expr(arg, env, Some(&t))?;
            require(&v.ty, &t, arg.span)?;
            result.then(v, arg.span)?;
            names.insert(n.clone(), stable(arg));
        }
        Ok(names)
    }
    fn call(&self, f: &Expr, args: &[Expr], env: &Scope, span: Span) -> Result<Analysis> {
        if let Term::Var(n) = &f.node
            && let Some((reply, answer)) = env.resumes.get(n)
        {
            let [arg] = args else {
                return Err(error(span, "arity", "expected a single reply"));
            };
            let value = self.expr(arg, env, Some(reply))?;
            require(&value.ty, reply, arg.span)?;
            let mut out = Analysis::pure(answer.clone());
            out.used.insert(n.clone());
            // Reinstalling the handler adds the same residual row. In a union
            // constraint R = R ∪ other, only 'other' contributes to the least R.
            out.then(value, span)?;
            return Ok(out);
        }
        let mut callee = self.expr(f, env, None)?;
        let Ty::Arrow(inputs, mut row, result) = callee.ty else {
            return Err(error(span, "not_callable", "expected a function"));
        };
        if inputs.len() != args.len() {
            return Err(error(span, "arity", "wrong number of arguments"));
        }
        let mut names = Subst::new();
        let mut vars = &[][..];
        if let Term::Var(n) = &f.node
            && !env.values.contains_key(n)
            && let Some((_, func)) = self.program.functions.get(n)
            && !func.is_static
        {
            vars = &func.variables;
            if let Some(needed) = self.recursive.get(n) {
                row = needed.clone();
            }
            for ((n, _), arg) in func.params.iter().zip(args) {
                names.insert(n.clone(), stable(arg));
            }
        }
        let mut actuals = vec![];
        callee.ty = *result;
        for (arg, param) in args.iter().zip(&inputs) {
            let value = self.expr(arg, env, Some(param))?;
            actuals.push(value.ty.clone());
            callee.then(value, arg.span)?;
        }
        let rows = solve(&inputs, &actuals, vars, span)?;
        for ((actual, param), arg) in actuals.iter().zip(&inputs).zip(args) {
            require(actual, &substitute(param, &names, &rows), arg.span)?;
        }
        callee.row.extend(replace(&row, &names, &rows));
        callee.ty = substitute(&callee.ty, &names, &rows);
        Ok(callee)
    }

    fn handle(
        &self,
        value: &Expr,
        handler: &Handler,
        env: &Scope,
        span: Span,
        expected: Option<&Ty>,
    ) -> Result<Analysis> {
        let mut out = self.expr(value, env, None)?;
        let mut covered: BTreeMap<&Label, BTreeSet<&String>> = BTreeMap::new();
        for arm in &handler.arms {
            if !covered
                .entry(&arm.label)
                .or_default()
                .insert(&arm.operation)
            {
                return Err(error(
                    arm.body.span,
                    "duplicate_operation",
                    "repeated handler arm",
                ));
            }
            self.program
                .operation(&arm.label, &arm.operation, arm.body.span)?;
        }
        for (label, ops) in covered {
            if ops.len() != self.program.interfaces[&label.name].operations.len() {
                return Err(error(
                    span,
                    "incomplete_handler",
                    format!("missing operations of '{label}'"),
                ));
            }
            out.row.remove(label);
            if self.program.recursive_interface(label, span)? {
                out.row.insert(Label::plain("Diverge"));
            }
        }
        let outer = env.nested();
        if let Some((name, body)) = &handler.returned {
            let mut local = outer.clone();
            local.bind(name, out.ty.clone(), span)?;
            let result = self.expr(body, &local, expected)?;
            out.ty = result.ty.clone();
            out.then(result, span)?;
        }
        for arm in &handler.arms {
            let (params, reply) =
                self.program
                    .operation(&arm.label, &arm.operation, arm.body.span)?;
            if params.len() != arm.args.len() {
                return Err(error(span, "arity", "wrong handler arity"));
            }
            let mut local = outer.clone();
            let mut names = Subst::new();
            let mut seen = BTreeSet::new();
            for ((n, t), arg) in params.iter().zip(&arm.args) {
                if arg != "_" && !seen.insert(arg) {
                    return Err(error(span, "duplicate_name", "repeated handler parameter"));
                }
                local.bind(arg, substitute(t, &names, &Rows::new()), span)?;
                names.insert(n.clone(), arg.clone());
            }
            let reply = substitute(&reply, &names, &Rows::new());
            if let Some(k) = &arm.resume
                && k != "_"
            {
                if seen.contains(k) || local.forbidden.contains(k) {
                    return Err(error(span, "duplicate_name", "duplicate continuation name"));
                }
                local
                    .resumes
                    .insert(k.clone(), (reply.clone(), out.ty.clone()));
            }
            let expected = if arm.resume.is_some() {
                &out.ty
            } else {
                &reply
            };
            let result = self.expr(&arm.body, &local, Some(expected))?;
            require(&result.ty, expected, arm.body.span)?;
            // Arm requests escape. Only the handled body loses these labels.
            out.row.extend(result.row);
        }
        Ok(out)
    }
}

/// A computation is evaluated once. Its result can only escape under a
/// stable name that the surrounding signature can actually refer to.
fn stable(e: &Expr) -> String {
    if let Term::Var(n) = &e.node {
        n.clone()
    } else {
        format!("#{}", e.span.start)
    }
}
