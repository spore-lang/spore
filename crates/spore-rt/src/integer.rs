use super::{BigInt, Node, Result, Value};
use num_bigint::Sign;
use std::rc::Rc;

impl Value {
    pub fn int(n: impl Into<BigInt>) -> Self {
        Self(Rc::new(Node::Int(n.into())))
    }
    pub fn decimal(s: &str) -> Result<Self> {
        s.parse::<BigInt>()
            .map(Self::int)
            .map_err(|e| e.to_string())
    }
    pub fn integer(&self) -> Result<&BigInt> {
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
                .integer(),
            _ => Err("not an integer".into()),
        }
    }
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
