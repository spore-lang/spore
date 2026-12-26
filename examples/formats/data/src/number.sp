import text;

## Integers use canonical decimal digits. Fractions and exponents retain their exact JSON spelling.
pub type Number {
    cases {
        Integer { pub field value: Int; field spelling: text.Text; }
        Decimal { field spelling: text.Text; }
    }

    pub method render() -> text.Text {
        match self {
            Number.Integer { spelling: let s, ... } => s,
            Number.Decimal { spelling: let s } => s,
        }
    }
}

fn digit(c: Int) -> Bool { if c >= 48 { c <= 57 } else { false } }

fn digits(xs: text.Text) -> text.Text {
    match xs {
        List.Item { value: let x, rest: let tail } when digit(x) => digits(tail),
        _ => xs,
    }
}

fn unsigned(xs: text.Text) -> text.Text {
    match xs {
        List.Item { value: 43, rest: let tail } => tail,
        List.Item { value: 45, rest: let tail } => tail,
        _ => xs,
    }
}

fn exponent(xs: text.Text) -> Bool {
    match xs {
        List.Empty {} => true,
        List.Item { value: let e, rest: let tail } => {
            let exp = unsigned(tail);
            if e != 69, e != 101 { false } else if List.Empty {} = exp { false } else { List.every[Int](exp, digit) }
        },
    }
}

fn suffix(xs: text.Text) -> Bool {
    match xs {
        List.Item { value: 46, rest: let tail } => match tail {
            List.Item { value: let x, rest: let rest } when digit(x) => exponent(digits(rest)),
            _ => false,
        },
        _ => exponent(xs),
    }
}

fn parse_digits(xs: text.Text, rev: text.Text, negative: Bool, span: text.Span) -> text.Result[Number] {
    match xs {
        List.Empty {} => {
            let plain = text.reverse[Int](rev);
            let n = List.fold_left[Int, Int]((acc, d) => acc * 10 + d - 48, 0, plain);
            text.ok[Number](Number.Integer {
                value: if negative { -n } else { n },
                spelling: if negative, n != 0 { text.push(45, plain) } else { plain },
            })
        },
        List.Item { value: let c, rest: let tail } when digit(c) =>
            parse_digits(tail, text.push(c, rev), negative, span),
        List.Item { value: 95, rest: List.Item { value: let x, rest: let rest } } when digit(x) =>
            parse_digits(rest, text.push(x, rev), negative, span),
        _ => text.fail[Number](span, "unsupported TOML value or invalid integer"),
    }
}

pub fn parse(raw: text.Text, span: text.Span, json: Bool) -> text.Result[Number] {
    let xs = unsigned(raw);
    let negative = match raw { List.Item { value: 45, ... } => true, _ => false };
    match xs {
        _ when (json, List.Item { value: 43, ... } = raw) => text.fail[Number](span, "unexpected plus sign"),
        List.Item { value: 48, rest: List.Item { value: let c, ... } } when digit(c) =>
            text.fail[Number](span, "leading zero"),
        List.Item { value: let first, rest: let tail } when digit(first) => {
            let rest = digits(tail);
            if json, List.Item { ... } = rest {
                if suffix(rest) { text.ok[Number](Number.Decimal { spelling: raw }) }
                else { text.fail[Number](span, "invalid JSON number") }
            } else if first == 48, List.Item { ... } = tail { text.fail[Number](span, "invalid zero") }
            else { parse_digits(tail, [first], negative, span) }
        },
        _ => text.fail[Number](span, "unsupported literal"),
    }
}
