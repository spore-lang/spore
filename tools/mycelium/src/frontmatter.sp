## Pure YAML frontmatter parser matching the skill validation contract.

import text;

pub type Entry {
    pub field key: Str;
    pub field value: Str;
}

pub fn lookup(entries: List[Entry], key: Str) -> Str {
    List.fold_left[Entry, Str](
        (found, entry) => if entry.key == key { entry.value } else { found },
        "",
        entries
    )
}

type BlockState {
    cases {
        Top;
        Block {
            pub field key: Str;
            pub field parts_rev: List[Str];
        }
    }
}

type FmAcc {
    pub field entries_rev: List[Entry];
    pub field state: BlockState;
}

fn is_block_indicator(val: Str) -> Bool {
    if val == ">" { true }
    else if val == ">-" { true }
    else if val == "|" { true }
    else if val == "|-" { true }
    else { false }
}

fn first_scalar_matches(line: Str, pred: Scalar -> Bool) -> Bool {
    match Str.scalars(line) {
        List.Item { value: let c, ... } => pred(c),
        List.Empty {} => false,
    }
}

fn finish_block(entries_rev: List[Entry], key: Str, parts_rev: List[Str]) -> List[Entry] {
    let joined = text.trim(text.join(" ", text.reverse[Str](parts_rev)));
    text.push[Entry](Entry { key: key, value: joined }, entries_rev)
}

fn parse_top_line(entries_rev: List[Entry], line: Str) -> text.Result[FmAcc] {
    if text.either(text.is_blank(line), text.starts_with(text.trim_start(line), "#")) {
        text.ok[FmAcc](FmAcc { entries_rev: entries_rev, state: BlockState.Top {} })
    } else if first_scalar_matches(line, text.is_space) {
        text.err[FmAcc](text.cat3("malformed frontmatter line: '", line, "'"))
    } else {
        match text.split_once_code(line, 58) {
            text.SplitResult.NotFound {} =>
                text.err[FmAcc](text.cat3("malformed frontmatter line: '", line, "'")),
            text.SplitResult.Split { before: let raw_key, after: let raw_val } => {
                let key = text.trim(raw_key);
                let val = text.trim(raw_val);
                if is_block_indicator(val) {
                    text.ok[FmAcc](FmAcc {
                        entries_rev: entries_rev,
                        state: BlockState.Block { key: key, parts_rev: [] },
                    })
                } else {
                    let entry = Entry { key: key, value: text.strip_quotes(val) };
                    text.ok[FmAcc](FmAcc {
                        entries_rev: text.push[Entry](entry, entries_rev),
                        state: BlockState.Top {},
                    })
                }
            },
        }
    }
}

fn step_fm_line(acc: FmAcc, line: Str) -> text.Result[FmAcc] {
    match acc.state {
        BlockState.Top {} => parse_top_line(acc.entries_rev, line),
        BlockState.Block { key: let key, parts_rev: let parts_rev } =>
            if text.either(first_scalar_matches(line, c => Scalar.to_int(c) == 32), text.is_blank(line)) {
                let trimmed = text.trim(line);
                let next_parts = if trimmed == "" { parts_rev } else { text.push[Str](trimmed, parts_rev) };
                text.ok[FmAcc](FmAcc {
                    entries_rev: acc.entries_rev,
                    state: BlockState.Block { key: key, parts_rev: next_parts },
                })
            } else {
                parse_top_line(finish_block(acc.entries_rev, key, parts_rev), line)
            },
    }
}

fn scan_fm_scalars(xs: List[Scalar], cur_rev: List[Scalar], lines_rev: List[Str]) -> Option[List[Str]] {
    match xs {
        List.Empty {} => Option[List[Str]].None {},
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == 10 {
                let line = Str.from_scalars(text.reverse[Scalar](text.drop_trailing_cr_rev(cur_rev)));
                if line == "---" {
                    Option[List[Str]].Some { value: text.reverse[Str](lines_rev) }
                } else {
                    scan_fm_scalars(tail, [], text.push[Str](line, lines_rev))
                }
            } else {
                scan_fm_scalars(tail, text.push[Scalar](c, cur_rev), lines_rev)
            },
    }
}

fn extract_fm_lines(source: Str) -> text.Result[List[Str]] {
    let xs = Str.scalars(source);
    let after_open = match text.strip_prefix_scalars(xs, Str.scalars("---\n")) {
        Option.Some { value: let rest } => Option[List[Scalar]].Some { value: rest },
        Option.None {} => text.strip_prefix_scalars(xs, Str.scalars("---\r\n")),
    };
    match after_open {
        Option.Some { value: let rest } => match scan_fm_scalars(rest, [], []) {
            Option.Some { value: let lines } => text.ok[List[Str]](lines),
            Option.None {} => text.err[List[Str]]("missing YAML frontmatter delimited by ---"),
        },
        Option.None {} => text.err[List[Str]]("missing YAML frontmatter delimited by ---"),
    }
}

pub fn parse(source: Str) -> text.Result[List[Entry]] {
    text.bind[List[Str], List[Entry], Pure](
        extract_fm_lines(source),
        fm_lines => text.map_ok[FmAcc, List[Entry]](
            text.try_fold[Str, FmAcc, Pure](
                step_fm_line,
                FmAcc { entries_rev: [], state: BlockState.Top {} },
                fm_lines
            ),
            acc => {
                let final_rev = match acc.state {
                    BlockState.Top {} => acc.entries_rev,
                    BlockState.Block { key: let key, parts_rev: let parts_rev } =>
                        finish_block(acc.entries_rev, key, parts_rev),
                };
                text.reverse[Entry](final_rev)
            }
        )
    )
}

fn test_frontmatter_folded_and_quoted() -> Bool {
    let doc = """
    ---
    # comment
    name: "spore"
    description: >-
      Write Spore programs
      with verified contracts.
    ---
    # Body
    """;
    match parse(doc) {
        text.Result.Ok { value: let entries } =>
            if lookup(entries, "name") == "spore",
        lookup(entries, "description") == "Write Spore programs with verified contracts." {
            true
        } else {
            false
        },
        text.Result.Err { ... } => false,
    }
}

fn test_frontmatter_rejects_missing_and_malformed() -> Bool {
    let missing_ok = match parse("# no frontmatter\n") {
        text.Result.Err { ... } => true,
        text.Result.Ok { ... } => false,
    };
    let bad_line_ok = match parse("---\n  indented: bad\n---\n") {
        text.Result.Err { ... } => true,
        text.Result.Ok { ... } => false,
    };
    text.both(missing_ok, bad_line_ok)
}
