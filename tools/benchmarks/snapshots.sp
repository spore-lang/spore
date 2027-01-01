import numeric;

# Hold a complete packet while patching the next header through the same buffer.
fn patch(buffer: ByteBuffer, left: Int, total: Int) ~> Int {
    if left == 0 { total }
    else if ByteBuffer.write_u32_le(buffer, 0, 1u32) {
        let saved = ByteBuffer.snapshot(buffer, 0, 4096);
        if ByteBuffer.write_u32_le(buffer, 0, 2u32) {
            match saved {
                Option.Some { value: List.Item { value: let first, ... } } => {
                    patch(buffer, left - 1, total + numeric.U8.to_int(first))
                },
                _ => -1,
            }
        } else { -1 }
    } else { -1 }
}

fn main() ~> Int {
    match ByteBuffer.new(4096) {
        Option.Some { value: let buffer } => patch(buffer, 12000, 0),
        _ => -1,
    }
}
