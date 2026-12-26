import quoted;
import text;

pub type Token {
    pub field span: text.Span;
    pub field kind: Kind;
}

pub open static Tokens = List[Token];

pub type Kind {
    cases {
        Word { pub field raw: text.Text; }
        String { pub field value: text.Text; pub field multi: Bool; }
        Mark { pub field code: Int; }
        Group { pub field open: Int; pub field items: Tokens; }
    }
}

pub fn mark(t: Token, c: Int) -> Bool {
    match t.kind { Kind.Mark { code: let n } => n == c, _ => false }
}

fn push(rev: Tokens, start: Int, end: Int, kind: Kind) -> Tokens {
    List[Token].Item { value: Token { span: text.Span { start: start, end: end }, kind: kind }, rest: rev }
}

type Frame {
    cases {
        Root;
        Nested {
            pub field open: Int;
            pub field depth: Int;
            pub field at: Int;
            pub field rev: Tokens;
            pub field parent: Frame;
        }
    }
}

pub fn bare(c: Int) -> Bool {
    if c >= 48, c <= 57 { true } else if c >= 65, c <= 90 { true } else if c >= 97, c <= 122 { true }
    else if c == 45 { true } else { c == 95 }
}

fn word(c: Int, json: Bool) -> Bool {
    if bare(c) { true } else if c == 43 { true } else if json { c == 46 } else { false }
}

type Run {
    pub field raw: text.Text;
    pub field rest: text.Text;
    pub field end: Int;
}

fn read_word(xs: text.Text, at: Int, json: Bool, rev: text.Text) -> Run {
    match xs {
        List.Item { value: let c, rest: let tail } when word(c, json) =>
            read_word(tail, at + 1, json, text.push(c, rev)),
        _ => Run { raw: text.reverse[Int](rev), rest: xs, end: at },
    }
}

fn printable(c: Int) -> Bool { if c == 9 { true } else if c == 127 { false } else { c >= 32 } }

fn comment(xs: text.Text, at: Int) -> Run {
    match xs {
        List.Item { value: let c, rest: let tail } when printable(c) => comment(tail, at + text.width(c)),
        _ => Run { raw: [], rest: xs, end: at },
    }
}

fn newline(rev: Tokens, at: Int, end: Int, json: Bool) -> Tokens {
    if json { rev } else { push(rev, at, end, Kind.Mark { code: 10 }) }
}

fn either(c: Int, a: Int, b: Int) -> Bool { if c == a { true } else { c == b } }

fn quote(c: Int, json: Bool) -> Bool { if json { c == 34 } else { either(c, 34, 39) } }

fn symbol(c: Int) -> Bool {
    match c { 44 => true, 46 => true, 58 => true, 61 => true, _ => false }
}

fn fail(at: Int, end: Int, why: Str) -> text.Result[Tokens] {
    text.fail[Tokens](text.Span { start: at, end: end }, why)
}

# A token, space or comment consumes at least one scalar. The original spine
# bounds recursion even when a string scanner returns a computed suffix.
fn scan(bound: text.Text, xs: text.Text, at: Int, json: Bool, frame: Frame, rev: Tokens) -> text.Result[Tokens] {
    match xs {
        List.Empty {} => match frame {
            Frame.Root {} => text.ok[Tokens](text.reverse[Token](rev)),
            Frame.Nested { at: let start, ... } => fail(start, at, "unclosed delimiter"),
        },
        List.Item { value: let c, rest: let tail } => match bound {
            List.Empty {} => fail(at, at, "no input progress"),
            List.Item { rest: let next, ... } => {
                let end = at + 1;
                if c == 32 { scan(next, tail, end, json, frame, rev) }
                else if c == 9 { scan(next, tail, end, json, frame, rev) }
                else if c == 10 { scan(next, tail, end, json, frame, newline(rev, at, end, json)) }
                else if c == 13, json { scan(next, tail, end, json, frame, rev) }
                else if c == 13, List.Item { value: 10, rest: let rest } = tail {
                    scan(next, rest, at + 2, json, frame, newline(rev, at, at + 2, json))
                } else if c == 35, Bool.False {} = json {
                    let skip = comment(tail, end);
                    scan(next, skip.rest, skip.end, json, frame, rev)
                } else if word(c, json) {
                    let token = read_word(tail, end, json, [c]);
                    scan(next, token.rest, token.end, json, frame, push(rev, at, token.end, Kind.Word { raw: token.raw }))
                } else if quote(c, json) {
                    match quoted.read(c, tail, at, json) {
                        text.Result.Err { error: let e } => text.err[Tokens](e),
                        text.Result.Ok { value: let s } => scan(next, s.rest, s.end, json, frame,
                            push(rev, at, s.end, Kind.String { value: s.value, multi: s.multi })),
                    }
                } else if either(c, 91, 123) {
                    let depth = match frame { Frame.Root {} => 1, Frame.Nested { depth: let n, ... } => n + 1 };
                    if depth > 128 { fail(at, end, "nesting limit exceeded") } else {
                        scan(next, tail, end, json, Frame.Nested { open: c, depth: depth, at: at, rev: rev, parent: frame }, [])
                    }
                } else if either(c, 93, 125) {
                    match frame {
                        Frame.Nested { open: let open, at: let start, rev: let before, parent: let outer, ... } when open + 2 == c => {
                            let group = Kind.Group { open: open, items: text.reverse[Token](rev) };
                            scan(next, tail, end, json, outer, push(before, start, end, group))
                        },
                        _ => fail(at, end, "unmatched delimiter"),
                    }
                } else if symbol(c) {
                    scan(next, tail, end, json, frame, push(rev, at, end, Kind.Mark { code: c }))
                } else { fail(at, at + text.width(c), "unexpected character") }
            },
        },
    }
}

pub fn tokens(xs: text.Text, json: Bool) -> text.Result[Tokens] {
    scan(xs, xs, 0, json, Frame.Root {}, [])
}
