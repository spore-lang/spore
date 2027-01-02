//! Pure numeric operations. Callers evaluate operands and construct Core or
//! runtime values. No operation here depends on a world or an evaluation budget.
#![forbid(unsafe_code)]

use num_bigint::{BigInt, Sign};
use num_integer::Integer;

pub mod bytes;
pub mod float;
pub mod machine_int;
pub mod rational;

type Result<T> = std::result::Result<T, String>;

/// Euclidean division for `Int`, with a nonnegative remainder for either sign
/// of the divisor. Machine integers use truncating division instead.
pub fn divide(a: &BigInt, b: &BigInt) -> Option<(BigInt, BigInt)> {
    if b.sign() == Sign::NoSign {
        return None;
    }
    let (mut q, mut r) = a.div_rem(b);
    if r.sign() == Sign::Minus {
        if b.sign() == Sign::Minus {
            q += 1;
            r -= b
        } else {
            q -= 1;
            r += b
        }
    }
    Some((q, r))
}

#[cfg(test)]
mod tests {
    use super::{divide, rational::Rational};

    #[test]
    fn integers_have_euclidean_remainders_even_for_negative_divisors() {
        for (x, y, q, r) in [
            (-5, 2, -3, 1),
            (-5, -2, 3, 1),
            (5, -2, -2, 1),
            (-6, -2, 3, 0),
        ] {
            assert_eq!(divide(&x.into(), &y.into()), Some((q.into(), r.into())));
        }
        assert_eq!(divide(&1.into(), &0.into()), None);
    }

    #[test]
    fn rational_construction_preserves_the_denominator_invariant() {
        for n in [0, 1] {
            assert!(Rational::from_parts(n.into(), 0u8.into()).is_none());
            assert!(Rational::from_pair(n.into(), 0.into()).is_none());
        }
        let r = Rational::from_pair(10.into(), (-4).into()).unwrap();
        assert_eq!(r.numerator(), &(-5).into());
        assert_eq!(r.denominator(), &2u8.into());
        assert_eq!(r.floor(), (-3).into());
        assert_eq!(r.ceil(), (-2).into());
        assert_eq!(r.trunc(), (-2).into());
        assert!(r.divide(&Rational::zero()).is_none());
    }
}
