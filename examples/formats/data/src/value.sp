import lex;
import number;
import ordered;
import text;

pub type Value {
    cases {
        case Null;
        case Flag { pub field value: Bool; }
        case Number { pub field value: number.Number; }
        case String { pub field value: text.Text; }
        case Array { pub field items: List[Value]; }
        case Object { pub field members: List[ordered.Entry[Value]]; }
    }
}

pub type Syntax {
    cases { case Toml; case Json; case JsonPairs; }
    pub method json() -> Bool { match self { Syntax.Toml {} => false, _ => true } }
}

pub static Members = List[ordered.Entry[Value]];
static Parsed = text.Result[Value];

pub fn key(token: lex.Token, json: Bool) -> text.Result[text.Text] {
    match token.kind {
        lex.Kind.String { value: let s, multi: Bool.False {} } => text.ok[text.Text](s),
        lex.Kind.Word { raw: let s } => if Bool.False {} = json, List.every[Int](s, lex.bare) {
            text.ok[text.Text](s)
        } else { text.fail[text.Text](token.span, "invalid key") },
        _ => text.fail[text.Text](token.span, "expected key"),
    }
}

fn literal(raw: text.Text, span: text.Span, json: Bool) -> Parsed {
    if text.compare(raw, Str.scalars("true")) == 0 { text.ok[Value](Value.Flag { value: true }) }
    else if text.compare(raw, Str.scalars("false")) == 0 { text.ok[Value](Value.Flag { value: false }) }
    else if json, text.compare(raw, Str.scalars("null")) == 0 { text.ok[Value](Value.Null {}) }
    else {
        match number.parse(raw, span, json) {
            text.Result.Ok { value: let n } => text.ok[Value](Value.Number { value: n }),
            text.Result.Err { error: let e } => text.err[Value](e),
        }
    }
}

fn array(xs: lex.Tokens, rev: List[Value], syntax: Syntax, need_comma: Bool) -> Parsed {
    match xs {
        List.Empty {} => text.ok[Value](Value.Array { items: text.reverse[Value](rev) }),
        List.Item { value: let t, rest: let tail } => {
            if lex.mark(t, 10) { array(tail, rev, syntax, need_comma) }
            else if need_comma {
                if lex.mark(t, 44) {
                    if syntax.json(), List.Empty {} = tail { text.fail[Value](t.span, "trailing comma") }
                    else { array(tail, rev, syntax, false) }
                } else { text.fail[Value](t.span, "expected comma") }
            } else {
                match parse(t, syntax) {
                    text.Result.Err { error: let e } => text.err[Value](e),
                    text.Result.Ok { value: let v } => array(tail, List[Value].Item { value: v, rest: rev }, syntax, true),
                }
            }
        },
    }
}

fn duplicate(syntax: Syntax, entries: Members, name: text.Text) -> Bool {
    if Syntax.JsonPairs {} = syntax { false }
    else if ordered.Lookup.Found { ... } = ordered.get[Value](entries, name) { true } else { false }
}

fn object(xs: lex.Tokens, rev: Members, syntax: Syntax) -> Parsed {
    match xs {
        List.Empty {} => text.ok[Value](Value.Object { members: [] }),
        List.Item { value: let k, rest: let tail } => match key(k, syntax.json()) {
            text.Result.Err { error: let e } => text.err[Value](e),
            text.Result.Ok { value: let name } => {
                if duplicate(syntax, rev, name) {
                    text.fail[Value](k.span, "duplicate key")
                } else if List.Item { value: let sep, rest: List.Item { value: let token, rest: let more } } = tail,
                lex.mark(sep, if syntax.json() { 58 } else { 61 }) {
                    match parse(token, syntax) {
                        text.Result.Err { error: let e } => text.err[Value](e),
                        text.Result.Ok { value: let v } => {
                            let item = ordered.Entry[Value] { key: name, value: v };
                            let entries = List[ordered.Entry[Value]].Item { value: item, rest: rev };
                            match more {
                                List.Empty {} => text.ok[Value](Value.Object { members: text.reverse[ordered.Entry[Value]](entries) }),
                                List.Item { value: let comma, rest: let rest } => {
                                    if lex.mark(comma, 44), List.Item { ... } = rest { object(rest, entries, syntax) }
                                    else { text.fail[Value](comma.span, "expected comma and key") }
                                },
                            }
                        },
                    }
                } else { text.fail[Value](k.span, "expected key and value") }
            },
        },
    }
}

## One complete JSON value or TOML inline value. Delimiter groups are structural subtrees.
pub fn parse(token: lex.Token, syntax: Syntax) -> Parsed {
    match token {
        lex.Token { kind: lex.Kind.String { value: let s, ... }, ... } => text.ok[Value](Value.String { value: s }),
        lex.Token { kind: lex.Kind.Word { raw: let raw }, ... } => literal(raw, token.span, syntax.json()),
        lex.Token { kind: lex.Kind.Group { open: 91, items: let xs }, ... } => array(xs, [], syntax, false),
        lex.Token { kind: lex.Kind.Group { open: 123, items: let xs }, ... } => object(xs, [], syntax),
        _ => text.fail[Value](token.span, "expected value"),
    }
}
