## Pure YAML frontmatter parser matching the skill validation contract.

import text;

pub type Entry {
    pub field key: Str;
    pub field value: Str;
}

pub type ParseResult {
    cases {
        Ok { pub field entries: List[Entry]; }
        Err { pub field reason: Str; }
    }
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
    cases {
        Running {
            pub field entries_rev: List[Entry];
            pub field state: BlockState;
        }
        Failed { pub field reason: Str; }
    }
}

fn is_block_indicator(val: Str) -> Bool {
    if val == ">" { true }
    else if val == ">-" { true }
    else if val == "|" { true }
    else if val == "|-" { true }
    else { false }
}

fn starts_with_space_char(line: Str) -> Bool {
    match Str.scalars(line) {
        List.Item { value: let c, ... } => Scalar.to_int(c) == 32,
        List.Empty {} => false,
    }
}

fn starts_with_any_space(line: Str) -> Bool {
    match Str.scalars(line) {
        List.Item { value: let c, ... } => text.is_space(c),
        List.Empty {} => false,
    }
}

fn finish_block(entries_rev: List[Entry], key: Str, parts_rev: List[Str]) -> List[Entry] {
    let joined = text.trim(text.join(" ", text.reverse[Str](parts_rev)));
    text.push[Entry](Entry { key: key, value: joined }, entries_rev)
}

fn parse_top_line(entries_rev: List[Entry], line: Str) -> FmAcc {
    if text.is_blank(line) {
        FmAcc.Running { entries_rev: entries_rev, state: BlockState.Top {} }
    } else if text.starts_with(text.trim_start(line), "#") {
        FmAcc.Running { entries_rev: entries_rev, state: BlockState.Top {} }
    } else if starts_with_any_space(line) {
        FmAcc.Failed { reason: text.cat3("malformed frontmatter line: '", line, "'") }
    } else {
        match text.split_once_code(line, 58) {
            text.SplitResult.NotFound {} =>
                FmAcc.Failed { reason: text.cat3("malformed frontmatter line: '", line, "'") },
            text.SplitResult.Split { before: let raw_key, after: let raw_val } => {
                let key = text.trim(raw_key);
                let val = text.trim(raw_val);
                if is_block_indicator(val) {
                    FmAcc.Running {
                        entries_rev: entries_rev,
                        state: BlockState.Block { key: key, parts_rev: [] },
                    }
                } else {
                    let entry = Entry { key: key, value: text.strip_quotes(val) };
                    FmAcc.Running {
                        entries_rev: text.push[Entry](entry, entries_rev),
                        state: BlockState.Top {},
                    }
                }
            },
        }
    }
}

fn step_fm_line(acc: FmAcc, line: Str) -> FmAcc {
    match acc {
        FmAcc.Failed { ... } => acc,
        FmAcc.Running { entries_rev: let entries_rev, state: let state } => match state {
            BlockState.Top {} => parse_top_line(entries_rev, line),
            BlockState.Block { key: let key, parts_rev: let parts_rev } =>
                if text.either(starts_with_space_char(line), text.is_blank(line)) {
                    let trimmed = text.trim(line);
                    let next_parts = if trimmed == "" { parts_rev } else { text.push[Str](trimmed, parts_rev) };
                    FmAcc.Running {
                        entries_rev: entries_rev,
                        state: BlockState.Block { key: key, parts_rev: next_parts },
                    }
                } else {
                    let flushed = finish_block(entries_rev, key, parts_rev);
                    parse_top_line(flushed, line)
                },
        },
    }
}

type SplitFm {
    cases {
        Found { pub field body: List[Str]; }
        Missing;
    }
}

fn drop_trailing_cr_rev(rev: List[Scalar]) -> List[Scalar] {
    match rev {
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == 13 { tail } else { rev },
        List.Empty {} => [],
    }
}

fn scan_fm_scalars(xs: List[Scalar], cur_rev: List[Scalar], lines_rev: List[Str]) -> SplitFm {
    match xs {
        List.Empty {} => SplitFm.Missing {},
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == 10 {
                let line = Str.from_scalars(text.reverse[Scalar](drop_trailing_cr_rev(cur_rev)));
                if line == "---" {
                    SplitFm.Found { body: text.reverse[Str](lines_rev) }
                } else {
                    scan_fm_scalars(tail, [], text.push[Str](line, lines_rev))
                }
            } else {
                scan_fm_scalars(tail, text.push[Scalar](c, cur_rev), lines_rev)
            },
    }
}

fn strip_opening_delimiter(xs: List[Scalar]) -> Option[List[Scalar]] {
    match text.strip_prefix_scalars(xs, Str.scalars("---\n")) {
        Option.Some { value: let rest } => Option[List[Scalar]].Some { value: rest },
        Option.None {} => text.strip_prefix_scalars(xs, Str.scalars("---\r\n")),
    }
}

pub fn parse(source: Str) -> ParseResult {
    match strip_opening_delimiter(Str.scalars(source)) {
        Option.None {} => ParseResult.Err { reason: "missing YAML frontmatter delimited by ---" },
        Option.Some { value: let after_open } => match scan_fm_scalars(after_open, [], []) {
            SplitFm.Missing {} =>
                ParseResult.Err { reason: "missing YAML frontmatter delimited by ---" },
            SplitFm.Found { body: let fm_lines } =>
                match List.fold_left[Str, FmAcc](
                    step_fm_line,
                    FmAcc.Running { entries_rev: [], state: BlockState.Top {} },
                    fm_lines
                ) {
                    FmAcc.Failed { reason: let reason } => ParseResult.Err { reason: reason },
                    FmAcc.Running { entries_rev: let entries_rev, state: let state } => {
                        let final_rev = match state {
                            BlockState.Top {} => entries_rev,
                            BlockState.Block { key: let key, parts_rev: let parts_rev } =>
                                finish_block(entries_rev, key, parts_rev),
                        };
                        ParseResult.Ok { entries: text.reverse[Entry](final_rev) }
                    },
                },
        },
    }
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
        ParseResult.Ok { entries: let entries } =>
            if lookup(entries, "name") == "spore",
        lookup(entries, "description") == "Write Spore programs with verified contracts." {
            true
        } else {
            false
        },
        ParseResult.Err { ... } => false,
    }
}

fn test_frontmatter_rejects_missing_and_malformed() -> Bool {
    let missing_ok = match parse("# no frontmatter\n") {
        ParseResult.Err { ... } => true,
        ParseResult.Ok { ... } => false,
    };
    let bad_line_ok = match parse("---\n  indented: bad\n---\n") {
        ParseResult.Err { ... } => true,
        ParseResult.Ok { ... } => false,
    };
    text.both(missing_ok, bad_line_ok)
}
