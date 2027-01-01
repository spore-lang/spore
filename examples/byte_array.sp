import bytes;
import numeric;

# Read a four-byte little-endian count. A failed slice returns -1.
fn count(slice: Option[List[Byte]]) -> Int {
    match slice {
        Option.None {} => -1,
        Option.Some { value: let xs } => {
            List.induct[Byte](
                _ => Int,
                0,
                (b, _, rest) => numeric.U8.to_int(b) + 256 * rest,
                xs,
            )
        }
    }
}

fn main() -> (: Int, : Int) {
    let failed = (-1, -1);
    match ByteArray.new(4) {
        Option.None {} => failed,
        Option.Some { value: let initial } => {
            let size = ByteArray.length(initial);
            match ByteArray.write(initial, 0, [255u8, 0u8, 0u8, 0u8]) {
                Option.None {} => failed,
                Option.Some { value: let draft } => {
                    let before = ByteArray.slice(draft, 0, size);
                    # Updating a live value preserves earlier slices while unshared steps reuse storage.
                    match bytes.write_u32_le(draft, 0, 256u32) {
                        Option.None {} => failed,
                        Option.Some { value: let current } => {
                            let after = ByteArray.slice(current, 0, size);
                            (count(before), count(after))
                        }
                    }
                }
            }
        }
    }
}
