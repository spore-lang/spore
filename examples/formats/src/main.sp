import catalog;
import json;
import os;
import text;
import toml;
import utf8;
import value;

fn read(mode: Str, s: text.Text, files: List[Str]) -> text.Result[value.Value] {
    if mode == "toml" { toml.parse(s) }
    else if mode == "json" { json.parse_pairs(s) }
    else if mode == "sorted" { json.parse(s) }
    else if mode == "audit" { catalog.audit(s, files) }
    else { text.fail[value.Value](text.Span { start: 0, end: 0 }, "unknown format") }
}

fn convert(mode: Str, input: List[os.Byte], files: List[Str]) -> text.Result[text.Text] {
    match utf8.decode(input) {
        text.Result.Err { error: let e } => text.err[text.Text](e),
        text.Result.Ok { value: let s } => if mode == "utf8" { text.ok[text.Text](s) } else {
            match read(mode, s, files) {
                text.Result.Err { error: let e } => text.err[text.Text](e),
                text.Result.Ok { value: let v } => text.ok[text.Text](if mode == "sorted" { json.sorted(v) } else { json.render(v) }),
            }
        },
    }
}
