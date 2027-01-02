import bytes;
import numeric;

# A one-byte tag precedes the four-byte count. The saved slice still holds 255 after the update.
fn main() -> (: Int, : Int) {
    let packet = ByteArray.from_list([7u8, 255u8, 0u8, 0u8, 0u8]);
    if Option.Some { value: let saved } = ByteArray.slice(packet, 1, 4),
    Option.Some { value: let updated } = bytes.write_u32_le(packet, 1, 256u32) {
        if Option.Some { value: let before } = bytes.read_u32_le(saved, 0),
        Option.Some { value: let after } = bytes.read_u32_le(updated, 1) {
            (numeric.U32.to_int(before), numeric.U32.to_int(after))
        } else { (-1, -1) }
    } else { (-1, -1) }
}
