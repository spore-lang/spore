@doc.module("""
Pure little-endian and big-endian wire codecs over `ByteArray` using `numeric` fixed-width types.
Write `import bytes;` to read and write unaligned fixed-width integers and IEEE 754 floats in arrays and slices. Offsets are relative to the visible range.
""")

import numeric;

## Reads a little-endian unsigned 16-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn read_u16_le(bytes: ByteArray, offset: Int) -> Option[numeric.U16] {
    match ByteArray.slice(bytes, offset, 2) {
        Option[ByteArray].None {} => Option[numeric.U16].None {},
        Option[ByteArray].Some { value: let xs } => numeric.U16.from_le_bytes(ByteArray.to_list(xs))
    }
}

## Writes a little-endian unsigned 16-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn write_u16_le(bytes: ByteArray, offset: Int, value: numeric.U16) -> Option[ByteArray] {
    ByteArray.write(bytes, offset, ByteArray.from_list(numeric.U16.to_le_bytes(value)))
}

## Reads a big-endian unsigned 16-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn read_u16_be(bytes: ByteArray, offset: Int) -> Option[numeric.U16] {
    match ByteArray.slice(bytes, offset, 2) {
        Option[ByteArray].None {} => Option[numeric.U16].None {},
        Option[ByteArray].Some { value: let xs } => numeric.U16.from_be_bytes(ByteArray.to_list(xs))
    }
}

## Writes a big-endian unsigned 16-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn write_u16_be(bytes: ByteArray, offset: Int, value: numeric.U16) -> Option[ByteArray] {
    ByteArray.write(bytes, offset, ByteArray.from_list(numeric.U16.to_be_bytes(value)))
}

## Reads a little-endian unsigned 32-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn read_u32_le(bytes: ByteArray, offset: Int) -> Option[numeric.U32] {
    match ByteArray.slice(bytes, offset, 4) {
        Option[ByteArray].None {} => Option[numeric.U32].None {},
        Option[ByteArray].Some { value: let xs } => numeric.U32.from_le_bytes(ByteArray.to_list(xs))
    }
}

## Writes a little-endian unsigned 32-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn write_u32_le(bytes: ByteArray, offset: Int, value: numeric.U32) -> Option[ByteArray] {
    ByteArray.write(bytes, offset, ByteArray.from_list(numeric.U32.to_le_bytes(value)))
}

## Reads a big-endian unsigned 32-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn read_u32_be(bytes: ByteArray, offset: Int) -> Option[numeric.U32] {
    match ByteArray.slice(bytes, offset, 4) {
        Option[ByteArray].None {} => Option[numeric.U32].None {},
        Option[ByteArray].Some { value: let xs } => numeric.U32.from_be_bytes(ByteArray.to_list(xs))
    }
}

## Writes a big-endian unsigned 32-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn write_u32_be(bytes: ByteArray, offset: Int, value: numeric.U32) -> Option[ByteArray] {
    ByteArray.write(bytes, offset, ByteArray.from_list(numeric.U32.to_be_bytes(value)))
}

## Reads a little-endian unsigned 64-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn read_u64_le(bytes: ByteArray, offset: Int) -> Option[numeric.U64] {
    match ByteArray.slice(bytes, offset, 8) {
        Option[ByteArray].None {} => Option[numeric.U64].None {},
        Option[ByteArray].Some { value: let xs } => numeric.U64.from_le_bytes(ByteArray.to_list(xs))
    }
}

## Writes a little-endian unsigned 64-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn write_u64_le(bytes: ByteArray, offset: Int, value: numeric.U64) -> Option[ByteArray] {
    ByteArray.write(bytes, offset, ByteArray.from_list(numeric.U64.to_le_bytes(value)))
}

## Reads a big-endian unsigned 64-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn read_u64_be(bytes: ByteArray, offset: Int) -> Option[numeric.U64] {
    match ByteArray.slice(bytes, offset, 8) {
        Option[ByteArray].None {} => Option[numeric.U64].None {},
        Option[ByteArray].Some { value: let xs } => numeric.U64.from_be_bytes(ByteArray.to_list(xs))
    }
}

## Writes a big-endian unsigned 64-bit integer at `offset`. Returns `None` when out of bounds.
pub open fn write_u64_be(bytes: ByteArray, offset: Int, value: numeric.U64) -> Option[ByteArray] {
    ByteArray.write(bytes, offset, ByteArray.from_list(numeric.U64.to_be_bytes(value)))
}

## Reads a little-endian IEEE 754 binary32 at `offset`. Returns `None` when out of bounds.
pub open fn read_f32_le(bytes: ByteArray, offset: Int) -> Option[numeric.F32] {
    match read_u32_le(bytes, offset) {
        Option[numeric.U32].None {} => Option[numeric.F32].None {},
        Option[numeric.U32].Some { value: let bits } => Option[numeric.F32].Some { value: numeric.F32.from_bits(bits) }
    }
}

## Writes a little-endian IEEE 754 binary32 at `offset`. Returns `None` when out of bounds.
pub open fn write_f32_le(bytes: ByteArray, offset: Int, value: numeric.F32) -> Option[ByteArray] {
    write_u32_le(bytes, offset, numeric.F32.bits(value))
}

## Reads a big-endian IEEE 754 binary32 at `offset`. Returns `None` when out of bounds.
pub open fn read_f32_be(bytes: ByteArray, offset: Int) -> Option[numeric.F32] {
    match read_u32_be(bytes, offset) {
        Option[numeric.U32].None {} => Option[numeric.F32].None {},
        Option[numeric.U32].Some { value: let bits } => Option[numeric.F32].Some { value: numeric.F32.from_bits(bits) }
    }
}

## Writes a big-endian IEEE 754 binary32 at `offset`. Returns `None` when out of bounds.
pub open fn write_f32_be(bytes: ByteArray, offset: Int, value: numeric.F32) -> Option[ByteArray] {
    write_u32_be(bytes, offset, numeric.F32.bits(value))
}

## Reads a little-endian IEEE 754 binary64 at `offset`. Returns `None` when out of bounds.
pub open fn read_f64_le(bytes: ByteArray, offset: Int) -> Option[numeric.F64] {
    match read_u64_le(bytes, offset) {
        Option[numeric.U64].None {} => Option[numeric.F64].None {},
        Option[numeric.U64].Some { value: let bits } => Option[numeric.F64].Some { value: numeric.F64.from_bits(bits) }
    }
}

## Writes a little-endian IEEE 754 binary64 at `offset`. Returns `None` when out of bounds.
pub open fn write_f64_le(bytes: ByteArray, offset: Int, value: numeric.F64) -> Option[ByteArray] {
    write_u64_le(bytes, offset, numeric.F64.bits(value))
}

## Reads a big-endian IEEE 754 binary64 at `offset`. Returns `None` when out of bounds.
pub open fn read_f64_be(bytes: ByteArray, offset: Int) -> Option[numeric.F64] {
    match read_u64_be(bytes, offset) {
        Option[numeric.U64].None {} => Option[numeric.F64].None {},
        Option[numeric.U64].Some { value: let bits } => Option[numeric.F64].Some { value: numeric.F64.from_bits(bits) }
    }
}

## Writes a big-endian IEEE 754 binary64 at `offset`. Returns `None` when out of bounds.
pub open fn write_f64_be(bytes: ByteArray, offset: Int, value: numeric.F64) -> Option[ByteArray] {
    write_u64_be(bytes, offset, numeric.F64.bits(value))
}
