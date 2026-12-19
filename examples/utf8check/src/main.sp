import os;

type State {
    cases {
        case Ready { pub field at: Int; }
        case More {
            pub field start: Int;
            pub field end: Int;
            pub field left: Int;
            pub field low: Int;
            pub field high: Int;
        }
        case Invalid { pub field at: Int; }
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
    match state {
        State.Ready { at: let at } => begin(at, b.value),
        State.More { start: let start, end: let end, left: let n, low: let lo, high: let hi } =>
            if b.value >= lo, b.value <= hi {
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
    List.inductor[A](_ => S -> S, s => s, (b, _, rest) => prepend[S, A](step, b, rest), xs)
}

fn append[A: Type](x: List[A], y: List[A]) -> List[A] {
    List.inductor[A](_ => List[A], y, (b, _, rest) => List[A].Item { value: b, rest: rest }, x)
}

fn chunks[S: Type, A: Type](step: (S, A) -> S, s: S, x: List[A], y: List[A]) ->
    (scan[S, A](step, append[A](x, y))(s) ~= scan[S, A](step, y)(scan[S, A](step, x)(s))) {
        match x {
            List[A].Empty {} => refl(scan[S, A](step, y)(s)),
            List[A].Item { value: let b, rest: let tail } => chunks[S, A](step, step(s, b), tail, y),
        }
    }

fn check(read: () ~> List[os.Byte], state: State) ~> Int {
    let bytes = read();
    match bytes {
        List[os.Byte].Empty {} => match state {
            State.Ready { ... } => -1,
            State.More { start: let at, ... } => at,
            State.Invalid { at: let at } => at,
        },
        _ => {
            let next = scan[State, os.Byte](advance, bytes)(state);
            match next { State.Invalid { at: let at } => at, _ => check(read, next) }
        },
    }
}

fn main(read: () ~> List[os.Byte]) ~> Int { check(read, State.Ready { at: 0 }) }
