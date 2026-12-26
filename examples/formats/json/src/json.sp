import lex;
import ordered;
import text;
import value;

open static Chars = text.Text;
static Field = ordered.Entry[Chars];

## Reject duplicate decoded keys and extra top-level values.
pub fn parse(input: Chars) -> text.Result[value.Value] { read(input, value.Syntax.Json {}) }

## Keep repeated names as separate members when round-tripping arbitrary JSON.
pub fn parse_pairs(input: Chars) -> text.Result[value.Value] { read(input, value.Syntax.JsonPairs {}) }

fn read(input: Chars, syntax: value.Syntax) -> text.Result[value.Value] {
    match lex.tokens(input, true) {
        text.Result.Err { error: let e } => text.err[value.Value](e),
        text.Result.Ok { value: let tokens } => match tokens {
            List.Item { value: let t, rest: List.Empty {} } => value.parse(t, syntax),
            List.Item { rest: List.Item { value: let t, ... }, ... } => text.fail[value.Value](t.span, "trailing input"),
            List.Empty {} => {
                let end = List.length[Int](input);
                text.fail[value.Value](text.Span { start: end, end: end }, "expected JSON value")
            },
        },
    }
}

fn hex(d: Int) -> Int { if d < 10 { 48 + d } else { 87 + d } }

fn escape(c: Int, tail: Chars) -> Chars {
    let code = match c { 34 => 34, 92 => 92, 8 => 98, 9 => 116, 10 => 110, 12 => 102, 13 => 114, _ => 0 };
    if code != 0 { text.push(92, text.push(code, tail)) }
    else if c < 32 { List.append[Int]([92, 117, 48, 48, hex(c / 16), hex(c % 16)], tail) }
    else { text.push(c, tail) }
}

fn quote(s: Chars, tail: Chars) -> Chars {
    text.push(34, List.fold_right[Int, Chars](escape, text.push(34, tail), s))
}

fn comma[A: Type](more: List[A], tail: Chars) -> Chars {
    match more { List.Empty {} => tail, _ => text.push(44, tail) }
}

fn elements(xs: List[value.Value], sort: Bool, tail: Chars) -> Chars {
    match xs {
        List.Empty {} => tail,
        List.Item { value: let x, rest: let more } => write(x, sort, comma[value.Value](more, elements(more, sort, tail))),
    }
}

# Serialize children while they are still structural subtrees. Reordering the
# resulting fragments cannot change which nested objects also get sorted.
fn fields(xs: value.Members, sort: Bool) -> List[Field] {
    match xs {
        List.Empty {} => [],
        List.Item { value: ordered.Entry[value.Value] { key: let k, value: let v }, rest: let more } => List[Field].Item {
            value: ordered.Entry[Chars] { key: k, value: write(v, sort, []) }, rest: fields(more, sort),
        },
    }
}

fn write(v: value.Value, sort: Bool, tail: Chars) -> Chars {
    match v {
        value.Value.Null {} => List.append[Int](Str.scalars("null"), tail),
        value.Value.Flag { value: let b } => List.append[Int](Str.scalars(if b { "true" } else { "false" }), tail),
        value.Value.Number { value: let n } => List.append[Int](n.render(), tail),
        value.Value.String { value: let s } => quote(s, tail),
        value.Value.Array { items: let xs } => text.push(91, elements(xs, sort, text.push(93, tail))),
        value.Value.Object { members: let xs } => {
            let entries = fields(xs, sort);
            let items = if sort { ordered.sorted[Chars](entries) } else { entries };
            text.push(123, List.induct[Field](_ => Chars, text.push(125, tail), (item, rest, after) =>
                quote(item.key, text.push(58, List.append[Int](item.value, comma[Field](rest, after)))), items))
        },
    }
}

## Compact JSON in source order. Non-ASCII text stays unescaped.
pub fn render(v: value.Value) -> Chars { write(v, false, []) }

## Sort object keys by Unicode scalar; retain array order and decimal spellings.
pub fn sorted(v: value.Value) -> Chars { write(v, true, []) }
