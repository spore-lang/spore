import bytes;
import numeric;

# Hold a full-length slice while patching the next header in a copy-on-write loop.
fn patch(buffer: ByteArray, left: Nat, total: Int) -> Int {
    match left {
        Nat.Zero {} => total,
        Nat.Succ { previous: let prev } => {
            match bytes.write_u32_le(buffer, 0, 1u32) {
                Option.Some { value: let staged } => {
                    let saved = ByteArray.slice(staged, 0, 4096);
                    match bytes.write_u32_le(staged, 0, 2u32) {
                        Option.Some { value: let next } => {
                            match saved {
                                Option.Some { value: List.Item { value: let first, ... } } => {
                                    patch(next, prev, total + numeric.U8.to_int(first))
                                },
                                _ => -1,
                            }
                        },
                        Option.None {} => -1,
                    }
                },
                Option.None {} => -1,
            }
        }
    }
}

fn main() -> Int {
    match (ByteArray.new(4096), Int.to_nat(12000)) {
        (Option.Some { value: let buffer }, Option.Some { value: let n }) => patch(buffer, n, 0),
        _ => -1,
    }
}
