import lex;
import ordered;
import text;
import value;

# Only an implicit parent created by [a.b] can later receive its own [a].
type Origin { cases { Implicit; Header; Dotted; } }

type Node {
    cases {
        Fixed { pub field item: value.Value; }
        Table { pub field origin: Origin; pub field fields: Entries; }
        Rows { pub field current: Entries; pub field earlier: List[value.Value]; }
    }
}

static Entries = List[ordered.Entry[Node]];
type Key { pub field name: text.Text; pub field span: text.Span; pub field dotted: Bool; }
static Keys = List[Key];
type Document { pub field root: Entries; pub field scope: Keys; }
type Action { cases { Assign { pub field item: value.Value; } Table; Row; } }

fn freeze(xs: Entries) -> value.Value { value.Value.Object { members: members(xs) } }

fn members(xs: Entries) -> value.Members {
    match xs {
        List.Empty {} => [],
        List.Item { value: ordered.Entry[Node] { key: let name, value: let node }, rest: let tail } => {
            let v = match node {
                Node.Fixed { item: let item } => item,
                Node.Table { fields: let fields, ... } => freeze(fields),
                Node.Rows { current: let row, earlier: let earlier } => value.Value.Array {
                    items: text.reverse[value.Value](List[value.Value].Item { value: freeze(row), rest: earlier }),
                },
            };
            List[ordered.Entry[value.Value]].Item {
                value: ordered.Entry[value.Value] { key: name, value: v }, rest: members(tail),
            }
        },
    }
}

fn define(old: ordered.Lookup[Node], span: text.Span, op: Action) -> text.Result[Node] {
    match old {
        ordered.Lookup.Missing {} => text.ok[Node](match op {
            Action.Assign { item: let v } => Node.Fixed { item: v },
            Action.Table {} => Node.Table { origin: Origin.Header {}, fields: [] },
            Action.Row {} => Node.Rows { current: [], earlier: [] },
        }),
        ordered.Lookup.Found { value: let node } => match (node, op) {
            (Node.Table { origin: Origin.Implicit {}, fields: let fields }, Action.Table {}) =>
                text.ok[Node](Node.Table { origin: Origin.Header {}, fields: fields }),
            (Node.Rows { current: let row, earlier: let earlier }, Action.Row {}) => text.ok[Node](Node.Rows {
                current: [], earlier: List[value.Value].Item { value: freeze(row), rest: earlier },
            }),
            _ => text.fail[Node](span, "duplicate key or conflicting table"),
        },
    }
}

fn put(fields: Entries, path: Keys, op: Action) -> text.Result[Entries] {
    match path {
        List.Empty {} => text.fail[Entries](text.Span { start: 0, end: 0 }, "empty key path"),
        List.Item { value: let k, rest: let tail } => {
            let old = ordered.get[Node](fields, k.name);
            let child = match tail {
                List.Empty {} => define(old, k.span, op),
                _ => descend(old, k, tail, op),
            };
            match child {
                text.Result.Err { error: let e } => text.err[Entries](e),
                text.Result.Ok { value: let node } => text.ok[Entries](ordered.set[Node](fields, ordered.Entry[Node] { key: k.name, value: node })),
            }
        },
    }
}

# A header selects the newest array element. Inline tables, like scalar values,
# are closed to later additions, even when their value is itself an object.
fn descend(old: ordered.Lookup[Node], k: Key, tail: Keys, op: Action) -> text.Result[Node] {
    let node = match old {
        ordered.Lookup.Missing {} => Node.Table { origin: Origin.Implicit {}, fields: [] },
        ordered.Lookup.Found { value: let n } => n,
    };
    match node {
        Node.Table { origin: let origin, fields: let xs } => {
            if k.dotted, Origin.Header {} = origin { text.fail[Node](k.span, "table already defined") }
            else {
                match put(xs, tail, op) {
                    text.Result.Err { error: let e } => text.err[Node](e),
                    text.Result.Ok { value: let next } => text.ok[Node](Node.Table {
                        origin: if k.dotted { Origin.Dotted {} } else { origin }, fields: next,
                    }),
                }
            }
        },
        Node.Rows { current: let row, earlier: let earlier } => {
            if k.dotted { text.fail[Node](k.span, "cannot extend array by dotted key") }
            else {
                match put(row, tail, op) {
                    text.Result.Err { error: let e } => text.err[Node](e),
                    text.Result.Ok { value: let next } => text.ok[Node](Node.Rows { current: next, earlier: earlier }),
                }
            }
        },
        Node.Fixed { ... } => text.fail[Node](k.span, "value is not an open table"),
    }
}

fn apply(doc: Document, rev: Keys, op: Action) -> text.Result[Document] {
    let keys = text.reverse[Key](rev);
    let path = match op { Action.Assign { ... } => List.append[Key](doc.scope, keys), _ => keys };
    if List.Item { value: let last, ... } = rev, List.length[Key](path) > 128 {
        text.fail[Document](last.span, "key path limit exceeded")
    } else {
        match put(doc.root, path, op) {
            text.Result.Err { error: let e } => text.err[Document](e),
            text.Result.Ok { value: let tree } => text.ok[Document](Document {
                root: tree, scope: match op { Action.Assign { ... } => doc.scope, _ => keys },
            }),
        }
    }
}

type Line { cases { Pair; Header; Row; } }

fn keys(xs: lex.Tokens, rev: Keys, line: Line, doc: Document, span: text.Span) -> text.Result[Document] {
    match xs {
        List.Empty {} => text.fail[Document](span, "expected key"),
        List.Item { value: let first, rest: let tail } => match value.key(first, false) {
            text.Result.Err { error: let e } => text.err[Document](e),
            text.Result.Ok { value: let name } => {
                let key = Key { name: name, span: first.span, dotted: match line { Line.Pair {} => true, _ => false } };
                let path = List[Key].Item { value: key, rest: rev };
                match tail {
                    List.Empty {} => match line {
                        Line.Pair {} => text.fail[Document](first.span, "expected assignment"),
                        Line.Header {} => apply(doc, path, Action.Table {}),
                        Line.Row {} => apply(doc, path, Action.Row {}),
                    },
                    List.Item { value: let sep, rest: let rest } => {
                        if lex.mark(sep, 46) { keys(rest, path, line, doc, sep.span) }
                        else if Line.Pair {} = line, lex.mark(sep, 61),
                        List.Item { value: let token, rest: let more } = rest {
                            if List.Item { value: let extra, ... } = more { text.fail[Document](extra.span, "trailing input or unsupported value") }
                            else {
                                match value.parse(token, value.Syntax.Toml {}) {
                                    text.Result.Err { error: let e } => text.err[Document](e),
                                    text.Result.Ok { value: let v } => apply(doc, path, Action.Assign { item: v }),
                                }
                            }
                        } else { text.fail[Document](sep.span, "expected dot or assignment") }
                    },
                }
            },
        },
    }
}

fn statement(xs: lex.Tokens, doc: Document) -> text.Result[Document] {
    match xs {
        List.Empty {} => text.ok[Document](doc),
        List.Item { value: let t, rest: let tail } => {
            if lex.Kind.Group { open: 91, items: let items } = t.kind, List.Empty {} = tail {
                match items {
                    List.Item { value: let inner, rest: List.Empty {} }
                        when (lex.Kind.Group { open: 91, items: let path } = inner.kind,
                            t.span.start + 1 == inner.span.start, t.span.end == inner.span.end + 1) =>
                        keys(path, [], Line.Row {}, doc, inner.span),
                    _ => keys(items, [], Line.Header {}, doc, t.span),
                }
            } else { keys(xs, [], Line.Pair {}, doc, t.span) }
        },
    }
}

fn lines(xs: lex.Tokens, rev: lex.Tokens, doc: Document) -> text.Result[Document] {
    match xs {
        List.Empty {} => statement(text.reverse[lex.Token](rev), doc),
        List.Item { value: let t, rest: let tail } => if lex.mark(t, 10) {
            match statement(text.reverse[lex.Token](rev), doc) {
                text.Result.Err { error: let e } => text.err[Document](e),
                text.Result.Ok { value: let next } => lines(tail, [], next),
            }
        } else { lines(tail, List[lex.Token].Item { value: t, rest: rev }, doc) },
    }
}

## Parse the manifest and documentation subset, preserving first declaration order.
pub fn parse(input: text.Text) -> text.Result[value.Value] {
    match lex.tokens(input, false) {
        text.Result.Err { error: let e } => text.err[value.Value](e),
        text.Result.Ok { value: let tokens } => match lines(tokens, [], Document { root: [], scope: [] }) {
            text.Result.Err { error: let e } => text.err[value.Value](e),
            text.Result.Ok { value: let doc } => text.ok[value.Value](freeze(doc.root)),
        },
    }
}
