@doc.module("""
Fixed-width machine integers (`U8`..`U64`, `I8`..`I64`) and IEEE 754 binary floats (`F32`, `F64`).
All types are Kan types in `Type@<0>` with explicit overflow modes (`_sat`, `_wrap`, `_checked`) and total operations.
""")

## Unsigned 8-bit machine integers (`0` to `255`). `builtin.Byte` is a transparent alias to `U8`.
pub primitive type U8 {
    ## Minimum representable `U8` value (`0`).
    pub primitive static min: U8;

    ## Maximum representable `U8` value (`255`).
    pub primitive static max: U8;

    ## Embeds a `U8` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: U8) -> Int;

    ## Clamps an integer to `[0, 255]`.
    pub primitive fn from_int_sat(x: Int) -> U8;

    ## Reduces an integer modulo `256` into `[0, 255]`.
    pub primitive fn from_int_wrap(x: Int) -> U8;

    ## Returns `Some` when `x` lies in `[0, 255]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[U8];

    ## Reinterprets the two's-complement bit pattern of an `I8` as `U8`.
    pub primitive fn from_signed_bits(x: I8) -> U8;

    ## Reinterprets the bit pattern of a `U8` as two's-complement `I8`.
    pub primitive fn to_signed_bits(x: U8) -> I8;

    ## Saturating addition. Clamps results above `255` to `255`.
    pub primitive fn add_sat(x: U8, y: U8) -> U8;

    ## Wrapping addition modulo `256`.
    pub primitive fn add_wrap(x: U8, y: U8) -> U8;

    ## Checked addition. Returns `None` on overflow.
    pub primitive fn add_checked(x: U8, y: U8) -> Option[U8];

    ## Saturating subtraction. Clamps results below `0` to `0`.
    pub primitive fn subtract_sat(x: U8, y: U8) -> U8;

    ## Wrapping subtraction modulo `256`.
    pub primitive fn subtract_wrap(x: U8, y: U8) -> U8;

    ## Checked subtraction. Returns `None` on underflow.
    pub primitive fn subtract_checked(x: U8, y: U8) -> Option[U8];

    ## Saturating multiplication. Clamps results above `255` to `255`.
    pub primitive fn multiply_sat(x: U8, y: U8) -> U8;

    ## Wrapping multiplication modulo `256`.
    pub primitive fn multiply_wrap(x: U8, y: U8) -> U8;

    ## Checked multiplication. Returns `None` on overflow.
    pub primitive fn multiply_checked(x: U8, y: U8) -> Option[U8];

    ## Returns `false` for `0u8` and `true` for every nonzero value.
    pub open fn is_nonzero(x: U8) -> Bool {
        if 0u8 = x { false } else { true }
    }

    ## A `U8` value with evidence that `U8.is_nonzero` holds.
    pub open static NonZero: Type@<0> = U8 when U8.is_nonzero(self);

    ## Exact integer quotient by a nonzero divisor.
    pub primitive fn divide(x: U8, y: U8.NonZero) -> U8;

    ## Exact remainder by a nonzero divisor.
    pub primitive fn remainder(x: U8, y: U8.NonZero) -> U8;

    ## Checked division. Returns `None` when `y` is zero.
    pub open fn divide_checked(x: U8, y: U8) -> Option[U8] {
        if h: U8.is_nonzero(y) {
            Option[U8].Some { value: U8.divide(x, Refined[U8, z => when (U8.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U8].None {}
        }
    }

    ## Checked remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: U8, y: U8) -> Option[U8] {
        if h: U8.is_nonzero(y) {
            Option[U8].Some { value: U8.remainder(x, Refined[U8, z => when (U8.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U8].None {}
        }
    }

    ## Bitwise AND.
    pub primitive fn bit_and(x: U8, y: U8) -> U8;

    ## Bitwise OR.
    pub primitive fn bit_or(x: U8, y: U8) -> U8;

    ## Bitwise XOR.
    pub primitive fn bit_xor(x: U8, y: U8) -> U8;

    ## Bitwise complement.
    pub primitive fn bit_not(x: U8) -> U8;

    ## Logical left shift with zero fill. Shifts of `8` or more yield `0u8`.
    pub primitive fn shl(x: U8, shift: U8) -> U8;

    ## Logical right shift with zero fill. Shifts of `8` or more yield `0u8`.
    pub primitive fn shr(x: U8, shift: U8) -> U8;

    ## Rotates bits left by `shift % 8`.
    pub primitive fn rotate_left(x: U8, shift: U8) -> U8;

    ## Rotates bits right by `shift % 8`.
    pub primitive fn rotate_right(x: U8, shift: U8) -> U8;

    ## Counts set bits (`0u8` to `8u8`).
    pub primitive fn count_ones(x: U8) -> U8;

    ## Counts leading zero bits (`0u8` to `8u8`).
    pub primitive fn leading_zeros(x: U8) -> U8;

    ## Counts trailing zero bits (`0u8` to `8u8`).
    pub primitive fn trailing_zeros(x: U8) -> U8;

    ## Tests equality of two `U8` values.
    pub primitive fn same(x: U8, y: U8) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: U8, y: U8) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: U8, y: U8) -> Bool {
        if U8.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: U8, y: U8) -> Bool { U8.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: U8, y: U8) -> Bool { U8.lt(y, x) }
}

## Unsigned 16-bit machine integers (`0` to `65535`).
pub primitive type U16 {
    ## Minimum representable `U16` value (`0`).
    pub primitive static min: U16;

    ## Maximum representable `U16` value (`65535`).
    pub primitive static max: U16;

    ## Embeds a `U16` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: U16) -> Int;

    ## Clamps an integer to `[0, 65535]`.
    pub primitive fn from_int_sat(x: Int) -> U16;

    ## Reduces an integer modulo `2^16` into `[0, 65535]`.
    pub primitive fn from_int_wrap(x: Int) -> U16;

    ## Returns `Some` when `x` lies in `[0, 65535]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[U16];

    ## Reinterprets the two's-complement bit pattern of an `I16` as `U16`.
    pub primitive fn from_signed_bits(x: I16) -> U16;

    ## Reinterprets the bit pattern of a `U16` as two's-complement `I16`.
    pub primitive fn to_signed_bits(x: U16) -> I16;

    ## Widens a `U8` value losslessly to `U16`.
    pub primitive fn from_u8(x: U8) -> U16;

    ## Saturating addition.
    pub primitive fn add_sat(x: U16, y: U16) -> U16;

    ## Wrapping addition modulo `2^16`.
    pub primitive fn add_wrap(x: U16, y: U16) -> U16;

    ## Checked addition. Returns `None` on overflow.
    pub primitive fn add_checked(x: U16, y: U16) -> Option[U16];

    ## Saturating subtraction.
    pub primitive fn subtract_sat(x: U16, y: U16) -> U16;

    ## Wrapping subtraction modulo `2^16`.
    pub primitive fn subtract_wrap(x: U16, y: U16) -> U16;

    ## Checked subtraction. Returns `None` on underflow.
    pub primitive fn subtract_checked(x: U16, y: U16) -> Option[U16];

    ## Saturating multiplication.
    pub primitive fn multiply_sat(x: U16, y: U16) -> U16;

    ## Wrapping multiplication modulo `2^16`.
    pub primitive fn multiply_wrap(x: U16, y: U16) -> U16;

    ## Checked multiplication. Returns `None` on overflow.
    pub primitive fn multiply_checked(x: U16, y: U16) -> Option[U16];

    ## Returns `false` for `0u16` and `true` for every nonzero value.
    pub open fn is_nonzero(x: U16) -> Bool {
        if 0u16 = x { false } else { true }
    }

    ## A `U16` value with evidence that `U16.is_nonzero` holds.
    pub open static NonZero: Type@<0> = U16 when U16.is_nonzero(self);

    ## Exact integer quotient by a nonzero divisor.
    pub primitive fn divide(x: U16, y: U16.NonZero) -> U16;

    ## Exact remainder by a nonzero divisor.
    pub primitive fn remainder(x: U16, y: U16.NonZero) -> U16;

    ## Checked division. Returns `None` when `y` is zero.
    pub open fn divide_checked(x: U16, y: U16) -> Option[U16] {
        if h: U16.is_nonzero(y) {
            Option[U16].Some { value: U16.divide(x, Refined[U16, z => when (U16.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U16].None {}
        }
    }

    ## Checked remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: U16, y: U16) -> Option[U16] {
        if h: U16.is_nonzero(y) {
            Option[U16].Some { value: U16.remainder(x, Refined[U16, z => when (U16.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U16].None {}
        }
    }

    ## Bitwise AND.
    pub primitive fn bit_and(x: U16, y: U16) -> U16;

    ## Bitwise OR.
    pub primitive fn bit_or(x: U16, y: U16) -> U16;

    ## Bitwise XOR.
    pub primitive fn bit_xor(x: U16, y: U16) -> U16;

    ## Bitwise complement.
    pub primitive fn bit_not(x: U16) -> U16;

    ## Logical left shift with zero fill. Shifts of `16` or more yield `0u16`.
    pub primitive fn shl(x: U16, shift: U8) -> U16;

    ## Logical right shift with zero fill. Shifts of `16` or more yield `0u16`.
    pub primitive fn shr(x: U16, shift: U8) -> U16;

    ## Rotates bits left by `shift % 16`.
    pub primitive fn rotate_left(x: U16, shift: U8) -> U16;

    ## Rotates bits right by `shift % 16`.
    pub primitive fn rotate_right(x: U16, shift: U8) -> U16;

    ## Counts set bits (`0u8` to `16u8`).
    pub primitive fn count_ones(x: U16) -> U8;

    ## Counts leading zero bits (`0u8` to `16u8`).
    pub primitive fn leading_zeros(x: U16) -> U8;

    ## Counts trailing zero bits (`0u8` to `16u8`).
    pub primitive fn trailing_zeros(x: U16) -> U8;

    ## Tests equality of two `U16` values.
    pub primitive fn same(x: U16, y: U16) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: U16, y: U16) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: U16, y: U16) -> Bool {
        if U16.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: U16, y: U16) -> Bool { U16.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: U16, y: U16) -> Bool { U16.lt(y, x) }

    ## Encodes `x` as 2 little-endian bytes.
    pub primitive fn to_le_bytes(x: U16) -> List[U8];

    ## Encodes `x` as 2 big-endian bytes.
    pub primitive fn to_be_bytes(x: U16) -> List[U8];

    ## Decodes 2 little-endian bytes. Returns `None` unless `xs` has length 2.
    pub primitive fn from_le_bytes(xs: List[U8]) -> Option[U16];

    ## Decodes 2 big-endian bytes. Returns `None` unless `xs` has length 2.
    pub primitive fn from_be_bytes(xs: List[U8]) -> Option[U16];
}

## Unsigned 32-bit machine integers (`0` to `2^32 - 1`).
pub primitive type U32 {
    ## Minimum representable `U32` value (`0`).
    pub primitive static min: U32;

    ## Maximum representable `U32` value (`4294967295`).
    pub primitive static max: U32;

    ## Embeds a `U32` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: U32) -> Int;

    ## Clamps an integer to `[0, 2^32 - 1]`.
    pub primitive fn from_int_sat(x: Int) -> U32;

    ## Reduces an integer modulo `2^32` into `[0, 2^32 - 1]`.
    pub primitive fn from_int_wrap(x: Int) -> U32;

    ## Returns `Some` when `x` lies in `[0, 2^32 - 1]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[U32];

    ## Reinterprets the two's-complement bit pattern of an `I32` as `U32`.
    pub primitive fn from_signed_bits(x: I32) -> U32;

    ## Reinterprets the bit pattern of a `U32` as two's-complement `I32`.
    pub primitive fn to_signed_bits(x: U32) -> I32;

    ## Widens a `U8` value losslessly to `U32`.
    pub primitive fn from_u8(x: U8) -> U32;

    ## Widens a `U16` value losslessly to `U32`.
    pub primitive fn from_u16(x: U16) -> U32;

    ## Saturating addition.
    pub primitive fn add_sat(x: U32, y: U32) -> U32;

    ## Wrapping addition modulo `2^32`.
    pub primitive fn add_wrap(x: U32, y: U32) -> U32;

    ## Checked addition. Returns `None` on overflow.
    pub primitive fn add_checked(x: U32, y: U32) -> Option[U32];

    ## Saturating subtraction.
    pub primitive fn subtract_sat(x: U32, y: U32) -> U32;

    ## Wrapping subtraction modulo `2^32`.
    pub primitive fn subtract_wrap(x: U32, y: U32) -> U32;

    ## Checked subtraction. Returns `None` on underflow.
    pub primitive fn subtract_checked(x: U32, y: U32) -> Option[U32];

    ## Saturating multiplication.
    pub primitive fn multiply_sat(x: U32, y: U32) -> U32;

    ## Wrapping multiplication modulo `2^32`.
    pub primitive fn multiply_wrap(x: U32, y: U32) -> U32;

    ## Checked multiplication. Returns `None` on overflow.
    pub primitive fn multiply_checked(x: U32, y: U32) -> Option[U32];

    ## Returns `false` for `0u32` and `true` for every nonzero value.
    pub open fn is_nonzero(x: U32) -> Bool {
        if 0u32 = x { false } else { true }
    }

    ## A `U32` value with evidence that `U32.is_nonzero` holds.
    pub open static NonZero: Type@<0> = U32 when U32.is_nonzero(self);

    ## Exact integer quotient by a nonzero divisor.
    pub primitive fn divide(x: U32, y: U32.NonZero) -> U32;

    ## Exact remainder by a nonzero divisor.
    pub primitive fn remainder(x: U32, y: U32.NonZero) -> U32;

    ## Checked division. Returns `None` when `y` is zero.
    pub open fn divide_checked(x: U32, y: U32) -> Option[U32] {
        if h: U32.is_nonzero(y) {
            Option[U32].Some { value: U32.divide(x, Refined[U32, z => when (U32.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U32].None {}
        }
    }

    ## Checked remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: U32, y: U32) -> Option[U32] {
        if h: U32.is_nonzero(y) {
            Option[U32].Some { value: U32.remainder(x, Refined[U32, z => when (U32.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U32].None {}
        }
    }

    ## Bitwise AND.
    pub primitive fn bit_and(x: U32, y: U32) -> U32;

    ## Bitwise OR.
    pub primitive fn bit_or(x: U32, y: U32) -> U32;

    ## Bitwise XOR.
    pub primitive fn bit_xor(x: U32, y: U32) -> U32;

    ## Bitwise complement.
    pub primitive fn bit_not(x: U32) -> U32;

    ## Logical left shift with zero fill. Shifts of `32` or more yield `0u32`.
    pub primitive fn shl(x: U32, shift: U8) -> U32;

    ## Logical right shift with zero fill. Shifts of `32` or more yield `0u32`.
    pub primitive fn shr(x: U32, shift: U8) -> U32;

    ## Rotates bits left by `shift % 32`.
    pub primitive fn rotate_left(x: U32, shift: U8) -> U32;

    ## Rotates bits right by `shift % 32`.
    pub primitive fn rotate_right(x: U32, shift: U8) -> U32;

    ## Counts set bits (`0u8` to `32u8`).
    pub primitive fn count_ones(x: U32) -> U8;

    ## Counts leading zero bits (`0u8` to `32u8`).
    pub primitive fn leading_zeros(x: U32) -> U8;

    ## Counts trailing zero bits (`0u8` to `32u8`).
    pub primitive fn trailing_zeros(x: U32) -> U8;

    ## Tests equality of two `U32` values.
    pub primitive fn same(x: U32, y: U32) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: U32, y: U32) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: U32, y: U32) -> Bool {
        if U32.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: U32, y: U32) -> Bool { U32.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: U32, y: U32) -> Bool { U32.lt(y, x) }

    ## Encodes `x` as 4 little-endian bytes.
    pub primitive fn to_le_bytes(x: U32) -> List[U8];

    ## Encodes `x` as 4 big-endian bytes.
    pub primitive fn to_be_bytes(x: U32) -> List[U8];

    ## Decodes 4 little-endian bytes. Returns `None` unless `xs` has length 4.
    pub primitive fn from_le_bytes(xs: List[U8]) -> Option[U32];

    ## Decodes 4 big-endian bytes. Returns `None` unless `xs` has length 4.
    pub primitive fn from_be_bytes(xs: List[U8]) -> Option[U32];
}

## Unsigned 64-bit machine integers (`0` to `2^64 - 1`).
pub primitive type U64 {
    ## Minimum representable `U64` value (`0`).
    pub primitive static min: U64;

    ## Maximum representable `U64` value (`18446744073709551615`).
    pub primitive static max: U64;

    ## Embeds a `U64` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: U64) -> Int;

    ## Clamps an integer to `[0, 2^64 - 1]`.
    pub primitive fn from_int_sat(x: Int) -> U64;

    ## Reduces an integer modulo `2^64` into `[0, 2^64 - 1]`.
    pub primitive fn from_int_wrap(x: Int) -> U64;

    ## Returns `Some` when `x` lies in `[0, 2^64 - 1]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[U64];

    ## Reinterprets the two's-complement bit pattern of an `I64` as `U64`.
    pub primitive fn from_signed_bits(x: I64) -> U64;

    ## Reinterprets the bit pattern of a `U64` as two's-complement `I64`.
    pub primitive fn to_signed_bits(x: U64) -> I64;

    ## Widens a `U8` value losslessly to `U64`.
    pub primitive fn from_u8(x: U8) -> U64;

    ## Widens a `U16` value losslessly to `U64`.
    pub primitive fn from_u16(x: U16) -> U64;

    ## Widens a `U32` value losslessly to `U64`.
    pub primitive fn from_u32(x: U32) -> U64;

    ## Saturating addition.
    pub primitive fn add_sat(x: U64, y: U64) -> U64;

    ## Wrapping addition modulo `2^64`.
    pub primitive fn add_wrap(x: U64, y: U64) -> U64;

    ## Checked addition. Returns `None` on overflow.
    pub primitive fn add_checked(x: U64, y: U64) -> Option[U64];

    ## Saturating subtraction.
    pub primitive fn subtract_sat(x: U64, y: U64) -> U64;

    ## Wrapping subtraction modulo `2^64`.
    pub primitive fn subtract_wrap(x: U64, y: U64) -> U64;

    ## Checked subtraction. Returns `None` on underflow.
    pub primitive fn subtract_checked(x: U64, y: U64) -> Option[U64];

    ## Saturating multiplication.
    pub primitive fn multiply_sat(x: U64, y: U64) -> U64;

    ## Wrapping multiplication modulo `2^64`.
    pub primitive fn multiply_wrap(x: U64, y: U64) -> U64;

    ## Checked multiplication. Returns `None` on overflow.
    pub primitive fn multiply_checked(x: U64, y: U64) -> Option[U64];

    ## Returns `false` for `0u64` and `true` for every nonzero value.
    pub open fn is_nonzero(x: U64) -> Bool {
        if 0u64 = x { false } else { true }
    }

    ## A `U64` value with evidence that `U64.is_nonzero` holds.
    pub open static NonZero: Type@<0> = U64 when U64.is_nonzero(self);

    ## Exact integer quotient by a nonzero divisor.
    pub primitive fn divide(x: U64, y: U64.NonZero) -> U64;

    ## Exact remainder by a nonzero divisor.
    pub primitive fn remainder(x: U64, y: U64.NonZero) -> U64;

    ## Checked division. Returns `None` when `y` is zero.
    pub open fn divide_checked(x: U64, y: U64) -> Option[U64] {
        if h: U64.is_nonzero(y) {
            Option[U64].Some { value: U64.divide(x, Refined[U64, z => when (U64.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U64].None {}
        }
    }

    ## Checked remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: U64, y: U64) -> Option[U64] {
        if h: U64.is_nonzero(y) {
            Option[U64].Some { value: U64.remainder(x, Refined[U64, z => when (U64.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[U64].None {}
        }
    }

    ## Bitwise AND.
    pub primitive fn bit_and(x: U64, y: U64) -> U64;

    ## Bitwise OR.
    pub primitive fn bit_or(x: U64, y: U64) -> U64;

    ## Bitwise XOR.
    pub primitive fn bit_xor(x: U64, y: U64) -> U64;

    ## Bitwise complement.
    pub primitive fn bit_not(x: U64) -> U64;

    ## Logical left shift with zero fill. Shifts of `64` or more yield `0u64`.
    pub primitive fn shl(x: U64, shift: U8) -> U64;

    ## Logical right shift with zero fill. Shifts of `64` or more yield `0u64`.
    pub primitive fn shr(x: U64, shift: U8) -> U64;

    ## Rotates bits left by `shift % 64`.
    pub primitive fn rotate_left(x: U64, shift: U8) -> U64;

    ## Rotates bits right by `shift % 64`.
    pub primitive fn rotate_right(x: U64, shift: U8) -> U64;

    ## Counts set bits (`0u8` to `64u8`).
    pub primitive fn count_ones(x: U64) -> U8;

    ## Counts leading zero bits (`0u8` to `64u8`).
    pub primitive fn leading_zeros(x: U64) -> U8;

    ## Counts trailing zero bits (`0u8` to `64u8`).
    pub primitive fn trailing_zeros(x: U64) -> U8;

    ## Tests equality of two `U64` values.
    pub primitive fn same(x: U64, y: U64) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: U64, y: U64) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: U64, y: U64) -> Bool {
        if U64.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: U64, y: U64) -> Bool { U64.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: U64, y: U64) -> Bool { U64.lt(y, x) }

    ## Encodes `x` as 8 little-endian bytes.
    pub primitive fn to_le_bytes(x: U64) -> List[U8];

    ## Encodes `x` as 8 big-endian bytes.
    pub primitive fn to_be_bytes(x: U64) -> List[U8];

    ## Decodes 8 little-endian bytes. Returns `None` unless `xs` has length 8.
    pub primitive fn from_le_bytes(xs: List[U8]) -> Option[U64];

    ## Decodes 8 big-endian bytes. Returns `None` unless `xs` has length 8.
    pub primitive fn from_be_bytes(xs: List[U8]) -> Option[U64];
}

## Signed 8-bit two's-complement machine integers (`-128` to `127`).
pub primitive type I8 {
    ## Minimum representable `I8` value (`-128`).
    pub primitive static min: I8;

    ## Maximum representable `I8` value (`127`).
    pub primitive static max: I8;

    ## Embeds an `I8` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: I8) -> Int;

    ## Clamps an integer to `[-128, 127]`.
    pub primitive fn from_int_sat(x: Int) -> I8;

    ## Reduces an integer modulo `256` into `[-128, 127]`.
    pub primitive fn from_int_wrap(x: Int) -> I8;

    ## Returns `Some` when `x` lies in `[-128, 127]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[I8];

    ## Reinterprets the bit pattern of a `U8` as two's-complement `I8`.
    pub primitive fn from_unsigned_bits(x: U8) -> I8;

    ## Reinterprets the two's-complement bit pattern of an `I8` as `U8`.
    pub primitive fn to_unsigned_bits(x: I8) -> U8;

    ## Saturating addition.
    pub primitive fn add_sat(x: I8, y: I8) -> I8;

    ## Wrapping addition modulo `256`.
    pub primitive fn add_wrap(x: I8, y: I8) -> I8;

    ## Checked addition. Returns `None` on overflow or underflow.
    pub primitive fn add_checked(x: I8, y: I8) -> Option[I8];

    ## Saturating subtraction.
    pub primitive fn subtract_sat(x: I8, y: I8) -> I8;

    ## Wrapping subtraction modulo `256`.
    pub primitive fn subtract_wrap(x: I8, y: I8) -> I8;

    ## Checked subtraction. Returns `None` on overflow or underflow.
    pub primitive fn subtract_checked(x: I8, y: I8) -> Option[I8];

    ## Saturating multiplication.
    pub primitive fn multiply_sat(x: I8, y: I8) -> I8;

    ## Wrapping multiplication modulo `256`.
    pub primitive fn multiply_wrap(x: I8, y: I8) -> I8;

    ## Checked multiplication. Returns `None` on overflow or underflow.
    pub primitive fn multiply_checked(x: I8, y: I8) -> Option[I8];

    ## Saturating negation. Negating `min` clamps to `max`.
    pub primitive fn negate_sat(x: I8) -> I8;

    ## Wrapping negation modulo `256`. Negating `min` wraps to `min`.
    pub primitive fn negate_wrap(x: I8) -> I8;

    ## Checked negation. Returns `None` for `min`.
    pub primitive fn negate_checked(x: I8) -> Option[I8];

    ## Returns `false` for `0i8` and `true` for every nonzero value.
    pub open fn is_nonzero(x: I8) -> Bool {
        if 0i8 = x { false } else { true }
    }

    ## An `I8` value with evidence that `I8.is_nonzero` holds.
    pub open static NonZero: Type@<0> = I8 when I8.is_nonzero(self);

    ## Saturating truncating division. Dividing `min` by `-1i8` clamps to `max`.
    pub primitive fn divide_sat(x: I8, y: I8.NonZero) -> I8;

    ## Wrapping truncating division. Dividing `min` by `-1i8` wraps to `min`.
    pub primitive fn divide_wrap(x: I8, y: I8.NonZero) -> I8;

    ## Checked truncating division. Returns `None` when `y` is zero or on `min / -1i8`.
    pub primitive fn divide_checked(x: I8, y: I8) -> Option[I8];

    ## Truncating remainder with the dividend's sign. `min % -1i8` is `0i8`.
    pub primitive fn remainder(x: I8, y: I8.NonZero) -> I8;

    ## Checked truncating remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: I8, y: I8) -> Option[I8] {
        if h: I8.is_nonzero(y) {
            Option[I8].Some { value: I8.remainder(x, Refined[I8, z => when (I8.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[I8].None {}
        }
    }

    ## Bitwise AND on the two's-complement representation.
    pub primitive fn bit_and(x: I8, y: I8) -> I8;

    ## Bitwise OR on the two's-complement representation.
    pub primitive fn bit_or(x: I8, y: I8) -> I8;

    ## Bitwise XOR on the two's-complement representation.
    pub primitive fn bit_xor(x: I8, y: I8) -> I8;

    ## Bitwise complement on the two's-complement representation.
    pub primitive fn bit_not(x: I8) -> I8;

    ## Left shift with zero fill on the two's-complement representation. Shifts of `8` or more yield `0i8`.
    pub primitive fn shl(x: I8, shift: U8) -> I8;

    ## Arithmetic right shift with sign extension. Shifts of `8` or more yield `0i8` or `-1i8`.
    pub primitive fn shr(x: I8, shift: U8) -> I8;

    ## Rotates bits left by `shift % 8`.
    pub primitive fn rotate_left(x: I8, shift: U8) -> I8;

    ## Rotates bits right by `shift % 8`.
    pub primitive fn rotate_right(x: I8, shift: U8) -> I8;

    ## Counts set bits in the two's-complement representation (`0u8` to `8u8`).
    pub primitive fn count_ones(x: I8) -> U8;

    ## Counts leading zero bits in the two's-complement representation (`0u8` to `8u8`).
    pub primitive fn leading_zeros(x: I8) -> U8;

    ## Counts trailing zero bits in the two's-complement representation (`0u8` to `8u8`).
    pub primitive fn trailing_zeros(x: I8) -> U8;

    ## Tests equality of two `I8` values.
    pub primitive fn same(x: I8, y: I8) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: I8, y: I8) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: I8, y: I8) -> Bool {
        if I8.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: I8, y: I8) -> Bool { I8.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: I8, y: I8) -> Bool { I8.lt(y, x) }
}

## Signed 16-bit two's-complement machine integers (`-32768` to `32767`).
pub primitive type I16 {
    ## Minimum representable `I16` value (`-32768`).
    pub primitive static min: I16;

    ## Maximum representable `I16` value (`32767`).
    pub primitive static max: I16;

    ## Embeds an `I16` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: I16) -> Int;

    ## Clamps an integer to `[-32768, 32767]`.
    pub primitive fn from_int_sat(x: Int) -> I16;

    ## Reduces an integer modulo `2^16` into `[-32768, 32767]`.
    pub primitive fn from_int_wrap(x: Int) -> I16;

    ## Returns `Some` when `x` lies in `[-32768, 32767]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[I16];

    ## Reinterprets the bit pattern of a `U16` as two's-complement `I16`.
    pub primitive fn from_unsigned_bits(x: U16) -> I16;

    ## Reinterprets the two's-complement bit pattern of an `I16` as `U16`.
    pub primitive fn to_unsigned_bits(x: I16) -> U16;

    ## Widens an `I8` value losslessly to `I16`.
    pub primitive fn from_i8(x: I8) -> I16;

    ## Widens a `U8` value losslessly to `I16`.
    pub primitive fn from_u8(x: U8) -> I16;

    ## Saturating addition.
    pub primitive fn add_sat(x: I16, y: I16) -> I16;

    ## Wrapping addition modulo `2^16`.
    pub primitive fn add_wrap(x: I16, y: I16) -> I16;

    ## Checked addition. Returns `None` on overflow or underflow.
    pub primitive fn add_checked(x: I16, y: I16) -> Option[I16];

    ## Saturating subtraction.
    pub primitive fn subtract_sat(x: I16, y: I16) -> I16;

    ## Wrapping subtraction modulo `2^16`.
    pub primitive fn subtract_wrap(x: I16, y: I16) -> I16;

    ## Checked subtraction. Returns `None` on overflow or underflow.
    pub primitive fn subtract_checked(x: I16, y: I16) -> Option[I16];

    ## Saturating multiplication.
    pub primitive fn multiply_sat(x: I16, y: I16) -> I16;

    ## Wrapping multiplication modulo `2^16`.
    pub primitive fn multiply_wrap(x: I16, y: I16) -> I16;

    ## Checked multiplication. Returns `None` on overflow or underflow.
    pub primitive fn multiply_checked(x: I16, y: I16) -> Option[I16];

    ## Saturating negation. Negating `min` clamps to `max`.
    pub primitive fn negate_sat(x: I16) -> I16;

    ## Wrapping negation modulo `2^16`. Negating `min` wraps to `min`.
    pub primitive fn negate_wrap(x: I16) -> I16;

    ## Checked negation. Returns `None` for `min`.
    pub primitive fn negate_checked(x: I16) -> Option[I16];

    ## Returns `false` for `0i16` and `true` for every nonzero value.
    pub open fn is_nonzero(x: I16) -> Bool {
        if 0i16 = x { false } else { true }
    }

    ## An `I16` value with evidence that `I16.is_nonzero` holds.
    pub open static NonZero: Type@<0> = I16 when I16.is_nonzero(self);

    ## Saturating truncating division. Dividing `min` by `-1i16` clamps to `max`.
    pub primitive fn divide_sat(x: I16, y: I16.NonZero) -> I16;

    ## Wrapping truncating division. Dividing `min` by `-1i16` wraps to `min`.
    pub primitive fn divide_wrap(x: I16, y: I16.NonZero) -> I16;

    ## Checked truncating division. Returns `None` when `y` is zero or on `min / -1i16`.
    pub primitive fn divide_checked(x: I16, y: I16) -> Option[I16];

    ## Truncating remainder with the dividend's sign. `min % -1i16` is `0i16`.
    pub primitive fn remainder(x: I16, y: I16.NonZero) -> I16;

    ## Checked truncating remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: I16, y: I16) -> Option[I16] {
        if h: I16.is_nonzero(y) {
            Option[I16].Some { value: I16.remainder(x, Refined[I16, z => when (I16.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[I16].None {}
        }
    }

    ## Bitwise AND on the two's-complement representation.
    pub primitive fn bit_and(x: I16, y: I16) -> I16;

    ## Bitwise OR on the two's-complement representation.
    pub primitive fn bit_or(x: I16, y: I16) -> I16;

    ## Bitwise XOR on the two's-complement representation.
    pub primitive fn bit_xor(x: I16, y: I16) -> I16;

    ## Bitwise complement on the two's-complement representation.
    pub primitive fn bit_not(x: I16) -> I16;

    ## Left shift with zero fill on the two's-complement representation. Shifts of `16` or more yield `0i16`.
    pub primitive fn shl(x: I16, shift: U8) -> I16;

    ## Arithmetic right shift with sign extension. Shifts of `16` or more yield `0i16` or `-1i16`.
    pub primitive fn shr(x: I16, shift: U8) -> I16;

    ## Rotates bits left by `shift % 16`.
    pub primitive fn rotate_left(x: I16, shift: U8) -> I16;

    ## Rotates bits right by `shift % 16`.
    pub primitive fn rotate_right(x: I16, shift: U8) -> I16;

    ## Counts set bits in the two's-complement representation (`0u8` to `16u8`).
    pub primitive fn count_ones(x: I16) -> U8;

    ## Counts leading zero bits in the two's-complement representation (`0u8` to `16u8`).
    pub primitive fn leading_zeros(x: I16) -> U8;

    ## Counts trailing zero bits in the two's-complement representation (`0u8` to `16u8`).
    pub primitive fn trailing_zeros(x: I16) -> U8;

    ## Tests equality of two `I16` values.
    pub primitive fn same(x: I16, y: I16) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: I16, y: I16) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: I16, y: I16) -> Bool {
        if I16.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: I16, y: I16) -> Bool { I16.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: I16, y: I16) -> Bool { I16.lt(y, x) }
}

## Signed 32-bit two's-complement machine integers (`-2^31` to `2^31 - 1`).
pub primitive type I32 {
    ## Minimum representable `I32` value (`-2147483648`).
    pub primitive static min: I32;

    ## Maximum representable `I32` value (`2147483647`).
    pub primitive static max: I32;

    ## Embeds an `I32` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: I32) -> Int;

    ## Clamps an integer to `[-2^31, 2^31 - 1]`.
    pub primitive fn from_int_sat(x: Int) -> I32;

    ## Reduces an integer modulo `2^32` into `[-2^31, 2^31 - 1]`.
    pub primitive fn from_int_wrap(x: Int) -> I32;

    ## Returns `Some` when `x` lies in `[-2^31, 2^31 - 1]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[I32];

    ## Reinterprets the bit pattern of a `U32` as two's-complement `I32`.
    pub primitive fn from_unsigned_bits(x: U32) -> I32;

    ## Reinterprets the two's-complement bit pattern of an `I32` as `U32`.
    pub primitive fn to_unsigned_bits(x: I32) -> U32;

    ## Widens an `I8` value losslessly to `I32`.
    pub primitive fn from_i8(x: I8) -> I32;

    ## Widens an `I16` value losslessly to `I32`.
    pub primitive fn from_i16(x: I16) -> I32;

    ## Widens a `U8` value losslessly to `I32`.
    pub primitive fn from_u8(x: U8) -> I32;

    ## Widens a `U16` value losslessly to `I32`.
    pub primitive fn from_u16(x: U16) -> I32;

    ## Saturating addition.
    pub primitive fn add_sat(x: I32, y: I32) -> I32;

    ## Wrapping addition modulo `2^32`.
    pub primitive fn add_wrap(x: I32, y: I32) -> I32;

    ## Checked addition. Returns `None` on overflow or underflow.
    pub primitive fn add_checked(x: I32, y: I32) -> Option[I32];

    ## Saturating subtraction.
    pub primitive fn subtract_sat(x: I32, y: I32) -> I32;

    ## Wrapping subtraction modulo `2^32`.
    pub primitive fn subtract_wrap(x: I32, y: I32) -> I32;

    ## Checked subtraction. Returns `None` on overflow or underflow.
    pub primitive fn subtract_checked(x: I32, y: I32) -> Option[I32];

    ## Saturating multiplication.
    pub primitive fn multiply_sat(x: I32, y: I32) -> I32;

    ## Wrapping multiplication modulo `2^32`.
    pub primitive fn multiply_wrap(x: I32, y: I32) -> I32;

    ## Checked multiplication. Returns `None` on overflow or underflow.
    pub primitive fn multiply_checked(x: I32, y: I32) -> Option[I32];

    ## Saturating negation. Negating `min` clamps to `max`.
    pub primitive fn negate_sat(x: I32) -> I32;

    ## Wrapping negation modulo `2^32`. Negating `min` wraps to `min`.
    pub primitive fn negate_wrap(x: I32) -> I32;

    ## Checked negation. Returns `None` for `min`.
    pub primitive fn negate_checked(x: I32) -> Option[I32];

    ## Returns `false` for `0i32` and `true` for every nonzero value.
    pub open fn is_nonzero(x: I32) -> Bool {
        if 0i32 = x { false } else { true }
    }

    ## An `I32` value with evidence that `I32.is_nonzero` holds.
    pub open static NonZero: Type@<0> = I32 when I32.is_nonzero(self);

    ## Saturating truncating division. Dividing `min` by `-1i32` clamps to `max`.
    pub primitive fn divide_sat(x: I32, y: I32.NonZero) -> I32;

    ## Wrapping truncating division. Dividing `min` by `-1i32` wraps to `min`.
    pub primitive fn divide_wrap(x: I32, y: I32.NonZero) -> I32;

    ## Checked truncating division. Returns `None` when `y` is zero or on `min / -1i32`.
    pub primitive fn divide_checked(x: I32, y: I32) -> Option[I32];

    ## Truncating remainder with the dividend's sign. `min % -1i32` is `0i32`.
    pub primitive fn remainder(x: I32, y: I32.NonZero) -> I32;

    ## Checked truncating remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: I32, y: I32) -> Option[I32] {
        if h: I32.is_nonzero(y) {
            Option[I32].Some { value: I32.remainder(x, Refined[I32, z => when (I32.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[I32].None {}
        }
    }

    ## Bitwise AND on the two's-complement representation.
    pub primitive fn bit_and(x: I32, y: I32) -> I32;

    ## Bitwise OR on the two's-complement representation.
    pub primitive fn bit_or(x: I32, y: I32) -> I32;

    ## Bitwise XOR on the two's-complement representation.
    pub primitive fn bit_xor(x: I32, y: I32) -> I32;

    ## Bitwise complement on the two's-complement representation.
    pub primitive fn bit_not(x: I32) -> I32;

    ## Left shift with zero fill on the two's-complement representation. Shifts of `32` or more yield `0i32`.
    pub primitive fn shl(x: I32, shift: U8) -> I32;

    ## Arithmetic right shift with sign extension. Shifts of `32` or more yield `0i32` or `-1i32`.
    pub primitive fn shr(x: I32, shift: U8) -> I32;

    ## Rotates bits left by `shift % 32`.
    pub primitive fn rotate_left(x: I32, shift: U8) -> I32;

    ## Rotates bits right by `shift % 32`.
    pub primitive fn rotate_right(x: I32, shift: U8) -> I32;

    ## Counts set bits in the two's-complement representation (`0u8` to `32u8`).
    pub primitive fn count_ones(x: I32) -> U8;

    ## Counts leading zero bits in the two's-complement representation (`0u8` to `32u8`).
    pub primitive fn leading_zeros(x: I32) -> U8;

    ## Counts trailing zero bits in the two's-complement representation (`0u8` to `32u8`).
    pub primitive fn trailing_zeros(x: I32) -> U8;

    ## Tests equality of two `I32` values.
    pub primitive fn same(x: I32, y: I32) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: I32, y: I32) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: I32, y: I32) -> Bool {
        if I32.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: I32, y: I32) -> Bool { I32.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: I32, y: I32) -> Bool { I32.lt(y, x) }
}

## Signed 64-bit two's-complement machine integers (`-2^63` to `2^63 - 1`).
pub primitive type I64 {
    ## Minimum representable `I64` value (`-9223372036854775808`).
    pub primitive static min: I64;

    ## Maximum representable `I64` value (`9223372036854775807`).
    pub primitive static max: I64;

    ## Embeds an `I64` value losslessly as a mathematical integer.
    pub primitive fn to_int(x: I64) -> Int;

    ## Clamps an integer to `[-2^63, 2^63 - 1]`.
    pub primitive fn from_int_sat(x: Int) -> I64;

    ## Reduces an integer modulo `2^64` into `[-2^63, 2^63 - 1]`.
    pub primitive fn from_int_wrap(x: Int) -> I64;

    ## Returns `Some` when `x` lies in `[-2^63, 2^63 - 1]`, and `None` otherwise.
    pub primitive fn try_from_int(x: Int) -> Option[I64];

    ## Reinterprets the bit pattern of a `U64` as two's-complement `I64`.
    pub primitive fn from_unsigned_bits(x: U64) -> I64;

    ## Reinterprets the two's-complement bit pattern of an `I64` as `U64`.
    pub primitive fn to_unsigned_bits(x: I64) -> U64;

    ## Widens an `I8` value losslessly to `I64`.
    pub primitive fn from_i8(x: I8) -> I64;

    ## Widens an `I16` value losslessly to `I64`.
    pub primitive fn from_i16(x: I16) -> I64;

    ## Widens an `I32` value losslessly to `I64`.
    pub primitive fn from_i32(x: I32) -> I64;

    ## Widens a `U8` value losslessly to `I64`.
    pub primitive fn from_u8(x: U8) -> I64;

    ## Widens a `U16` value losslessly to `I64`.
    pub primitive fn from_u16(x: U16) -> I64;

    ## Widens a `U32` value losslessly to `I64`.
    pub primitive fn from_u32(x: U32) -> I64;

    ## Saturating addition.
    pub primitive fn add_sat(x: I64, y: I64) -> I64;

    ## Wrapping addition modulo `2^64`.
    pub primitive fn add_wrap(x: I64, y: I64) -> I64;

    ## Checked addition. Returns `None` on overflow or underflow.
    pub primitive fn add_checked(x: I64, y: I64) -> Option[I64];

    ## Saturating subtraction.
    pub primitive fn subtract_sat(x: I64, y: I64) -> I64;

    ## Wrapping subtraction modulo `2^64`.
    pub primitive fn subtract_wrap(x: I64, y: I64) -> I64;

    ## Checked subtraction. Returns `None` on overflow or underflow.
    pub primitive fn subtract_checked(x: I64, y: I64) -> Option[I64];

    ## Saturating multiplication.
    pub primitive fn multiply_sat(x: I64, y: I64) -> I64;

    ## Wrapping multiplication modulo `2^64`.
    pub primitive fn multiply_wrap(x: I64, y: I64) -> I64;

    ## Checked multiplication. Returns `None` on overflow or underflow.
    pub primitive fn multiply_checked(x: I64, y: I64) -> Option[I64];

    ## Saturating negation. Negating `min` clamps to `max`.
    pub primitive fn negate_sat(x: I64) -> I64;

    ## Wrapping negation modulo `2^64`. Negating `min` wraps to `min`.
    pub primitive fn negate_wrap(x: I64) -> I64;

    ## Checked negation. Returns `None` for `min`.
    pub primitive fn negate_checked(x: I64) -> Option[I64];

    ## Returns `false` for `0i64` and `true` for every nonzero value.
    pub open fn is_nonzero(x: I64) -> Bool {
        if 0i64 = x { false } else { true }
    }

    ## An `I64` value with evidence that `I64.is_nonzero` holds.
    pub open static NonZero: Type@<0> = I64 when I64.is_nonzero(self);

    ## Saturating truncating division. Dividing `min` by `-1i64` clamps to `max`.
    pub primitive fn divide_sat(x: I64, y: I64.NonZero) -> I64;

    ## Wrapping truncating division. Dividing `min` by `-1i64` wraps to `min`.
    pub primitive fn divide_wrap(x: I64, y: I64.NonZero) -> I64;

    ## Checked truncating division. Returns `None` when `y` is zero or on `min / -1i64`.
    pub primitive fn divide_checked(x: I64, y: I64) -> Option[I64];

    ## Truncating remainder with the dividend's sign. `min % -1i64` is `0i64`.
    pub primitive fn remainder(x: I64, y: I64.NonZero) -> I64;

    ## Checked truncating remainder. Returns `None` when `y` is zero.
    pub open fn remainder_checked(x: I64, y: I64) -> Option[I64] {
        if h: I64.is_nonzero(y) {
            Option[I64].Some { value: I64.remainder(x, Refined[I64, z => when (I64.is_nonzero(z))] { value: y, valid: h }) }
        } else {
            Option[I64].None {}
        }
    }

    ## Bitwise AND on the two's-complement representation.
    pub primitive fn bit_and(x: I64, y: I64) -> I64;

    ## Bitwise OR on the two's-complement representation.
    pub primitive fn bit_or(x: I64, y: I64) -> I64;

    ## Bitwise XOR on the two's-complement representation.
    pub primitive fn bit_xor(x: I64, y: I64) -> I64;

    ## Bitwise complement on the two's-complement representation.
    pub primitive fn bit_not(x: I64) -> I64;

    ## Left shift with zero fill on the two's-complement representation. Shifts of `64` or more yield `0i64`.
    pub primitive fn shl(x: I64, shift: U8) -> I64;

    ## Arithmetic right shift with sign extension. Shifts of `64` or more yield `0i64` or `-1i64`.
    pub primitive fn shr(x: I64, shift: U8) -> I64;

    ## Rotates bits left by `shift % 64`.
    pub primitive fn rotate_left(x: I64, shift: U8) -> I64;

    ## Rotates bits right by `shift % 64`.
    pub primitive fn rotate_right(x: I64, shift: U8) -> I64;

    ## Counts set bits in the two's-complement representation (`0u8` to `64u8`).
    pub primitive fn count_ones(x: I64) -> U8;

    ## Counts leading zero bits in the two's-complement representation (`0u8` to `64u8`).
    pub primitive fn leading_zeros(x: I64) -> U8;

    ## Counts trailing zero bits in the two's-complement representation (`0u8` to `64u8`).
    pub primitive fn trailing_zeros(x: I64) -> U8;

    ## Tests equality of two `I64` values.
    pub primitive fn same(x: I64, y: I64) -> Bool;

    ## Tests whether `x <= y`.
    pub primitive fn le(x: I64, y: I64) -> Bool;

    ## Tests whether `x < y`.
    pub open fn lt(x: I64, y: I64) -> Bool {
        if I64.le(y, x) { false } else { true }
    }

    ## Tests whether `x >= y`.
    pub open fn ge(x: I64, y: I64) -> Bool { I64.le(y, x) }

    ## Tests whether `x > y`.
    pub open fn gt(x: I64, y: I64) -> Bool { I64.lt(y, x) }
}

## IEEE 754 binary32 values. Use `bits` to observe the representation, including NaN payloads.
pub primitive type F32 {
    ## Interprets the 32 bits of a `U32` as an IEEE 754 binary32 encoding.
    pub primitive fn from_bits(bits: U32) -> F32;

    ## Returns the 32-bit encoding as `U32`, including the sign of zero and any NaN payload.
    pub primitive fn bits(x: F32) -> U32;

    ## Rounds an integer to the nearest binary32 value, breaking ties to even.
    pub primitive fn from_int(x: Int) -> F32;

    ## Rounds an exact rational to the nearest binary32 value, breaking ties to even.
    pub primitive fn from_rat(x: Rat) -> F32;

    ## Rounds an exact rational toward negative infinity to the greatest binary32 not exceeding `x`.
    pub primitive fn from_rat_down(x: Rat) -> F32;

    ## Rounds an exact rational toward positive infinity to the least binary32 not less than `x`.
    pub primitive fn from_rat_up(x: Rat) -> F32;

    ## Returns `Some` of the exact canonical rational for finite inputs, and `None` for infinities and NaNs.
    pub primitive fn to_rat(x: F32) -> Option[Rat];

    ## Truncates finite values toward zero into an integer; returns `None` for infinities and NaNs.
    pub primitive fn to_int_trunc(x: F32) -> Option[Int];

    ## Rounds to binary32 with ties to even. A NaN becomes the canonical quiet NaN.
    pub primitive fn from_f64(x: F64) -> F32;

    ## Adds with one rounding to nearest, ties to even.
    pub primitive fn add(x: F32, y: F32) -> F32;

    ## Subtracts with one rounding to nearest, ties to even.
    pub primitive fn subtract(x: F32, y: F32) -> F32;

    ## Multiplies with one rounding to nearest, ties to even.
    pub primitive fn multiply(x: F32, y: F32) -> F32;

    ## Divides with one rounding to nearest, ties to even. Zero divisors follow IEEE 754.
    pub primitive fn divide(x: F32, y: F32) -> F32;

    ## Returns the correctly rounded square root, preserving signed zeros.
    pub primitive fn sqrt(x: F32) -> F32;

    ## Flips only the sign bit, even for a NaN.
    pub primitive fn negate(x: F32) -> F32;

    ## Clears only the sign bit, preserving NaN payloads.
    pub primitive fn abs(x: F32) -> F32;

    ## Returns a value with the magnitude of `x` and the sign bit of `sign`, preserving NaN payloads.
    pub primitive fn copysign(x: F32, sign: F32) -> F32;

    ## Returns the IEEE 754-2019 `minimumNumber` of `x` and `y`.
    pub primitive fn min_num(x: F32, y: F32) -> F32;

    ## Returns the IEEE 754-2019 `maximumNumber` of `x` and `y`.
    pub primitive fn max_num(x: F32, y: F32) -> F32;

    ## Steps toward positive infinity. A NaN becomes the canonical quiet NaN.
    pub primitive fn next_up(x: F32) -> F32;

    ## Steps toward negative infinity. A NaN becomes the canonical quiet NaN.
    pub primitive fn next_down(x: F32) -> F32;

    ## Compares numerically. Signed zeros compare equal. A NaN never compares equal.
    pub primitive fn same(x: F32, y: F32) -> Bool;

    ## Tests strict numerical order. Returns `false` if either operand is a NaN.
    pub primitive fn lt(x: F32, y: F32) -> Bool;

    ## Tests non-strict numerical order. Returns `false` if either operand is a NaN.
    pub primitive fn le(x: F32, y: F32) -> Bool;

    ## Tests strict greater-than numerical order. Returns `false` if either operand is a NaN.
    pub open fn gt(x: F32, y: F32) -> Bool { F32.lt(y, x) }

    ## Tests non-strict greater-or-equal numerical order. Returns `false` if either operand is a NaN.
    pub open fn ge(x: F32, y: F32) -> Bool { F32.le(y, x) }

    ## Returns `false` for infinities and NaNs, `true` for all other values.
    pub primitive fn is_finite(x: F32) -> Bool;

    ## Returns `true` if and only if `x` is a NaN.
    pub primitive fn is_nan(x: F32) -> Bool;

    ## Returns `true` if and only if `x` is positive or negative infinity.
    pub primitive fn is_infinite(x: F32) -> Bool;

    ## Rounds toward negative infinity. A NaN becomes the canonical quiet NaN.
    pub fn from_f64_down(x: F64) -> F32 {
        let y = F32.from_f64(x);
        let z = F64.from_f32(y);
        if F64.lt(x, z) { F32.next_down(y) } else { y }
    }

    ## Rounds toward positive infinity. A NaN becomes the canonical quiet NaN.
    pub fn from_f64_up(x: F64) -> F32 {
        let y = F32.from_f64(x);
        let z = F64.from_f32(y);
        if F64.lt(z, x) { F32.next_up(y) } else { y }
    }
}

## IEEE 754 binary64 values. Use `bits` to observe the representation, including NaN payloads.
pub primitive type F64 {
    ## Interprets the 64 bits of a `U64` as an IEEE 754 binary64 encoding.
    pub primitive fn from_bits(bits: U64) -> F64;

    ## Returns the 64-bit encoding as `U64`, including the sign of zero and any NaN payload.
    pub primitive fn bits(x: F64) -> U64;

    ## Rounds an integer to the nearest binary64 value, breaking ties to even.
    pub primitive fn from_int(x: Int) -> F64;

    ## Rounds an exact rational to the nearest binary64 value, breaking ties to even.
    pub primitive fn from_rat(x: Rat) -> F64;

    ## Rounds an exact rational toward negative infinity to the greatest binary64 not exceeding `x`.
    pub primitive fn from_rat_down(x: Rat) -> F64;

    ## Rounds an exact rational toward positive infinity to the least binary64 not less than `x`.
    pub primitive fn from_rat_up(x: Rat) -> F64;

    ## Returns `Some` of the exact canonical rational for finite inputs, and `None` for infinities and NaNs.
    pub primitive fn to_rat(x: F64) -> Option[Rat];

    ## Truncates finite values toward zero into an integer; returns `None` for infinities and NaNs.
    pub primitive fn to_int_trunc(x: F64) -> Option[Int];

    ## Widens exactly except that a NaN becomes the canonical quiet NaN.
    pub primitive fn from_f32(x: F32) -> F64;

    ## Adds with one rounding to nearest, ties to even.
    pub primitive fn add(x: F64, y: F64) -> F64;

    ## Subtracts with one rounding to nearest, ties to even.
    pub primitive fn subtract(x: F64, y: F64) -> F64;

    ## Multiplies with one rounding to nearest, ties to even.
    pub primitive fn multiply(x: F64, y: F64) -> F64;

    ## Divides with one rounding to nearest, ties to even. Zero divisors follow IEEE 754.
    pub primitive fn divide(x: F64, y: F64) -> F64;

    ## Returns the correctly rounded square root, preserving signed zeros.
    pub primitive fn sqrt(x: F64) -> F64;

    ## Flips only the sign bit, even for a NaN.
    pub primitive fn negate(x: F64) -> F64;

    ## Clears only the sign bit, preserving NaN payloads.
    pub primitive fn abs(x: F64) -> F64;

    ## Returns a value with the magnitude of `x` and the sign bit of `sign`, preserving NaN payloads.
    pub primitive fn copysign(x: F64, sign: F64) -> F64;

    ## Returns the IEEE 754-2019 `minimumNumber` of `x` and `y`.
    pub primitive fn min_num(x: F64, y: F64) -> F64;

    ## Returns the IEEE 754-2019 `maximumNumber` of `x` and `y`.
    pub primitive fn max_num(x: F64, y: F64) -> F64;

    ## Steps toward positive infinity. A NaN becomes the canonical quiet NaN.
    pub primitive fn next_up(x: F64) -> F64;

    ## Steps toward negative infinity. A NaN becomes the canonical quiet NaN.
    pub primitive fn next_down(x: F64) -> F64;

    ## Compares numerically. Signed zeros compare equal. A NaN never compares equal.
    pub primitive fn same(x: F64, y: F64) -> Bool;

    ## Tests strict numerical order. Returns `false` if either operand is a NaN.
    pub primitive fn lt(x: F64, y: F64) -> Bool;

    ## Tests non-strict numerical order. Returns `false` if either operand is a NaN.
    pub primitive fn le(x: F64, y: F64) -> Bool;

    ## Tests strict greater-than numerical order. Returns `false` if either operand is a NaN.
    pub open fn gt(x: F64, y: F64) -> Bool { F64.lt(y, x) }

    ## Tests non-strict greater-or-equal numerical order. Returns `false` if either operand is a NaN.
    pub open fn ge(x: F64, y: F64) -> Bool { F64.le(y, x) }

    ## Returns `false` for infinities and NaNs, `true` for all other values.
    pub primitive fn is_finite(x: F64) -> Bool;

    ## Returns `true` if and only if `x` is a NaN.
    pub primitive fn is_nan(x: F64) -> Bool;

    ## Returns `true` if and only if `x` is positive or negative infinity.
    pub primitive fn is_infinite(x: F64) -> Bool;
}
