## Unicode scalar sequences, not grapheme clusters or encoded bytes.
pub open static Text = List[Int];

## A zero-based, half-open byte range in the original UTF-8 input.
pub type Span {
    pub field start: Int;
    pub field end: Int;
}

pub type Error {
    pub field span: Span;
    pub field reason: Str;
}

pub type Result[A: Type] {
    cases {
        Ok { pub field value: A; }
        Err { pub field error: Error; }
    }
}

pub fn ok[A: Type](value: A) -> Result[A] { Result[A].Ok { value: value } }

pub fn err[A: Type](error: Error) -> Result[A] { Result[A].Err { error: error } }

pub fn fail[A: Type](span: Span, reason: Str) -> Result[A] {
    Result[A].Err { error: Error { span: span, reason: reason } }
}

## Byte width of a decoded scalar, before any escape processing.
pub fn width(c: Int) -> Int {
    if c < 128 { 1 } else if c < 2048 { 2 } else if c < 65536 { 3 } else { 4 }
}

pub fn push(c: Int, tail: Text) -> Text { List[Int].Item { value: c, rest: tail } }

pub fn of_str(s: Str) -> Text { List.map[Scalar, Int](Scalar.to_int, Str.scalars(s)) }

pub fn reverse[A: Type](xs: List[A]) -> List[A] {
    List.fold_left[A, List[A]]((tail, x) => List[A].Item { value: x, rest: tail }, [], xs)
}

## Lexicographic scalar order, without locale folding or normalization.
pub fn compare(xs: Text, ys: Text) -> Int {
    match xs {
        List.Empty {} => match ys { List.Empty {} => 0, _ => -1 },
        List.Item { value: let x, rest: let a } => match ys {
            List.Empty {} => 1,
            List.Item { value: let y, rest: let b } => if x == y { compare(a, b) } else { x - y },
        },
    }
}
