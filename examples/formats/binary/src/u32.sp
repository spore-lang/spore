import binary;

## Accept exactly the unsigned 32-bit range.
pub fn checked(n: Int) -> Either[binary.Error, binary.U32] {
    if 0 <= n, n < 4294967296 {
        Either[binary.Error, binary.U32].Right { value: n }
    } else { Either[binary.Error, binary.U32].Left { value: binary.Error.OutOfRange {} } }
}

## Keep the low 32 bits, including for negative inputs.
# The Euclidean remainder is in range. Recheck that bound at the refinement
# boundary just as for a Byte. This does not reject a signed input.
pub fn wrapping(n: Int) -> binary.U32 {
    let r = n % 4294967296;
    if 0 <= r, r < 4294967296 { r } else { 0 }
}

fn byte(n: Int) -> Byte {
    let r = n % 256;
    if 0 <= r, r < 256 { r } else { 0 }
}

## Encode the least significant byte first.
pub fn write_le(x: binary.U32) -> List[Byte] {
    let n = x.value;
    [byte(n), byte(n / 256), byte(n / 65536), byte(n / 16777216)]
}

## Consume four bytes without traversing the rest of the input.
pub fn read_le(bytes: List[Byte]) -> Either[binary.Error, binary.Read[binary.U32]] {
    match bytes {
        List.Item {
            value: let a,
            rest: List.Item {
                value: let b,
                rest: List.Item {
                    value: let c,
                    rest: List.Item { value: let d, rest: let rest },
                },
            },
        } => {
            let n = a.value + 256 * (b.value + 256 * (c.value + 256 * d.value));
            Either[binary.Error, binary.Read[binary.U32]].Right {
                value: binary.Read[binary.U32] { value: wrapping(n), rest: rest }
            }
        },
        _ => Either[binary.Error, binary.Read[binary.U32]].Left { value: binary.Error.ShortInput {} },
    }
}

# Extract the two low bits, then continue with the two unsigned quotients.
fn intersect(left: Nat, x: Int, y: Int) -> Int {
    if x == 0 { 0 } else if y == 0 { 0 } else {
        match left {
            Nat.Zero {} => 0,
            Nat.Succ { previous: let n } => x % 2 * (y % 2) + 2 * intersect(n, x / 2, y / 2),
        }
    }
}

pub fn bit_and(x: binary.U32, y: binary.U32) -> binary.U32 {
    wrapping(Int.induct(_ => Int, n => intersect(n, x.value, y.value), _ => 0, 32))
}

# x + y counts shared bits twice. Keep one copy for OR and none for XOR.
pub fn bit_or(x: binary.U32, y: binary.U32) -> binary.U32 {
    wrapping(x.value + y.value - bit_and(x, y).value)
}

pub fn bit_xor(x: binary.U32, y: binary.U32) -> binary.U32 {
    wrapping(x.value + y.value - 2 * bit_and(x, y).value)
}

pub fn bit_not(x: binary.U32) -> binary.U32 { wrapping(-1 - x.value) }

## Discard high bits and fill the low bits with zero.
pub fn shift_left(x: binary.U32, count: Int) -> Either[binary.Error, binary.U32] {
    binary.shift[binary.U32](x.value, count, 32, n => n * 2, wrapping)
}

## Fill the high bits with zero.
pub fn shift_right(x: binary.U32, count: Int) -> Either[binary.Error, binary.U32] {
    binary.shift[binary.U32](x.value, count, 32, n => n / 2, wrapping)
}
