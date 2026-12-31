//! IEEE 754 representations and exact rounding of a nonnegative ratio with
//! a separate sign, including negative zero.
use num_bigint::BigUint;
use num_integer::Integer;
use std::{cmp::Ordering, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FloatBits {
    F32(u32),
    F64(u64),
}

impl fmt::Display for FloatBits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::F32(bits) => write!(f, "numeric.F32.from_bits({bits}u32)"),
            Self::F64(bits) => write!(f, "numeric.F64.from_bits({bits}u64)"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RoundMode {
    NearestEven,
    Down,
    Up,
}

impl FloatBits {
    pub fn ty_name(self) -> &'static str {
        match self {
            Self::F32(_) => "numeric.F32",
            Self::F64(_) => "numeric.F64",
        }
    }
}

fn cmp_pow2(a: &BigUint, b: &BigUint, exp: i64) -> Ordering {
    if exp >= 0 {
        a.cmp(&(b << (exp as usize)))
    } else {
        (a << ((-exp) as usize)).cmp(b)
    }
}

pub fn round_ratio_to_float(
    neg: bool,
    mag_num: &BigUint,
    den: &BigUint,
    p: u32,
    e_bits: u32,
    mode: RoundMode,
) -> u64 {
    let sign_bit = u64::from(neg) << (e_bits + p - 1);
    if mag_num.bits() == 0 {
        return sign_bit;
    }
    let bias = i64::from((1u32 << (e_bits - 1)) - 1);
    let max_exp = bias;
    let min_normal_exp = 1 - bias;
    let min_sub_exp = min_normal_exp - i64::from(p - 1);
    let inf_bits = sign_bit | (((1u64 << e_bits) - 1) << (p - 1));
    let overflow = || match mode {
        RoundMode::NearestEven => inf_bits,
        RoundMode::Down => {
            if neg {
                inf_bits
            } else {
                inf_bits - 1
            }
        }
        RoundMode::Up => {
            if neg {
                inf_bits - 1
            } else {
                inf_bits
            }
        }
    };
    let underflow = || match mode {
        RoundMode::NearestEven => sign_bit,
        RoundMode::Down => {
            if neg {
                sign_bit | 1
            } else {
                sign_bit
            }
        }
        RoundMode::Up => {
            if neg {
                sign_bit
            } else {
                sign_bit | 1
            }
        }
    };
    let approx_k = (mag_num.bits() as i64) - (den.bits() as i64);
    if approx_k > max_exp + 2 {
        return overflow();
    }
    if approx_k < min_sub_exp - 2 {
        return underflow();
    }
    let mut k = approx_k;
    while cmp_pow2(mag_num, den, k) == Ordering::Less {
        k -= 1;
    }
    while cmp_pow2(mag_num, den, k + 1) != Ordering::Less {
        k += 1;
    }
    if k > max_exp {
        return overflow();
    }
    if k < min_sub_exp - 1 {
        return underflow();
    }
    let e_sig = k.max(min_normal_exp) - i64::from(p - 1);
    let (s_num, s_den) = if e_sig <= 0 {
        (mag_num << ((-e_sig) as usize), den.clone())
    } else {
        (mag_num.clone(), den << (e_sig as usize))
    };
    let (q_big, rem) = s_num.div_rem(&s_den);
    let mut q = u64::try_from(&q_big).unwrap_or(u64::MAX);
    let inc = match mode {
        RoundMode::NearestEven => {
            let twice: BigUint = &rem << 1u32;
            match twice.cmp(&s_den) {
                Ordering::Greater => true,
                Ordering::Equal => q & 1 == 1,
                Ordering::Less => false,
            }
        }
        RoundMode::Down => neg && rem.bits() > 0,
        RoundMode::Up => !neg && rem.bits() > 0,
    };
    if inc {
        q += 1;
    }
    if k < min_normal_exp {
        sign_bit | q
    } else {
        let mut unbiased_exp = k;
        if q >= (1u64 << p) {
            q >>= 1;
            unbiased_exp += 1;
        }
        let exp_field = unbiased_exp + bias;
        if exp_field >= (1i64 << e_bits) - 1 {
            overflow()
        } else {
            let frac = q & ((1u64 << (p - 1)) - 1);
            sign_bit | ((exp_field as u64) << (p - 1)) | frac
        }
    }
}
