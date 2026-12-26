import text;

open static Chars = text.Text;

pub type StringToken {
    pub field value: Chars;
    pub field multi: Bool;
    pub field end: Int;
    pub field rest: Chars;
}

type Style {
    pub field start: Int;
    pub field quote: Int;
    pub field multi: Bool;
    pub field json: Bool;
}

open static Read = text.Result[StringToken];

fn error(start: Int, end: Int, reason: Str) -> Read {
    text.fail[StringToken](text.Span { start: start, end: end }, reason)
}

fn done(xs: Chars, end: Int, rev: Chars, multi: Bool) -> Read {
    text.Result[StringToken].Ok { value: StringToken { value: text.reverse[Int](rev), multi: multi, rest: xs, end: end } }
}

fn digit(c: Int) -> Int {
    if c >= 48, c <= 57 { c - 48 } else if c >= 65, c <= 70 { c - 55 } else if c >= 97, c <= 102 { c - 87 } else { -1 }
}

# Only JSON accepts UTF-16 surrogate pairs. The high surrogate is never emitted on its own.
fn hex(xs: Chars, start: Int, at: Int, style: Style, rev: Chars, left: Int, acc: Int, high: Int) -> Read {
    match xs {
        List.Empty {} => error(at, at, "incomplete Unicode escape"),
        List.Item { value: let c, rest: let tail } => {
            let d = digit(c);
            let n = 16 * acc + d;
            if d < 0 { error(at, at + text.width(c), "expected hexadecimal digit") } else if left > 1 {
                hex(tail, start, at + 1, style, rev, left - 1, n, high)
            } else if high != 0 {
                if n >= 56320, n < 57344 {
                    scan(tail, at + 1, style, text.push(65536 + (high - 55296) * 1024 + n - 56320, rev))
                } else { error(start, at + 1, "expected low surrogate") }
            } else if style.json, n >= 55296, n < 56320,
            List.Item { value: 92, rest: List.Item { value: 117, rest: let digits } } = tail {
                hex(digits, at + 1, at + 3, style, rev, 4, 0, n)
            } else if n >= 55296, n < 57344 { error(start, at + 1, "unpaired surrogate") }
            else if n > 1114111 { error(start, at + 1, "invalid Unicode scalar") }
            else { scan(tail, at + 1, style, text.push(n, rev)) }
        },
    }
}

fn simple(c: Int, json: Bool) -> Int {
    match c {
        34 => 34, 92 => 92, 98 => 8, 116 => 9, 110 => 10, 102 => 12, 114 => 13,
        47 => if json { 47 } else { -1 },
        _ => -1,
    }
}

fn continuation(xs: Chars, at: Int, style: Style, rev: Chars, newline: Bool) -> Read {
    match xs {
        List.Item { value: 32, rest: let tail } => continuation(tail, at + 1, style, rev, newline),
        List.Item { value: 9, rest: let tail } => continuation(tail, at + 1, style, rev, newline),
        List.Item { value: 10, rest: let tail } => continuation(tail, at + 1, style, rev, true),
        List.Item { value: 13, rest: List.Item { value: 10, rest: let tail } } => continuation(tail, at + 2, style, rev, true),
        _ => if newline { scan(xs, at, style, rev) } else { error(at, at, "expected line continuation") },
    }
}

fn escape(xs: Chars, at: Int, style: Style, rev: Chars) -> Read {
    match xs {
        List.Empty {} => error(at - 1, at, "incomplete escape"),
        List.Item { value: let c, rest: let tail } => {
            let scalar = simple(c, style.json);
            if scalar >= 0 { scan(tail, at + 1, style, text.push(scalar, rev)) }
            else if c == 117 { hex(tail, at - 1, at + 1, style, rev, 4, 0, 0) }
            else if Bool.False {} = style.json, c == 85 { hex(tail, at - 1, at + 1, style, rev, 8, 0, 0) }
            else if style.multi { continuation(xs, at, style, rev, false) }
            else { error(at - 1, at + text.width(c), "invalid escape") }
        },
    }
}

# Of three to five closing quotes, only the last three are the delimiter.
fn close(xs: Chars, at: Int, q: Int, rev: Chars) -> Read {
    match xs {
        List.Item { value: let a, rest: List.Item { value: let b, rest: let rest } } when (a == q, b == q) =>
            done(rest, at + 2, text.push(q, text.push(q, rev)), true),
        List.Item { value: let a, rest: let tail } when a == q => done(tail, at + 1, text.push(q, rev), true),
        _ => done(xs, at, rev, true),
    }
}

fn scan(xs: Chars, at: Int, style: Style, rev: Chars) -> Read {
    match xs {
        List.Empty {} => error(style.start, at, "unterminated string"),
        List.Item { value: let c, rest: let tail } => {
            if c == style.quote {
                match tail {
                    _ when (Bool.False {} = style.multi) => done(tail, at + 1, rev, false),
                    List.Item { value: let a, rest: List.Item { value: let b, rest: let after } } when (a == c, b == c) =>
                        close(after, at + 3, c, rev),
                    _ => scan(tail, at + 1, style, text.push(c, rev)),
                }
            } else if c == 92, style.quote == 34 { escape(tail, at + 1, style, rev) }
            else if c == 13, style.multi, List.Item { value: 10, rest: let more } = tail {
                scan(more, at + 2, style, text.push(10, rev))
            } else if c == 10, style.multi { scan(tail, at + 1, style, text.push(10, rev)) }
            else if c == 9, Bool.False {} = style.json { scan(tail, at + 1, style, text.push(c, rev)) }
            else if c < 32 { error(at, at + 1, "control character in string") }
            else if c == 127, Bool.False {} = style.json { error(at, at + 1, "control character in string") }
            else { scan(tail, at + text.width(c), style, text.push(c, rev)) }
        },
    }
}

pub fn read(q: Int, tail: Chars, at: Int, json: Bool) -> Read {
    match tail {
        List.Item { value: let a, rest: List.Item { value: let b, rest: let body } }
            when (Bool.False {} = json, a == q, b == q) => {
            let style = Style { start: at, quote: q, multi: true, json: false };
            match body {
                List.Item { value: 10, rest: let xs } => scan(xs, at + 4, style, []),
                List.Item { value: 13, rest: List.Item { value: 10, rest: let xs } } => scan(xs, at + 5, style, []),
                _ => scan(body, at + 3, style, []),
            }
        },
        _ => scan(tail, at + 1, Style { start: at, quote: q, multi: false, json: json }, []),
    }
}
