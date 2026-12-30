import os;
import ports;

pub type Output {
    pub field write_some: (List[Byte], Int) ~> Int;
}

fn send(out: Output, bytes: List[Byte], offset: Int, end: Int) ~> Bool {
    if offset == end {
        true
    } else {
        let n = out.write_some(bytes, offset);
        if n > 0, n <= end - offset {
            send(out, bytes, offset + n, end)
        } else { false }
    }
}

fn write(out: Output, text: Str) ~> Bool {
    let codes = List.map[Scalar, Int](Scalar.to_int, Str.scalars(text));
    match os.encode_scalars(codes) {
        Either.Left { ... } => false,
        Either.Right { value: let bytes } => send(out, bytes, 0, List.length[Byte](bytes)),
    }
}

pub fn provide(out: Output) -> ports.Provider {
    ports.Provider { write: text => write(out, text) }
}
