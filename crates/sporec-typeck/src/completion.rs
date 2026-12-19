//! Checking-mode construction. Follow checked upward projections first.
//! Only the distinguished input may be recursively constructed. Other
//! components are fixed defaults, determined indices or local evidence.
use super::*;
use world::outer;

pub(super) fn project_fields(t: &T, object: &T) -> T {
    if let Select(base, k) = &**t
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
    pub(super) fn default_value(&mut self, key: &str, view: &T) -> Result<T> {
        self.definition(key)?;
        let d = &self.world.defs[key];
        let Some(def) = self.report.image.definitions.get(key) else {
            return Err(d.error("cyclic_default", "a field default depends on itself"));
        };
        let Lambda(_, body) = &**self.open_body(key, &def.body) else {
            return Err(d.error("invalid_default", "missing field binder"));
        };
        Ok(body.sub(&self.member_subst(outer(key), view)))
    }

    pub(super) fn descending(&self, previous: &T, next: &T) -> bool {
        previous.args().iter().any(|arg| {
            let t = self.whnf(arg);
            t == *next || t.any(&|f| f == &**next)
        })
    }

    pub(super) fn convert_record(
        &mut self,
        env: &Env,
        v: &Value,
        to: &T,
        x: &Expr,
    ) -> Result<Option<Value>> {
        let Some(q) = to.head() else { return Ok(None) };
        if !self.world.inputs.contains_key(q) {
            return Ok(None);
        }
        self.layout(q)?;
        if let Some(previous) = self.constructing.iter().rev().find(|t| t.head() == Some(q))
            && !self.descending(previous, to)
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

    fn construct_from(&mut self, env: &Env, v: &Value, to: &T, x: &Expr) -> Result<Value> {
        let n = to.head().unwrap();
        let name = self.world.inputs[n].item.name.node.clone();
        let fields = self.fields(to);
        let mut pending = vec![];
        let mut holes = vec![];
        let key = self.key("input");
        let input = T::local(&key);
        for (i, (k, q, view)) in fields.iter().enumerate() {
            let part = if *k == name {
                input.clone()
            } else if self.world.defs[q].item.body.is_some() {
                self.default_value(q, view)?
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
        let (_, field, view) = fields
            .iter()
            .find(|(k, _, _)| k == &name)
            .ok_or_else(|| error(x.span, "invalid_from", "missing input"))?;
        let input_type = self.member_type_at(field, view, &term, to)?;
        let want = self.whnf(&project_fields(&input_type, &term));
        self.constrain(env, &want, &v.ty, &mut solved, x.span)?;
        let want = want.solved(&solved);
        if want.open() {
            return Err(error(
                x.span,
                "ambiguous_argument",
                format!("cannot determine the type of '{name}'"),
            ));
        }
        let value = self.expect(env, v.clone(), &want, x)?;
        let mut ctx = env.clone();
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
                let member = self.member_type_at(q, view, &term, to)?;
                let expected = self.reduce(&ctx, &project_fields(&member, &term).solved(&solved));
                if expected.open() {
                    later.push((i, var));
                    continue;
                }
                let erased = self.world.defs[q].item.erased;
                let mut scope = ctx.clone();
                scope.static_position |= erased;
                if let Some(answer) = solved.get(&var) {
                    // Even a determined carrier has to respect its level.
                    let answer = answer.solved(&solved);
                    if let Universe(h) = &*expected {
                        self.equate_levels(&self.height(&scope, &answer), h, x.span)?;
                    } else if let Some(actual) = self.neutral_type(&scope, &answer)
                        && !self.compatible(&scope, &actual, &expected)
                    {
                        return Err(self.problem(x, &expected, &actual));
                    }
                } else {
                    let answer = self.evidence(&scope, &expected, x.span).map_err(|mut p| {
                        p.message = format!("cannot complete '{k}' in {to}. {}", p.message);
                        p
                    })?;
                    solved.insert(var, answer);
                }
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
        let result = Record(to.clone(), values).into();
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
