import numeric;

# Read a four-byte little-endian count. A failed snapshot returns -1.
fn count(snapshot: Option[List[Byte]]) -> Int {
    match snapshot {
        Option.None {} => -1,
        Option.Some { value: let bytes } => {
            List.induct[Byte](
                _ => Int,
                0,
                (b, _, rest) => numeric.U8.to_int(b) + 256 * rest,
                bytes,
            )
        }
    }
}

fn main() ~> (: Int, : Int) {
    let failed = (-1, -1);
    match ByteBuffer.new(4) {
        Option.None {} => failed,
        Option.Some { value: let buffer } => {
            let alias = buffer;
            let size = ByteBuffer.length(buffer);
            if ByteBuffer.write(buffer, 0, [255u8, 0u8, 0u8, 0u8]) {
                let draft = ByteBuffer.snapshot(buffer, 0, size);
                # Patching the header through the alias leaves draft intact.
                if ByteBuffer.write_u32_le(alias, 0, 256u32) {
                    let current = ByteBuffer.snapshot(buffer, 0, size);
                    (count(draft), count(current))
                } else { failed }
            } else { failed }
        }
    }
}
