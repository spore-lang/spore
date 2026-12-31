use super::{BigInt, Node, Result, Runtime, Value};
use num_bigint::Sign;
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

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
    fn boxed_int(n: i64) -> Self {
        Self(Rc::new(Node::Int(Int::Small(n, OnceCell::new()))))
    }

    pub(super) fn small_int(n: i64) -> Self {
        thread_local! {
            static SMALL: [OnceCell<Value>; 256] = const { [const { OnceCell::new() }; 256] };
            static POOL: RefCell<[Option<Value>; 256]> = const { RefCell::new([const { None }; 256]) };
        }
        if let Ok(i) = u8::try_from(n) {
            return SMALL.with(|values| {
                values[usize::from(i)]
                    .get_or_init(|| Self::boxed_int(n))
                    .clone()
            });
        }
        // Multiplicative hashing also spreads inputs with many low zero bits.
        // A miss probes just one cell. Never pool large integers or other nodes.
        let i = (n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56;
        POOL.with_borrow_mut(|pool| Self::reuse_int(&mut pool[i as usize], n))
    }

    fn reuse_int(slot: &mut Option<Value>, n: i64) -> Self {
        let cached = slot.get_or_insert_with(|| Self::boxed_int(n));
        if matches!(&*cached.0, Node::Int(Int::Small(old, _)) if *old == n) {
            return cached.clone();
        }
        if let Some(Node::Int(Int::Small(old, view))) = Rc::get_mut(&mut cached.0) {
            // The pool is the sole owner. Discard the previous BigInt view.
            *old = n;
            view.take();
        } else {
            // Leave live aliases untouched, but do not let a long-lived
            // constant block this cache slot for the rest of the program.
            *cached = Self::boxed_int(n);
        }
        cached.clone()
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

#[test]
fn a_pooled_integer_changes_only_after_its_last_alias_dies() {
    let mut slot = None;
    let first = Value::reuse_int(&mut slot, i64::MAX);
    let alias = Value::reuse_int(&mut slot, i64::MAX);
    assert!(Rc::ptr_eq(&first.0, &alias.0));
    drop(first);

    let view = alias.integer().unwrap();
    let collision = Value::reuse_int(&mut slot, i64::MIN);
    assert_eq!(collision.integer().unwrap(), &BigInt::from(i64::MIN));
    let replacement = Rc::as_ptr(&collision.0);
    assert!(Rc::ptr_eq(&collision.0, &slot.as_ref().unwrap().0));
    drop(collision);

    let next = Value::reuse_int(&mut slot, -1000);
    assert_eq!(Rc::as_ptr(&next.0), replacement);
    assert_eq!(next.integer().unwrap(), &BigInt::from(-1000));
    assert_eq!(view, &BigInt::from(i64::MAX));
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
    spore_numeric::divide(a, b).ok_or_else(|| "division by zero".into())
}
