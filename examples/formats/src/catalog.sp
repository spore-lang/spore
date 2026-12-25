import json;
import ordered;
import text;
import toml;
import value;

static Names = List[ordered.Entry[Unit]];
static Values = List[value.Value];
static schema = text.Span { start: 0, end: 0 };

fn field_named(v: value.Value, name: Str) -> ordered.Lookup[value.Value] {
    match v {
        value.Value.Object { members: let fields } => ordered.get[value.Value](fields, Str.scalars(name)),
        _ => ordered.Lookup[value.Value].Missing {},
    }
}

fn collect(rows: Values, rev: Names) -> text.Result[Names] {
    match rows {
        List.Empty {} => text.ok[Names](rev),
        List.Item { value: let row, rest: let tail } => match (field_named(row, "kind"), field_named(row, "name")) {
            (ordered.Lookup.Found { value: value.Value.String { value: let kind } },
                ordered.Lookup.Found { value: value.Value.String { value: let name } })
                when (List.Item { ... } = kind, List.Item { ... } = name, List.every[Int](kind, c => c != 58)) => {
                let id = List.append[Int](kind, text.push(58, name));
                let item = ordered.Entry[Unit] { key: id, value: () };
                collect(tail, List[ordered.Entry[Unit]].Item { value: item, rest: rev })
            },
            _ => text.fail[Names](schema, "expected translation kind and name"),
        },
    }
}

fn resources(files: List[Str], lang: text.Text, rev: Names) -> text.Result[Names] {
    match files {
        List.Empty {} => text.ok[Names](ordered.sorted[Unit](rev)),
        List.Item { value: let source, rest: let tail } => match toml.parse(Str.scalars(source)) {
            text.Result.Err { error: let e } => text.err[Names](e),
            text.Result.Ok { value: let catalogue } => match field_named(catalogue, "language") {
                ordered.Lookup.Found { value: value.Value.String { value: let language } }
                    when (text.compare(lang, language) == 0,
                        ordered.Lookup.Found { value: value.Value.Array { items: let entries } } = field_named(catalogue, "entry")) =>
                    match collect(entries, rev) {
                        text.Result.Err { error: let e } => text.err[Names](e),
                        text.Result.Ok { value: let next } => resources(tail, lang, next),
                    },
                _ => text.fail[Names](schema, "expected a translation file for the report language"),
            },
        },
    }
}

fn group(name: Str, items: Values) -> ordered.Entry[value.Value] {
    ordered.Entry[value.Value] { key: Str.scalars(name), value: value.Value.Array { items: text.reverse[value.Value](items) } }
}

fn add(key: text.Text, items: Values) -> Values {
    List[value.Value].Item { value: value.Value.String { value: key }, rest: items }
}

# Keep repeated keys until the merge; converting to a map first would erase duplicates.
fn compare(want: value.Members, have: Names, missing: Values, extra: Values, duplicates: Values) -> value.Value {
    match have {
        List.Item { value: let item, rest: let tail } => match tail {
            List.Item { value: let next, ... } when text.compare(item.key, next.key) == 0 =>
                compare(want, tail, missing, extra, add(item.key, duplicates)),
            _ => match want {
                List.Empty {} => compare(want, tail, missing, add(item.key, extra), duplicates),
                List.Item { value: let first, rest: let rest } => {
                    let order = text.compare(first.key, item.key);
                    if order < 0 { compare(rest, have, add(first.key, missing), extra, duplicates) }
                    else if order > 0 { compare(want, tail, missing, add(item.key, extra), duplicates) }
                    else { compare(rest, tail, missing, extra, duplicates) }
                },
            },
        },
        List.Empty {} => value.Value.Object { members: [
            group("missing", List.fold_left[ordered.Entry[value.Value], Values]((acc, x) => add(x.key, acc), missing, want)),
            group("orphaned", extra), group("duplicates", duplicates),
        ] },
    }
}

fn expected(entries: value.Members) -> value.Members {
    List.fold_right[ordered.Entry[value.Value], value.Members]((item, tail) => {
        match item.value {
            value.Value.String { value: let status } when text.compare(status, Str.scalars("orphaned")) == 0 => tail,
            _ => List[ordered.Entry[value.Value]].Item { value: item, rest: tail },
        }
    }, [], entries)
}

## Check identities against a single-language spore doc report, not translation freshness.
pub fn audit(input: text.Text, files: List[Str]) -> text.Result[value.Value] {
    match json.parse(input) {
        text.Result.Err { error: let e } => text.err[value.Value](e),
        text.Result.Ok { value: value.Value.Object { members: List.Item { value: let locale, rest: List.Empty {} } } } =>
            match field_named(locale.value, "entries") {
                ordered.Lookup.Found { value: value.Value.Object { members: let entries } }
                    when List.every[ordered.Entry[value.Value]](entries, x => match x.value { value.Value.String { ... } => true, _ => false }) =>
                    match resources(files, locale.key, []) {
                        text.Result.Err { error: let e } => text.err[value.Value](e),
                        text.Result.Ok { value: let names } => text.ok[value.Value](compare(ordered.sorted[value.Value](expected(entries)), names, [], [], [])),
                    },
                _ => text.fail[value.Value](schema, "expected one language and its entries"),
            },
        _ => text.fail[value.Value](schema, "expected one language and its entries"),
    }
}
