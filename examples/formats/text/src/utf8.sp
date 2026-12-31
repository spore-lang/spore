import numeric;
import os;
import text;

## A partial scalar retains its lead offset across empty and nonempty chunks.
pub type Decoder {
    cases {
        Ready { field at: Int; field rev: text.Text; }
        More {
            field start: Int;
            field at: Int;
            field left: Int;
            field low: Int;
            field high: Int;
            field scalar: Int;
            field rev: text.Text;
        }
        Invalid { field span: text.Span; }
    }
}

pub static initial = Decoder.Ready { at: 0, rev: [] };

fn invalid(start: Int, end: Int) -> Decoder {
    Decoder.Invalid { span: text.Span { start: start, end: end } }
}

fn emit(at: Int, rev: text.Text, n: Int) -> Decoder {
    Decoder.Ready { at: at + 1, rev: List[Int].Item { value: n, rest: rev } }
}

# Only the first continuation has narrower bounds for overlong sequences,
# surrogates and code points above U+10FFFF.
fn begin(at: Int, rev: text.Text, b: Int) -> Decoder {
    if b < 128 { emit(at, rev, b) } else if b < 194 { invalid(at, at + 1) } else if b < 224 {
        Decoder.More { start: at, at: at + 1, left: 1, low: 128, high: 191, scalar: b - 192, rev: rev }
    } else if b < 240 {
        Decoder.More {
            start: at, at: at + 1, left: 2, scalar: b - 224, rev: rev,
            low: if b == 224 { 160 } else { 128 }, high: if b == 237 { 159 } else { 191 },
        }
    } else if b < 245 {
        Decoder.More {
            start: at, at: at + 1, left: 3, scalar: b - 240, rev: rev,
            low: if b == 240 { 144 } else { 128 }, high: if b == 244 { 143 } else { 191 },
        }
    } else { invalid(at, at + 1) }
}

fn step(state: Decoder, byte: os.Byte) -> Decoder {
    let v = numeric.U8.to_int(byte);
    match state {
        Decoder.Ready { at: let at, rev: let rev } => begin(at, rev, v),
        Decoder.More { start: let start, at: let at, left: let n, low: let lo, high: let hi, scalar: let acc, rev: let rev } => {
            if v >= lo, v <= hi {
                let scalar = 64 * acc + v - 128;
                if n == 1 { emit(at, rev, scalar) } else {
                    Decoder.More { start: start, at: at + 1, left: n - 1, low: 128, high: 191, scalar: scalar, rev: rev }
                }
            } else { invalid(start, at) }
        },
        Decoder.Invalid { ... } => state,
    }
}

pub fn feed(state: Decoder, bytes: List[os.Byte]) -> Decoder {
    List.fold_left[os.Byte, Decoder](step, state, bytes)
}

pub fn chunks(state: Decoder, a: List[os.Byte], b: List[os.Byte]) -> (
    feed(state, List.append[os.Byte](a, b)) ~= feed(feed(state, a), b)
) { List.fold_left_append[os.Byte, Decoder](step, state, a, b) }

## Only end of input turns a pending scalar into a truncation error.
pub fn finish(state: Decoder) -> text.Result[text.Text] {
    match state {
        Decoder.Ready { rev: let rev, ... } => text.Result[text.Text].Ok { value: text.reverse[Int](rev) },
        Decoder.More { start: let start, at: let at, ... } =>
            text.fail[text.Text](text.Span { start: start, end: at }, "truncated UTF-8"),
        Decoder.Invalid { span: let span } => text.fail[text.Text](span, "invalid UTF-8"),
    }
}

pub fn decode(bytes: List[os.Byte]) -> text.Result[text.Text] {
    finish(feed(initial, bytes))
}
