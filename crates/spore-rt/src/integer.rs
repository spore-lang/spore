use super::{BigInt, Node, Result, Runtime, Value};
use num_bigint::Sign;
use std::{cell::OnceCell, rc::Rc};

// Keep machine-sized results unboxed inside the node. The public API
// still lends a BigInt, materialized only if a consumer needs that view.
pub(super) enum Int {
    Small(i64, OnceCell<BigInt>),
    Large(BigInt),
}

impl Int {
    pub(super) fn big(&self) -> &BigInt {
        match self {
            Self::Small(n, view) => view.get_or_init(|| BigInt::from(*n)),
            Self::Large(n) => n,
        }
    }
}

impl Value {
    pub fn natural(n: BigInt) -> Self {
        Self(Rc::new(Node::Natural(n)))
    }
    pub fn nat(&self) -> Result<&BigInt> {
        match &*self.0 {
            Node::Natural(n) => Ok(n),
            _ => Err("not a natural number".into()),
        }
    }
    pub fn int(n: impl Into<BigInt>) -> Self {
        let n = n.into();
        match i64::try_from(&n) {
            Ok(value) => Self::small_int(value),
            Err(_) => Self(Rc::new(Node::Int(Int::Large(n)))),
        }
    }
    // Share only a bounded set of immutable results.
    pub(super) fn small_int(n: i64) -> Self {
        thread_local! {
            static SMALL: [OnceCell<Value>; 256] = const { [const { OnceCell::new() }; 256] };
        }
        let build = || Self(Rc::new(Node::Int(Int::Small(n, OnceCell::new()))));
        match u8::try_from(n) {
            Ok(i) => SMALL.with(|values| values[usize::from(i)].get_or_init(build).clone()),
            Err(_) => build(),
        }
    }
    pub fn decimal(s: &str) -> Result<Self> {
        s.parse::<BigInt>()
            .map(Self::int)
            .map_err(|e| e.to_string())
    }
    pub fn integer(&self) -> Result<&BigInt> {
        Ok(self.operand()?.big())
    }
    pub(super) fn operand(&self) -> Result<&Int> {
        match &*self.0 {
            Node::Int(n) => Ok(n),
            Node::Record {
                tag: "builtin.Refined",
                fields,
                ..
            } => fields
                .iter()
                .find(|(k, _)| *k == "value")
                .ok_or("missing refined input")?
                .1
                .operand(),
            _ => Err("not an integer".into()),
        }
    }
}

impl Runtime {
    pub fn fold_nat(&mut self, mut acc: Value, step: &Value, n: &BigInt) -> Result<Value> {
        let mut k = BigInt::from(0);
        while &k < n {
            acc = self.call(step.clone(), vec![Value::natural(k.clone()), acc])?;
            k += 1;
        }
        Ok(acc)
    }
    pub fn split_int(&mut self, positive: &Value, negative: &Value, n: &BigInt) -> Result<Value> {
        let (step, k) = if n.sign() == Sign::Minus {
            (negative, -n - 1)
        } else {
            (positive, n.clone())
        };
        self.call(step.clone(), vec![Value::natural(k)])
    }
}

pub fn render_nat(out: &mut String, n: &BigInt) -> Result<()> {
    let count = usize::try_from(n).map_err(|_| "natural number too large to print in unary")?;
    out.try_reserve(
        count
            .checked_mul(25)
            .ok_or("natural number too large to print in unary")?,
    )
    .map_err(|_| "insufficient space for unary natural")?;
    for _ in 0..count {
        out.push_str("Nat.Succ { previous: ");
    }
    out.push_str("Nat.Zero {}");
    for _ in 0..count {
        out.push_str(" }");
    }
    Ok(())
}

pub fn divide(a: &BigInt, b: &BigInt) -> Result<(BigInt, BigInt)> {
    if b.sign() == Sign::NoSign {
        return Err("division by zero".into());
    }
    let mut r = a % b;
    if r.sign() == Sign::Minus {
        r += BigInt::from(b.magnitude().clone());
    }
    Ok(((a - &r) / b, r))
}
