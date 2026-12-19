//! A direct tuple has a source-order prefix of evaluated leaves, shared
//! across arms. Only bindings are rolled back on mismatch. Ordinary record
//! construction (including a stored tuple) never uses this path.
use super::*;

pub(super) fn direct(t: &T) -> Option<&[(String, T)]> {
    let value = match &**t {
        Argument {
            value,
            erased: false,
            ..
        } => value,
        _ => t,
    };
    match &**value {
        Record(tag, fields) if tag.is("#tuple") => Some(fields),
        _ => None,
    }
}

pub(super) enum Shape {
    Leaf(usize),
    Product(Vec<Shape>),
}

impl Shape {
    pub(super) fn collect(term: &T, inputs: &mut VecDeque<T>, layout: &Layout) -> Self {
        if let Some(fields) = direct(term) {
            let tag = T::named("#tuple");
            return Self::Product(
                fields
                    .iter()
                    .map(|(name, field)| {
                        if !layout.keeps(&tag, name)
                            && !matches!(&**field, Argument { execute: true, .. })
                        {
                            Self::collect(&Unit.into(), inputs, layout)
                        } else {
                            Self::collect(field, inputs, layout)
                        }
                    })
                    .collect(),
            );
        }
        let n = inputs.len();
        inputs.push_back(term.clone());
        Self::Leaf(n)
    }

    fn value(&self, prefix: &[Value]) -> Value {
        match self {
            Self::Leaf(i) => prefix[*i].clone(),
            Self::Product(parts) => Value::record(
                T::named("#tuple"),
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, x)| (i.to_string(), x.value(prefix)))
                    .collect(),
            ),
        }
    }

    // A component wildcard reaches its entire value. A whole-arm fallback
    // is different: it does not force any additional components.
    fn attempt(&self, pat: &Pat, trial: &mut Attempt<'_>) -> Option<bool> {
        if let (Self::Product(parts), Pat::Record(_, fields)) = (self, pat) {
            for (part, (_, p)) in parts.iter().zip(fields) {
                if !part.attempt(p, trial)? {
                    return Some(false);
                }
            }
            return Some(true);
        }
        if self.end() > trial.prefix.len() {
            return None;
        }
        Some(
            matches!(pat, Pat::Any)
                || self.value(trial.prefix).matches(
                    pat,
                    &mut trial.bindings,
                    trial.image,
                    trial.layout,
                ),
        )
    }

    fn end(&self) -> usize {
        match self {
            Self::Leaf(i) => i + 1,
            Self::Product(parts) => parts.last().map_or(0, Self::end),
        }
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
    arms: VecDeque<(Pat, T)>,
    env: Context,
}

impl Trial {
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

impl Machine<'_> {
    pub(super) fn advance_product(
        &mut self,
        mut trial: Box<Trial>,
        ready: Option<Value>,
    ) -> Result<Control> {
        if let Some(v) = ready {
            trial.prefix.push(v);
        }
        while let Some((pat, body)) = trial.arms.front() {
            if matches!(pat, Pat::Any) {
                return Ok(Eval(body.clone(), trial.env));
            }
            let mut attempt = Attempt {
                prefix: &trial.prefix,
                image: self.image,
                layout: self.layout,
                bindings: Bindings::new(),
            };
            match trial.shape.attempt(pat, &mut attempt) {
                Some(true) => {
                    trial.env.locals.extend(attempt.bindings);
                    return Ok(Eval(body.clone(), trial.env));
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
