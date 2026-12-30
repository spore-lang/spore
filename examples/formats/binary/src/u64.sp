import binary;
import u32;

## Accept exactly the unsigned 64-bit range.
pub fn checked(n: Int) -> Either[binary.Error, binary.U64] {
    if 0 <= n, n < 18446744073709551616 {
        Either[binary.Error, binary.U64].Right { value: n }
    } else { Either[binary.Error, binary.U64].Left { value: binary.Error.OutOfRange {} } }
}

## Keep the low 64 bits, including for negative inputs.
pub fn wrapping(n: Int) -> binary.U64 {
    let r = n % 18446744073709551616;
    if 0 <= r, r < 18446744073709551616 { r } else { 0 }
}

fn low(x: binary.U64) -> binary.U32 { u32.wrapping(x.value) }
fn high(x: binary.U64) -> binary.U32 { u32.wrapping(x.value / 4294967296) }

fn join(lo: binary.U32, hi: binary.U32) -> binary.U64 {
    wrapping(lo.value + 4294967296 * hi.value)
}

## Encode the low word first, with each half in little-endian order.
pub fn write_le(x: binary.U64) -> List[Byte] {
    List.append[Byte](u32.write_le(low(x)), u32.write_le(high(x)))
}

## Consume eight bytes and leave any following fields untouched.
pub fn read_le(bytes: List[Byte]) -> Either[binary.Error, binary.Read[binary.U64]] {
    match u32.read_le(bytes) {
        Either.Left { value: let e } => Either[binary.Error, binary.Read[binary.U64]].Left { value: e },
        Either.Right { value: let lo } => match u32.read_le(lo.rest) {
            Either.Left { value: let e } => Either[binary.Error, binary.Read[binary.U64]].Left { value: e },
            Either.Right { value: let hi } => Either[binary.Error, binary.Read[binary.U64]].Right {
                value: binary.Read[binary.U64] { value: join(lo.value, hi.value), rest: hi.rest }
            },
        },
    }
}

pub fn bit_and(x: binary.U64, y: binary.U64) -> binary.U64 {
    join(u32.bit_and(low(x), low(y)), u32.bit_and(high(x), high(y)))
}

# x + y counts shared bits twice. Keep one copy for OR and none for XOR.
pub fn bit_or(x: binary.U64, y: binary.U64) -> binary.U64 {
    wrapping(x.value + y.value - bit_and(x, y).value)
}

pub fn bit_xor(x: binary.U64, y: binary.U64) -> binary.U64 {
    wrapping(x.value + y.value - 2 * bit_and(x, y).value)
}

pub fn bit_not(x: binary.U64) -> binary.U64 { wrapping(-1 - x.value) }

## Discard high bits and fill the low bits with zero.
pub fn shift_left(x: binary.U64, count: Int) -> Either[binary.Error, binary.U64] {
    binary.shift[binary.U64](x.value, count, 64, n => n * 2, wrapping)
}

## Fill the high bits with zero.
pub fn shift_right(x: binary.U64, count: Int) -> Either[binary.Error, binary.U64] {
    binary.shift[binary.U64](x.value, count, 64, n => n / 2, wrapping)
}
