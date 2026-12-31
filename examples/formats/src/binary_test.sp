import binary;
import numeric;
import u32;
import u64;

fn same_bytes(xs: List[Byte], ys: List[Byte]) -> Bool {
    match (xs, ys) {
        (List.Empty {}, List.Empty {}) => true,
        (List.Item { value: let a, rest: let tail }, List.Item { value: let b, rest: let rest })
            when numeric.U8.same(a, b) => same_bytes(tail, rest),
        _ => false,
    }
}

# A binary STL has an 80-byte header, a four-byte count and 50 bytes per facet.
# Check the count against the total size before considering a face allocation.
fn fits_stl(prefix: List[Byte], size: Int) -> Bool {
    match u32.read_le(prefix) {
        Either.Right { value: let read } when (List.Empty {} = read.rest) =>
            84 + 50 * read.value.value == size,
        _ => false,
    }
}

fn test_stl_count() -> Bool {
    let bytes: List[Byte] = [160u8, 134u8, 1u8, 0u8];
    if fits_stl(bytes, 5000084),
    Bool.False {} = fits_stl(bytes, 5000083),
    Bool.False {} = fits_stl([160u8, 134u8, 1u8], 5000084),
    Either.Right { value: let prefix } = u32.read_le(bytes) {
        if prefix.value.value == 100000 { same_bytes(u32.write_le(prefix.value), bytes) } else { false }
    } else { false }
}

fn test_checked_words() -> Bool {
    if Either.Left { value: binary.Error.OutOfRange {} } = u32.checked(-1),
    Either.Left { value: binary.Error.OutOfRange {} } = u32.checked(4294967296),
    Either.Left { value: binary.Error.OutOfRange {} } = u64.checked(-1),
    Either.Left { value: binary.Error.OutOfRange {} } = u64.checked(18446744073709551616),
    Either.Right { value: 0 } = u32.checked(0),
    Either.Right { value: 4294967295 } = u32.checked(4294967295),
    Either.Right { value: 0 } = u64.checked(0),
    Either.Right { value: 18446744073709551615 } = u64.checked(18446744073709551615) { true } else { false }
}

fn test_wrapping_words() -> Bool {
    let high = 340282366920938463463374607431768211456;
    if u32.wrapping(-1).value == 4294967295, u64.wrapping(-1).value == 18446744073709551615,
    u32.wrapping(4294967296).value == 0, u64.wrapping(18446744073709551616).value == 0,
    u32.wrapping(-high + 7).value == 7, u64.wrapping(high + 19).value == 19 { true } else { false }
}

fn test_prefix_reads() -> Bool {
    let x: binary.U32 = 2163216129;
    let y: binary.U64 = 18364758544493064720;
    let a: List[Byte] = [1u8, 15u8, 240u8, 128u8];
    let b: List[Byte] = [16u8, 50u8, 84u8, 118u8, 152u8, 186u8, 220u8, 254u8];
    let input = List.append[Byte](a, List.append[Byte](b, [0u8, 255u8]));
    if Either.Right { value: let first } = u32.read_le(input) {
        if Either.Right { value: let second } = u64.read_le(first.rest) {
            if first.value.value == x.value, second.value.value == y.value,
            same_bytes(second.rest, [0u8, 255u8]),
            same_bytes(u32.write_le(x), a), same_bytes(u64.write_le(y), b) { true } else { false }
        } else { false }
    } else { false }
}

fn test_short_input() -> Bool {
    if Either.Left { value: binary.Error.ShortInput {} } = u32.read_le([]),
    Either.Left { value: binary.Error.ShortInput {} } = u32.read_le([0u8, 1u8, 2u8]),
    Either.Left { value: binary.Error.ShortInput {} } = u64.read_le([0u8, 1u8]),
    Either.Left { value: binary.Error.ShortInput {} } = u64.read_le([0u8, 1u8, 2u8, 3u8, 4u8, 5u8, 6u8]) { true } else { false }
}

fn test_logic32() -> Bool {
    let x: binary.U32 = 2163216129;
    let y: binary.U32 = 1721329322;
    if u32.bit_and(x, y).value == 9438720, u32.bit_or(x, y).value == 3875106731,
    u32.bit_xor(x, y).value == 3865668011, u32.bit_not(x).value == 2131751166,
    Either.Right { value: 2013757568 } = u32.shift_left(x, 7),
    Either.Right { value: 4225031 } = u32.shift_right(x, 9) { true } else { false }
}

fn test_logic64() -> Bool {
    let x: binary.U64 = 18364758544493064720;
    let y: binary.U64 = 8038926917621157886;
    if u64.bit_and(x, y).value == 7966867809604993552, u64.bit_or(x, y).value == 18436817652509229054,
    u64.bit_xor(x, y).value == 10469949842904235502, u64.bit_not(x).value == 81985529216486895,
    Either.Right { value: 7952596333999228928 } = u64.shift_left(x, 7),
    Either.Right { value: 35868669032213017 } = u64.shift_right(x, 9) { true } else { false }
}

fn test_shift_limits() -> Bool {
    if Either.Right { value: 1 } = u32.shift_right(4294967295, 31),
    Either.Right { value: 2147483648 } = u32.shift_left(3, 31),
    Either.Right { value: 1 } = u64.shift_right(18446744073709551615, 63),
    Either.Right { value: 9223372036854775808 } = u64.shift_left(3, 63),
    Either.Right { value: 4294967295 } = u32.shift_left(4294967295, 0),
    Either.Right { value: 18446744073709551615 } = u64.shift_right(18446744073709551615, 0) { true } else { false }
}

fn test_invalid_shifts() -> Bool {
    let high = 340282366920938463463374607431768211456;
    if Either.Left { value: binary.Error.InvalidShift {} } = u32.shift_left(1, -1),
    Either.Left { value: binary.Error.InvalidShift {} } = u32.shift_right(1, 32),
    Either.Left { value: binary.Error.InvalidShift {} } = u64.shift_left(1, 64),
    Either.Left { value: binary.Error.InvalidShift {} } = u64.shift_right(1, -1),
    Either.Left { value: binary.Error.InvalidShift {} } = u32.shift_left(0, high),
    Either.Left { value: binary.Error.InvalidShift {} } = u64.shift_left(0, -high) { true } else { false }
}
