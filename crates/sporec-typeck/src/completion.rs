//! Checking-mode construction. Follow checked upward projections first.
//! Only the retained input can be recursively constructed. Every erased
//! witness needs evidence, even if explicit construction has a default.
use super::*;

pub(super) fn project_fields(t: &T, object: &T) -> T {
    if let Select(base, core::Projection { name: k, .. }) = &**t
        && base == object
        && let Record(_, fields) = &**object
        && let Some((_, v)) = fields.iter().find(|(n, _)| n == k)
    {
        return v.clone();
    }
    t.map(&mut |x| project_fields(x, object))
}

impl Checker {
    /// Field defaults are checked outside the receiver scope. Applying a
    /// default must never rebuild a partial record or replay an initializer.
    pub(super) fn default_value(
        &mut self,
        env: &Env,
        key: &str,
        view: &T,
        span: Span,
    ) -> Result<T> {
        self.definition(key)?;
        let sub = self.instance_substitution(env, key, view, span)?;
        let d = &self.world.defs[key];
        let Some(def) = self.report.image.definitions.get(key) else {
            return Err(d.error("cyclic_default", "a field default depends on itself"));
        };
        let Lambda(_, body) = &**self.open_body(key, &def.body) else {
            return Err(d.error("invalid_default", "missing field binder"));
        };
        let body = self.resolve_levels(&self.resolve_levels(body).sub(&sub));
        Ok(Specialized(key.into(), vec![view.clone()], body).into())
    }

    pub(super) fn descending(&self, env: &Env, previous: &T, next: &T) -> bool {
        previous.args().iter().any(|arg| {
            let t = self.reduce(env, arg);
            t == *next || t.any(&|f| f == &**next)
        })
    }

    fn refinement<'a>(&self, ty: &'a T) -> Option<&'a str> {
        let name = ty.head()?;
        (self.world.field_rules.get(name)?.item.kind == Kind::Refines).then_some(name)
    }

    pub(super) fn accepts_base(&self, env: &Env, actual: &T, expected: &T) -> bool {
        if self.compatible(env, actual, expected) {
            return true;
        }
        let mut base = self.reduce(env, expected);
        let mut seen = BTreeMap::new();
        while let Some(name) = self.refinement(&base) {
            if let Some(previous) = seen.insert(name.to_owned(), base.clone())
                && !self.descending(env, &previous, &base)
            {
                return false;
            }
            let Some((_, input)) = self.projection(&base) else {
                return false;
            };
            base = self.reduce(env, &input);
        }
        !seen.is_empty() && self.compatible(env, actual, &base)
    }

    pub(super) fn convert_record(
        &mut self,
        env: &Env,
        v: Option<&Value>,
        to: &T,
        x: &Expr,
    ) -> Result<Option<Value>> {
        let Some(q) = self.refinement(to) else {
            return Ok(None);
        };
        self.layout(q)?;
        if let Some(previous) = self.constructing.iter().rev().find(|t| t.head() == Some(q))
            && !self.descending(env, previous, to)
        {
            return Err(error(
                x.span,
                "construction_cycle",
                "a nested input must be a strict subterm of the preceding instance",
            ));
        }
        self.constructing.push(to.clone());
        let result = self.construct_from(env, v, to, x);
        self.constructing.pop();
        result.map(Some)
    }

    fn construct_from(&mut self, env: &Env, v: Option<&Value>, to: &T, x: &Expr) -> Result<Value> {
        let (name, want) = self
            .projection(to)
            .ok_or_else(|| error(x.span, "construction_cycle", "recursive refinement input"))?;
        if want.open() {
            return Err(error(
                x.span,
                "ambiguous_argument",
                format!("cannot determine the type of '{name}'"),
            ));
        }
        let value = match v {
            Some(value) => self.expect(env, value.clone(), &want, x)?,
            None => self.infer(env, x, Some(&want))?,
        };
        let fields = self.fields(to);
        let mut pending = vec![];
        let mut holes = vec![];
        let key = self.key("input");
        let input = T::local(&key);
        for (i, (k, q, _)) in fields.iter().enumerate() {
            let part = if *k == name {
                input.clone()
            } else {
                if !self.world.visible(q, &env.scope) {
                    return Err(error(
                        x.span,
                        "private_member",
                        format!("cannot supply '{q}' here"),
                    ));
                }
                let slot = self.key(k);
                holes.push((i, slot.clone()));
                T::unknown(&slot)
            };
            pending.push((k.clone(), part))
        }
        let term = T::from(Record(to.clone(), pending.clone()));
        let mut solved = Subst::new();
        let mut ctx = env.logic();
        ctx.insert(&key, &Slot::new(key.clone(), value.ty.clone()));
        if value.flow.is_pure() {
            ctx.facts.push((input.clone(), value.term.clone()));
        }
        // Solve in dependency order, including fields preceding the input.
        // Never use a hole of this very record as a source of evidence.
        while !holes.is_empty() {
            let count = holes.len();
            let mut later = vec![];
            for (i, var) in holes {
                let (k, q, view) = &fields[i];
                let member = self.member_type_at(&ctx, q, view, &term, to)?;
                let expected = project_fields(&member, &term).solved(&solved);
                if expected.open() && self.reduce(&ctx, &expected).open() {
                    later.push((i, var));
                    continue;
                }
                let answer = self.evidence(&ctx, &expected, x.span).map_err(|mut p| {
                    p.message = format!("cannot complete '{k}' in {to}. {}", p.message);
                    p
                })?;
                solved.insert(var, answer);
            }
            if later.len() == count {
                return Err(error(
                    x.span,
                    "construction_cycle",
                    "undetermined or cyclic field dependencies",
                ));
            }
            holes = later;
        }
        let mut values = vec![];
        for ((k, t), (_, q, _)) in pending.into_iter().zip(&fields) {
            values.push((
                k,
                t.solved(&solved)
                    .argument(false, self.world.defs[q].item.erased),
            ));
        }
        let result = self.indexed_record(env, to, values, x.span)?;
        let term = Let(
            key,
            value.term.argument(!value.flow.is_pure(), false),
            result,
        );
        Ok(Value::new(term, to.clone()).with(value.flow))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_members_do_not_declare_record_conversions() {
        let source = "type Box { pub field from: Int; }
            type Other { pub fn from(n: Int) -> Int { n } }
            static ok: Box = Box { from: Other.from(1) };";
        check(&[ast::parse(source).unwrap()]).unwrap();
        let invalid = ast::parse(&format!("{source} static bad: Box = 1;")).unwrap();
        assert_eq!(check(&[invalid]).unwrap_err().code, "type_mismatch");
    }
}
