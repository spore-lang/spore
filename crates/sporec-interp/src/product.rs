//! A direct tuple has a source-order prefix of evaluated leaves, shared
//! across arms. Only bindings are rolled back on mismatch. Ordinary record
//! construction (including a stored tuple) never uses this path.
use super::*;

use sporec_exec::product::Shape;

impl Attempt<'_> {
    fn value(&self, shape: &Shape) -> Value {
        match shape {
            Shape::Leaf(i) => self.prefix[*i].clone(),
            Shape::Product(parts) => Value::record(
                T::named("#tuple"),
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, x)| (i.to_string(), self.value(x)))
                    .collect(),
            ),
        }
    }

    // A component wildcard reaches its entire value. A whole-arm fallback
    // is different: it does not force any additional components.
    fn matches(&mut self, shape: &Shape, pat: &Pat) -> Option<bool> {
        if let (Shape::Product(parts), Pat::Record(_, fields)) = (shape, pat) {
            for (part, (_, p)) in parts.iter().zip(fields) {
                if !self.matches(part, p)? {
                    return Some(false);
                }
            }
            return Some(true);
        }
        if shape.end() > self.prefix.len() {
            return None;
        }
        Some(
            matches!(pat, Pat::Any)
                || self
                    .value(shape)
                    .matches(pat, &mut self.bindings, self.image, self.layout),
        )
    }
}

struct Attempt<'a> {
    prefix: &'a [Value],
    image: &'a Image,
    layout: &'a Layout,
    bindings: Bindings,
}

pub(super) struct Trial {
    shape: Shape,
    inputs: VecDeque<T>,
    prefix: Vec<Value>,
    arms: VecDeque<Arm>,
    env: Context,
}

impl Trial {
    pub(super) fn saved(value: Value, arms: impl Iterator<Item = Arm>, env: Context) -> Box<Self> {
        Box::new(Self {
            shape: Shape::Leaf(0),
            inputs: VecDeque::new(),
            prefix: vec![value],
            arms: arms.collect(),
            env,
        })
    }

    pub(super) fn new(value: &T, arms: &Alternatives, env: Context, layout: &Layout) -> Box<Self> {
        let mut inputs = VecDeque::new();
        let shape = Shape::collect(value, &mut inputs, layout);
        Box::new(Self {
            shape,
            inputs,
            prefix: vec![],
            arms: arms.clone().into(),
            env,
        })
    }
}

pub(super) struct Guard {
    retry: Box<Trial>,
    tests: VecDeque<(Pat, T)>,
    body: T,
    scope: Context,
}

impl Machine<'_> {
    pub(super) fn start_guard(
        &mut self,
        (arm, body): Arm,
        bindings: Bindings,
        retry: Box<Trial>,
    ) -> Control {
        let mut scope = retry.env.clone();
        scope.locals.extend(bindings);
        self.next_guard(Box::new(Guard {
            retry,
            tests: arm.guards.into(),
            body,
            scope,
        }))
    }

    fn next_guard(&mut self, guard: Box<Guard>) -> Control {
        let Some((_, test)) = guard.tests.front() else {
            return Eval(guard.body, guard.scope);
        };
        let step = Eval(test.clone(), guard.scope.clone());
        self.stack.push(Frame::Guard(guard));
        step
    }

    pub(super) fn resume_guard(&mut self, mut guard: Box<Guard>, value: Value) -> Result<Control> {
        let (pattern, _) = guard.tests.pop_front().unwrap();
        if value.matches(&pattern, &mut guard.scope.locals, self.image, self.layout) {
            Ok(self.next_guard(guard))
        } else {
            self.advance_product(guard.retry, None)
        }
    }

    pub(super) fn advance_product(
        &mut self,
        mut trial: Box<Trial>,
        ready: Option<Value>,
    ) -> Result<Control> {
        if let Some(v) = ready {
            trial.prefix.push(v);
        }
        while let Some((arm, _)) = trial.arms.front() {
            let mut attempt = Attempt {
                prefix: &trial.prefix,
                image: self.image,
                layout: self.layout,
                bindings: Bindings::new(),
            };
            let matched = if matches!(arm.pattern, Pat::Any) {
                Some(true)
            } else {
                attempt.matches(&trial.shape, &arm.pattern)
            };
            match matched {
                Some(true) => {
                    let (arm, body) = trial.arms.pop_front().unwrap();
                    if !arm.guards.is_empty() {
                        return Ok(self.start_guard((arm, body), attempt.bindings, trial));
                    }
                    trial.env.locals.extend(attempt.bindings);
                    return Ok(Eval(body, trial.env));
                }
                Some(false) => {
                    trial.arms.pop_front();
                }
                None => {
                    let x = trial.inputs.pop_front().ok_or("missing tuple component")?;
                    let env = trial.env.clone();
                    self.stack.push(Frame::Product(trial));
                    return Ok(Eval(x, env));
                }
            }
        }
        Err("no arm covers this tuple".into())
    }
}
