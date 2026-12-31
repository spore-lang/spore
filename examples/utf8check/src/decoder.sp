import numeric;
import os;

type State {
    cases {
        Ready { pub field at: Int; }
        More {
            pub field start: Int;
            pub field end: Int;
            pub field left: Int;
            pub field low: Int;
            pub field high: Int;
        }
        Invalid { pub field at: Int; }
    }
}

# Only the first continuation byte can admit an overlong sequence,
# a surrogate, or a scalar above U+10FFFF.
fn begin(at: Int, b: Int) -> State {
    if b < 128 { State.Ready { at: at + 1 } } else if b < 194 { State.Invalid { at: at } } else if b < 224 {
        State.More { start: at, end: at + 2, left: 1, low: 128, high: 191 }
    } else if b < 240 {
        State.More {
            start: at, end: at + 3, left: 2,
            low: if b == 224 { 160 } else { 128 }, high: if b == 237 { 159 } else { 191 },
        }
    } else if b < 245 {
        State.More {
            start: at, end: at + 4, left: 3,
            low: if b == 240 { 144 } else { 128 }, high: if b == 244 { 143 } else { 191 },
        }
    } else { State.Invalid { at: at } }
}

fn advance(state: State, b: os.Byte) -> State {
    let v = numeric.U8.to_int(b);
    match state {
        State.Ready { at: let at } => begin(at, v),
        State.More { start: let start, end: let end, left: let n, low: let lo, high: let hi } =>
            if v >= lo, v <= hi {
                if n == 1 { State.Ready { at: end } } else {
                    State.More { start: start, end: end, left: n - 1, low: 128, high: 191 }
                }
            } else { State.Invalid { at: start } },
        State.Invalid { ... } => state,
    }
}

fn prepend[S: Type, A: Type](step: (S, A) -> S, b: A, rest: S -> S) -> (S -> S) {
    s => rest(step(s, b))
}

# Represent a chunk by its effect on the incoming decoder state.
fn scan[S: Type, A: Type](step: (S, A) -> S, xs: List[A]) -> (S -> S) {
    List.induct[A](_ => S -> S, s => s, (b, _, rest) => prepend[S, A](step, b, rest), xs)
}

fn append[A: Type](x: List[A], y: List[A]) -> List[A] {
    List.induct[A](_ => List[A], y, (b, _, rest) => List[A].Item { value: b, rest: rest }, x)
}

fn chunks[S: Type, A: Type](step: (S, A) -> S, s: S, x: List[A], y: List[A]) ->
    (scan[S, A](step, append[A](x, y))(s) ~= scan[S, A](step, y)(scan[S, A](step, x)(s))) {
        match x {
            List[A].Empty {} => refl(scan[S, A](step, y)(s)),
            List[A].Item { value: let b, rest: let tail } => chunks[S, A](step, step(s, b), tail, y),
        }
    }

pub type Result {
    cases {
        Valid;
        Invalid { pub field at: Int; }
        ReadError;
    }
}

fn finish(state: State) -> Result {
    match state {
        State.Ready { ... } => Result.Valid {},
        State.More { start: let at, ... } => Result.Invalid { at: at },
        State.Invalid { at: let at } => Result.Invalid { at: at },
    }
}

open static Read = () ~> HandleResult[List[os.Byte]];

fn check(read: Read, state: State) ~> Result {
    match read() {
        HandleResult.StaleHandle {} => Result.ReadError {},
        HandleResult.Ok { value: let bytes } => match bytes {
            List[os.Byte].Empty {} => finish(state),
            _ => {
                let next = scan[State, os.Byte](advance, bytes)(state);
                match next { State.Invalid { ... } => finish(next), _ => check(read, next) }
            },
        },
    }
}

pub fn inspect(read: Read) ~> Result { check(read, State.Ready { at: 0 }) }

fn test_truncated_sequence_points_to_the_lead_byte() -> Bool {
    let state = scan[State, os.Byte](advance, [65u8, 240u8, 144u8, 128u8])(State.Ready { at: 0 });
    match finish(state) { Result.Invalid { at: 1 } => true, _ => false }
}

fn test_surrogate_is_not_a_scalar() -> Bool {
    let state = scan[State, os.Byte](advance, [237u8, 160u8, 128u8])(State.Ready { at: 0 });
    match finish(state) { Result.Invalid { at: 0 } => true, _ => false }
}
