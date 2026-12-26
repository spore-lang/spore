# Read a four-byte little-endian count. A failed snapshot returns -1.
fn count(snapshot: Either[Unit, List[Byte]]) -> Int {
    match snapshot {
        Either.Left { ... } => -1,
        Either.Right { value: let bytes } => {
            List.induct[Byte](_ => Int, 0, (b, _, rest) => b.value + 256 * rest, bytes)
        }
    }
}

fn main() ~> (: Int, : Int) {
    let failed = (-1, -1);
    match ByteBuffer.new(4) {
        Either.Left { ... } => failed,
        Either.Right { value: let buffer } => {
            let alias = buffer;
            let size = ByteBuffer.length(buffer);
            if ByteBuffer.write(buffer, 0, [255, 0, 0, 0]) {
                let draft = ByteBuffer.snapshot(buffer, 0, size);
                # Patching the header through the alias leaves draft intact.
                if ByteBuffer.write_u32_le(alias, 0, 256) {
                    let current = ByteBuffer.snapshot(buffer, 0, size);
                    (count(draft), count(current))
                } else { failed }
            } else { failed }
        }
    }
}
