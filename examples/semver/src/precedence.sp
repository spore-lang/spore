static Word = List[Int];
static Words = List[Word];

type Parts {
    pub field first: Word;
    pub field more: Words;
}

# Only the first '-' introduces pre-release data. Subsequent hyphens belong
# to an identifier. Splitting on '.' must preserve empty identifiers.
fn split(xs: Word, separator: Int) -> Parts {
    match xs {
        List[Int].Empty {} => Parts { first: [], more: [] },
        List[Int].Item { value: let c, rest: let tail } => {
            if c == separator, separator != 46 { Parts { first: [], more: [tail] } } else {
                let parts = split(tail, separator);
                if c == separator {
                    Parts { first: [], more: List[Word].Item { value: parts.first, rest: parts.more } }
                } else {
                    Parts { first: List[Int].Item { value: c, rest: parts.first }, more: parts.more }
                }
            }
        },
    }
}

fn identifiers(xs: Word) -> Words {
    let parts = split(xs, 46);
    List[Word].Item { value: parts.first, rest: parts.more }
}

fn suffix(xs: Words) -> Words {
    match xs {
        List[Word].Empty {} => [],
        List[Word].Item { value: let text, ... } => identifiers(text),
    }
}

fn digit(c: Int) -> Bool { if c >= 48, c <= 57 { true } else { false } }
fn allowed(c: Int) -> Bool {
    if c >= 65, c <= 90 { true } else if c >= 97, c <= 122 { true } else if c == 45 { true } else { digit(c) }
}

fn every(xs: Word, test: Int -> Bool) -> Bool {
    match xs {
        List[Int].Empty {} => true,
        List[Int].Item { value: let c, rest: let tail } => if test(c) { every(tail, test) } else { false },
    }
}

fn leading_zero(xs: Word) -> Bool {
    match xs {
        List[Int].Item { value: 48, rest: List[Int].Item { ... } } => true,
        _ => false,
    }
}

fn number(xs: Word) -> Bool {
    if leading_zero(xs) { false } else { every(xs, digit) }
}

fn prerelease(xs: Word) -> Bool {
    if every(xs, digit) { number(xs) } else { every(xs, allowed) }
}

fn valid(xs: Words, accept: Word -> Bool) -> Bool {
    match xs {
        List[Word].Empty {} => true,
        List[Word].Item { value: List[Int].Empty {}, ... } => false,
        List[Word].Item { value: let word, rest: let tail } => if accept(word) { valid(tail, accept) } else { false },
    }
}

fn canonical(core: Words, pre: Words, build: Words) -> Bool {
    if List[Word].Item { rest: List[Word].Item { rest: List[Word].Item { rest: List[Word].Empty {}, ... }, ... }, ... } = core,
    valid(core, number), valid(pre, prerelease), valid(build, word => every(word, allowed)) { true } else { false }
}

# Build metadata is checked but never enters the precedence key.
pub type Version {
    pub field core: Words;
    pub field pre: Words;
    pub field build: Words;
    pub erased field checked: when (canonical(core, pre, build));
}
pub type Parsed {
    cases {
        Invalid;
        Valid { pub field version: Version; }
    }
}

pub fn parse(text: Str) -> Parsed {
    let parts = split(List.map[Scalar, Int](Scalar.to_int, Str.scalars(text)), 43);
    let release = split(parts.first, 45);
    let core = identifiers(release.first);
    let pre = suffix(release.more);
    let build = suffix(parts.more);
    if h: canonical(core, pre, build) {
        Parsed.Valid { version: Version { core: core, pre: pre, build: build, checked: h } }
    } else { Parsed.Invalid {} }
}

fn join(words: Words, tail: Word) -> Word {
    List.induct[Word](_ => Word, tail, (word, rest, suffix) => {
        let after = match rest {
            List[Word].Empty {} => suffix,
            _ => List[Int].Item { value: 46, rest: suffix },
        };
        List.induct[Int](_ => Word, after, (c, _, xs) => List[Int].Item { value: c, rest: xs }, word)
    }, words)
}

fn tagged(tag: Int, words: Words, tail: Word) -> Word {
    match words {
        List[Word].Empty {} => tail,
        _ => List[Int].Item { value: tag, rest: join(words, tail) },
    }
}

pub fn render(v: Version) -> List[Int] {
    join(v.core, tagged(45, v.pre, tagged(43, v.build, [])))
}

fn lex[A: Type](x: List[A], y: List[A], cmp: (A, A) -> Int) -> Int {
    match x {
        List[A].Empty {} => match y { List[A].Empty {} => 0, _ => -1 },
        List[A].Item { value: let a, rest: let xs } => match y {
            List[A].Empty {} => 1,
            List[A].Item { value: let b, rest: let ys } => {
                let order = cmp(a, b);
                if order == 0 { lex[A](xs, ys, cmp) } else { order }
            },
        },
    }
}

fn scalar(a: Int, b: Int) -> Int { if a < b { -1 } else if a > b { 1 } else { 0 } }

fn length(xs: Word) -> Int { List.induct[Int](_ => Int, 0, (_, _, n) => n + 1, xs) }

# Canonical decimal strings can be ordered without a machine integer bound.
fn identifier(x: Word, y: Word) -> Int {
    if every(x, digit) {
        if every(y, digit) {
            let a = length(x);
            let b = length(y);
            if a == b { lex[Int](x, y, scalar) } else { scalar(a, b) }
        } else { -1 }
    } else if every(y, digit) { 1 } else { lex[Int](x, y, scalar) }
}

pub fn compare(x: Version, y: Version) -> Int {
    let order = lex[Word](x.core, y.core, identifier);
    if order == 0 {
        match (x.pre, y.pre) {
            (List[Word].Empty {}, List[Word].Item { ... }) => 1,
            (List[Word].Item { ... }, List[Word].Empty {}) => -1,
            _ => lex[Word](x.pre, y.pre, identifier),
        }
    } else { order }
}
