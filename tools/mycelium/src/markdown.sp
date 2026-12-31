## Pure Markdown analyzer: fenced blocks, links, heading slugs, and ```spore extraction.

import text;

pub type SporeBlock {
    pub field index: Int;
    pub field line_no: Int;
    pub field code: Str;
    pub field has_test: Bool;
}

pub type FenceScan {
    pub field outside_lines: List[Str];
    pub field spore_blocks: List[SporeBlock];
}

fn line_has_test_fn(line: Str) -> Bool {
    let s = text.trim_start(line);
    let after_pub = match text.strip_prefix(s, "pub") {
        Option.Some { value: let rest } => match Str.scalars(rest) {
            List.Item { value: let c, ... } =>
                if text.is_space(c) { text.trim_start(rest) } else { s },
            List.Empty {} => s,
        },
        Option.None {} => s,
    };
    match text.strip_prefix(after_pub, "fn") {
        Option.Some { value: let rest } => match Str.scalars(rest) {
            List.Item { value: let c, ... } =>
                if text.is_space(c) {
                    text.starts_with(text.trim_start(rest), "test_")
                } else {
                    false
                },
            List.Empty {} => false,
        },
        Option.None {} => false,
    }
}

fn block_has_test_fn(lines: List[Str]) -> Bool {
    List.fold_left[Str, Bool](
        (found, line) => if found { true } else { line_has_test_fn(line) },
        false,
        lines
    )
}

type FenceMode {
    cases {
        Outside;
        Inside {
            pub field is_spore: Bool;
            pub field opener: Str;
            pub field start_line: Int;
            pub field body_rev: List[Str];
        }
    }
}

type FenceAcc {
    pub field line_no: Int;
    pub field block_count: Int;
    pub field outside_rev: List[Str];
    pub field blocks_rev: List[SporeBlock];
    pub field mode: FenceMode;
}

fn step_fence_line(acc: FenceAcc, line: Str) -> FenceAcc {
    let next_line = acc.line_no + 1;
    match acc.mode {
        FenceMode.Outside {} =>
            if text.starts_with(line, "```") {
                FenceAcc {
                    line_no: next_line,
                    block_count: acc.block_count,
                    outside_rev: acc.outside_rev,
                    blocks_rev: acc.blocks_rev,
                    mode: FenceMode.Inside {
                        is_spore: line == "```spore",
                        opener: line,
                        start_line: next_line,
                        body_rev: [],
                    },
                }
            } else {
                FenceAcc {
                    line_no: next_line,
                    block_count: acc.block_count,
                    outside_rev: text.push[Str](line, acc.outside_rev),
                    blocks_rev: acc.blocks_rev,
                    mode: FenceMode.Outside {},
                }
            },
        FenceMode.Inside {
            is_spore: let is_spore,
            opener: let opener,
            start_line: let start_line,
            body_rev: let body_rev,
        } =>
            if line == "```" {
                let next_blocks = if is_spore {
                    let body_lines = text.reverse[Str](body_rev);
                    let joined = text.join("\n", body_lines);
                    let code = text.cat2(text.trim_end(joined), "\n");
                    let block = SporeBlock {
                        index: acc.block_count + 1,
                        line_no: start_line,
                        code: code,
                        has_test: block_has_test_fn(body_lines),
                    };
                    text.push[SporeBlock](block, acc.blocks_rev)
                } else {
                    acc.blocks_rev
                };
                let next_count = if is_spore { acc.block_count + 1 } else { acc.block_count };
                FenceAcc {
                    line_no: next_line,
                    block_count: next_count,
                    outside_rev: text.push[Str]("", acc.outside_rev),
                    blocks_rev: next_blocks,
                    mode: FenceMode.Outside {},
                }
            } else {
                FenceAcc {
                    line_no: next_line,
                    block_count: acc.block_count,
                    outside_rev: acc.outside_rev,
                    blocks_rev: acc.blocks_rev,
                    mode: FenceMode.Inside {
                        is_spore: is_spore,
                        opener: opener,
                        start_line: start_line,
                        body_rev: text.push[Str](line, body_rev),
                    },
                }
            },
    }
}

pub fn scan_fences(md_text: Str) -> FenceScan {
    let lines = text.split_lines_preserve(md_text);
    let final_acc = List.fold_left[Str, FenceAcc](
        step_fence_line,
        FenceAcc {
            line_no: 1,
            block_count: 0,
            outside_rev: [],
            blocks_rev: [],
            mode: FenceMode.Outside {},
        },
        lines
    );
    # Unclosed fence falls back to normal lines, matching regex behavior.
    let outside_rev = match final_acc.mode {
        FenceMode.Outside {} => final_acc.outside_rev,
        FenceMode.Inside { opener: let opener, body_rev: let body_rev, ... } =>
            List.fold_left[Str, List[Str]](
                (out, l) => text.push[Str](l, out),
                text.push[Str](opener, final_acc.outside_rev),
                text.reverse[Str](body_rev)
            ),
    };
    FenceScan {
        outside_lines: text.reverse[Str](outside_rev),
        spore_blocks: text.reverse[SporeBlock](final_acc.blocks_rev),
    }
}

## Strips inline code spans (`...`) from a single line.
type TickAcc {
    cases {
        Normal { pub field out_rev: List[Scalar]; }
        InTick {
            pub field out_rev: List[Scalar];
            pub field open_tick: Scalar;
            pub field buf_rev: List[Scalar];
        }
    }
}

fn step_strip_inline_code(keep_inner: Bool, acc: TickAcc, c: Scalar) -> TickAcc {
    let is_tick = Scalar.to_int(c) == 96;
    match acc {
        TickAcc.Normal { out_rev: let out_rev } =>
            if is_tick {
                TickAcc.InTick { out_rev: out_rev, open_tick: c, buf_rev: [] }
            } else {
                TickAcc.Normal { out_rev: text.push[Scalar](c, out_rev) }
            },
        TickAcc.InTick { out_rev: let out_rev, open_tick: let open_tick, buf_rev: let buf_rev } =>
            if is_tick {
                if text.is_empty[Scalar](buf_rev) {
                    # Empty `` does not match `[^`\n]+`; emit first tick and keep second as opener.
                    TickAcc.InTick {
                        out_rev: text.push[Scalar](open_tick, out_rev),
                        open_tick: c,
                        buf_rev: [],
                    }
                } else if keep_inner {
                    let next_out = List.fold_left[Scalar, List[Scalar]](
                        (o, x) => text.push[Scalar](x, o),
                        out_rev,
                        text.reverse[Scalar](buf_rev)
                    );
                    TickAcc.Normal { out_rev: next_out }
                } else {
                    TickAcc.Normal { out_rev: out_rev }
                }
            } else {
                TickAcc.InTick {
                    out_rev: out_rev,
                    open_tick: open_tick,
                    buf_rev: text.push[Scalar](c, buf_rev),
                }
            },
    }
}

fn strip_inline_code_scalars(scalars: List[Scalar], keep_inner: Bool) -> List[Scalar] {
    let final_acc = List.fold_left[Scalar, TickAcc](
        (acc, c) => step_strip_inline_code(keep_inner, acc, c),
        TickAcc.Normal { out_rev: [] },
        scalars
    );
    match final_acc {
        TickAcc.Normal { out_rev: let out_rev } => text.reverse[Scalar](out_rev),
        TickAcc.InTick { out_rev: let out_rev, open_tick: let open_tick, buf_rev: let buf_rev } => {
            let flushed = List.fold_left[Scalar, List[Scalar]](
                (o, x) => text.push[Scalar](x, o),
                text.push[Scalar](open_tick, out_rev),
                text.reverse[Scalar](buf_rev)
            );
            text.reverse[Scalar](flushed)
        },
    }
}

fn strip_inline_code_line(line: Str, keep_inner: Bool) -> List[Scalar] {
    strip_inline_code_scalars(Str.scalars(line), keep_inner)
}

## Extracts non-image Markdown link targets from one inline-code-stripped line.
type LinkState {
    cases {
        Scan {
            pub field prev_bang: Bool;
            pub field links_rev: List[Str];
        }
        InLabel {
            pub field non_empty: Bool;
            pub field links_rev: List[Str];
        }
        AfterLabel { pub field links_rev: List[Str]; }
        InTarget {
            pub field target_rev: List[Scalar];
            pub field links_rev: List[Str];
        }
        BeforeTitle {
            pub field target_rev: List[Scalar];
            pub field links_rev: List[Str];
        }
        InTitle {
            pub field target_rev: List[Scalar];
            pub field links_rev: List[Str];
        }
        AfterTitle {
            pub field target_rev: List[Scalar];
            pub field links_rev: List[Str];
        }
    }
}

fn restart_scan(c: Scalar, links_rev: List[Str]) -> LinkState {
    let n = Scalar.to_int(c);
    if n == 33 {
        LinkState.Scan { prev_bang: true, links_rev: links_rev }
    } else if n == 91 {
        LinkState.InLabel { non_empty: false, links_rev: links_rev }
    } else {
        LinkState.Scan { prev_bang: false, links_rev: links_rev }
    }
}

fn step_link_scalar(st: LinkState, c: Scalar) -> LinkState {
    let n = Scalar.to_int(c);
    match st {
        LinkState.Scan { prev_bang: let prev_bang, links_rev: let links_rev } =>
            if n == 33 {
                LinkState.Scan { prev_bang: true, links_rev: links_rev }
            } else if n == 91 {
                if prev_bang {
                    LinkState.Scan { prev_bang: false, links_rev: links_rev }
                } else {
                    LinkState.InLabel { non_empty: false, links_rev: links_rev }
                }
            } else {
                LinkState.Scan { prev_bang: false, links_rev: links_rev }
            },
        LinkState.InLabel { non_empty: let non_empty, links_rev: let links_rev } =>
            if n == 93 {
                if non_empty {
                    LinkState.AfterLabel { links_rev: links_rev }
                } else {
                    LinkState.Scan { prev_bang: false, links_rev: links_rev }
                }
            } else {
                LinkState.InLabel { non_empty: true, links_rev: links_rev }
            },
        LinkState.AfterLabel { links_rev: let links_rev } =>
            if n == 40 {
                LinkState.InTarget { target_rev: [], links_rev: links_rev }
            } else {
                restart_scan(c, links_rev)
            },
        LinkState.InTarget { target_rev: let target_rev, links_rev: let links_rev } =>
            if n == 41 {
                if text.is_empty[Scalar](target_rev) {
                    LinkState.Scan { prev_bang: false, links_rev: links_rev }
                } else {
                    let target = Str.from_scalars(text.reverse[Scalar](target_rev));
                    LinkState.Scan {
                        prev_bang: false,
                        links_rev: text.push[Str](target, links_rev),
                    }
                }
            } else if text.is_space_code(n) {
                if text.is_empty[Scalar](target_rev) {
                    LinkState.Scan { prev_bang: false, links_rev: links_rev }
                } else {
                    LinkState.BeforeTitle { target_rev: target_rev, links_rev: links_rev }
                }
            } else {
                LinkState.InTarget {
                    target_rev: text.push[Scalar](c, target_rev),
                    links_rev: links_rev,
                }
            },
        LinkState.BeforeTitle { target_rev: let target_rev, links_rev: let links_rev } =>
            if text.is_space_code(n) {
                st
            } else if n == 34 {
                LinkState.InTitle { target_rev: target_rev, links_rev: links_rev }
            } else {
                restart_scan(c, links_rev)
            },
        LinkState.InTitle { target_rev: let target_rev, links_rev: let links_rev } =>
            if n == 34 {
                LinkState.AfterTitle { target_rev: target_rev, links_rev: links_rev }
            } else {
                st
            },
        LinkState.AfterTitle { target_rev: let target_rev, links_rev: let links_rev } =>
            if n == 41 {
                let target = Str.from_scalars(text.reverse[Scalar](target_rev));
                LinkState.Scan {
                    prev_bang: false,
                    links_rev: text.push[Str](target, links_rev),
                }
            } else {
                restart_scan(c, links_rev)
            },
    }
}

fn has_code(xs: List[Scalar], code: Int) -> Bool {
    match xs {
        List.Empty {} => false,
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == code { true } else { has_code(tail, code) },
    }
}

fn links_in_line(line: Str) -> List[Str] {
    let raw_scalars = Str.scalars(line);
    if text.not(has_code(raw_scalars, 91)) {
        []
    } else {
        let cleaned = strip_inline_code_scalars(raw_scalars, false);
        let final_st = List.fold_left[Scalar, LinkState](
            step_link_scalar,
            LinkState.Scan { prev_bang: false, links_rev: [] },
            cleaned
        );
        let links_rev = match final_st {
            LinkState.Scan { links_rev: let xs, ... } => xs,
            LinkState.InLabel { links_rev: let xs, ... } => xs,
            LinkState.AfterLabel { links_rev: let xs } => xs,
            LinkState.InTarget { links_rev: let xs, ... } => xs,
            LinkState.BeforeTitle { links_rev: let xs, ... } => xs,
            LinkState.InTitle { links_rev: let xs, ... } => xs,
            LinkState.AfterTitle { links_rev: let xs, ... } => xs,
        };
        text.reverse[Str](links_rev)
    }
}

fn extract_links_from_lines(outside_lines: List[Str]) -> List[Str] {
    let links_rev = List.fold_left[Str, List[Str]](
        (acc, line) => List.fold_left[Str, List[Str]](
            (inner, link) => text.push[Str](link, inner),
            acc,
            links_in_line(line)
        ),
        [],
        outside_lines
    );
    text.reverse[Str](links_rev)
}

pub fn extract_links(md_text: Str) -> List[Str] {
    extract_links_from_lines(scan_fences(md_text).outside_lines)
}

## Strips `[label](url)` -> `label` in a heading scalar list.
type HeadingLinkState {
    cases {
        Plain { pub field out_rev: List[Scalar]; }
        Label {
            pub field out_rev: List[Scalar];
            pub field open_bracket: Scalar;
            pub field label_rev: List[Scalar];
        }
        NeedParen {
            pub field out_rev: List[Scalar];
            pub field open_bracket: Scalar;
            pub field label_rev: List[Scalar];
            pub field close_bracket: Scalar;
        }
        Url {
            pub field out_rev: List[Scalar];
            pub field open_bracket: Scalar;
            pub field label_rev: List[Scalar];
            pub field close_bracket: Scalar;
            pub field open_paren: Scalar;
            pub field url_rev: List[Scalar];
        }
    }
}

fn push_rev_scalars(out_rev: List[Scalar], rev_chunk: List[Scalar]) -> List[Scalar] {
    List.fold_left[Scalar, List[Scalar]](
        (acc, x) => text.push[Scalar](x, acc),
        out_rev,
        text.reverse[Scalar](rev_chunk)
    )
}

fn step_heading_link(st: HeadingLinkState, c: Scalar) -> HeadingLinkState {
    let n = Scalar.to_int(c);
    match st {
        HeadingLinkState.Plain { out_rev: let out_rev } =>
            if n == 91 {
                HeadingLinkState.Label { out_rev: out_rev, open_bracket: c, label_rev: [] }
            } else {
                HeadingLinkState.Plain { out_rev: text.push[Scalar](c, out_rev) }
            },
        HeadingLinkState.Label {
            out_rev: let out_rev,
            open_bracket: let open_bracket,
            label_rev: let label_rev,
        } =>
            if n == 93 {
                if text.is_empty[Scalar](label_rev) {
                    let flushed = text.push[Scalar](c, text.push[Scalar](open_bracket, out_rev));
                    HeadingLinkState.Plain { out_rev: flushed }
                } else {
                    HeadingLinkState.NeedParen {
                        out_rev: out_rev,
                        open_bracket: open_bracket,
                        label_rev: label_rev,
                        close_bracket: c,
                    }
                }
            } else {
                HeadingLinkState.Label {
                    out_rev: out_rev,
                    open_bracket: open_bracket,
                    label_rev: text.push[Scalar](c, label_rev),
                }
            },
        HeadingLinkState.NeedParen {
            out_rev: let out_rev,
            open_bracket: let open_bracket,
            label_rev: let label_rev,
            close_bracket: let close_bracket,
        } =>
            if n == 40 {
                HeadingLinkState.Url {
                    out_rev: out_rev,
                    open_bracket: open_bracket,
                    label_rev: label_rev,
                    close_bracket: close_bracket,
                    open_paren: c,
                    url_rev: [],
                }
            } else {
                let flushed = text.push[Scalar](
                    close_bracket,
                    push_rev_scalars(text.push[Scalar](open_bracket, out_rev), label_rev)
                );
                if n == 91 {
                    HeadingLinkState.Label { out_rev: flushed, open_bracket: c, label_rev: [] }
                } else {
                    HeadingLinkState.Plain { out_rev: text.push[Scalar](c, flushed) }
                }
            },
        HeadingLinkState.Url {
            out_rev: let out_rev,
            open_bracket: let open_bracket,
            label_rev: let label_rev,
            close_bracket: let close_bracket,
            open_paren: let open_paren,
            url_rev: let url_rev,
        } =>
            if n == 41 {
                if text.is_empty[Scalar](url_rev) {
                    let flushed = text.push[Scalar](
                        c,
                        text.push[Scalar](
                            open_paren,
                            text.push[Scalar](
                                close_bracket,
                                push_rev_scalars(text.push[Scalar](open_bracket, out_rev), label_rev)
                            )
                        )
                    );
                    HeadingLinkState.Plain { out_rev: flushed }
                } else {
                    HeadingLinkState.Plain { out_rev: push_rev_scalars(out_rev, label_rev) }
                }
            } else {
                HeadingLinkState.Url {
                    out_rev: out_rev,
                    open_bracket: open_bracket,
                    label_rev: label_rev,
                    close_bracket: close_bracket,
                    open_paren: open_paren,
                    url_rev: text.push[Scalar](c, url_rev),
                }
            },
    }
}

fn strip_heading_links(xs: List[Scalar]) -> List[Scalar] {
    let final_st = List.fold_left[Scalar, HeadingLinkState](
        step_heading_link,
        HeadingLinkState.Plain { out_rev: [] },
        xs
    );
    let out_rev = match final_st {
        HeadingLinkState.Plain { out_rev: let out_rev } => out_rev,
        HeadingLinkState.Label {
            out_rev: let out_rev,
            open_bracket: let open_bracket,
            label_rev: let label_rev,
        } => push_rev_scalars(text.push[Scalar](open_bracket, out_rev), label_rev),
        HeadingLinkState.NeedParen {
            out_rev: let out_rev,
            open_bracket: let open_bracket,
            label_rev: let label_rev,
            close_bracket: let close_bracket,
        } => text.push[Scalar](
            close_bracket,
            push_rev_scalars(text.push[Scalar](open_bracket, out_rev), label_rev)
        ),
        HeadingLinkState.Url {
            out_rev: let out_rev,
            open_bracket: let open_bracket,
            label_rev: let label_rev,
            close_bracket: let close_bracket,
            open_paren: let open_paren,
            url_rev: let url_rev,
        } => push_rev_scalars(
            text.push[Scalar](
                open_paren,
                text.push[Scalar](
                    close_bracket,
                    push_rev_scalars(text.push[Scalar](open_bracket, out_rev), label_rev)
                )
            ),
            url_rev
        ),
    };
    text.reverse[Scalar](out_rev)
}

fn parse_heading_raw(line: Str) -> Option[Str] {
    parse_hashes(Str.scalars(line), 0)
}

fn parse_hashes(xs: List[Scalar], count: Int) -> Option[Str] {
    match xs {
        List.Empty {} => Option[Str].None {},
        List.Item { value: let c, rest: let tail } => {
            let n = Scalar.to_int(c);
            if n == 35 {
                if count < 6 { parse_hashes(tail, count + 1) } else { Option[Str].None {} }
            } else if count >= 1, text.is_space_code(n) {
                let raw = text.trim_scalars(tail);
                if text.is_empty[Scalar](raw) {
                    Option[Str].None {}
                } else {
                    Option[Str].Some { value: Str.from_scalars(raw) }
                }
            } else {
                Option[Str].None {}
            }
        },
    }
}

type SlugCollapseAcc {
    pub field in_space: Bool;
    pub field out_rev: List[Scalar];
}

fn drop_leading_hyphens(xs: List[Scalar]) -> List[Scalar] {
    match xs {
        List.Empty {} => [],
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == 45 { drop_leading_hyphens(tail) } else { xs },
    }
}

fn slugify_heading(raw: Str) -> Str {
    let no_ticks = strip_inline_code_line(raw, true);
    let no_links = strip_heading_links(no_ticks);
    match Scalar.try_from_int(45) {
        Option.None {} => "",
        Option.Some { value: let hyphen } => {
            let collapsed = List.fold_left[Scalar, SlugCollapseAcc](
                (acc, c) => {
                    let low = text.to_ascii_lower_scalar(c);
                    let n = Scalar.to_int(low);
                    if text.is_space_code(n) {
                        if acc.in_space {
                            acc
                        } else {
                            SlugCollapseAcc {
                                in_space: true,
                                out_rev: text.push[Scalar](hyphen, acc.out_rev),
                            }
                        }
                    } else if n == 45 {
                        SlugCollapseAcc {
                            in_space: false,
                            out_rev: text.push[Scalar](low, acc.out_rev),
                        }
                    } else if text.is_word_code(n) {
                        SlugCollapseAcc {
                            in_space: false,
                            out_rev: text.push[Scalar](low, acc.out_rev),
                        }
                    } else {
                        # Punctuation dropped without breaking a surrounding whitespace run.
                        acc
                    }
                },
                SlugCollapseAcc { in_space: false, out_rev: [] },
                no_links
            );
            let forward = drop_leading_hyphens(text.reverse[Scalar](collapsed.out_rev));
            let trimmed = text.reverse[Scalar](drop_leading_hyphens(text.reverse[Scalar](forward)));
            Str.from_scalars(trimmed)
        },
    }
}

type SlugCount {
    pub field base: Str;
    pub field count: Int;
}

type SlugAcc {
    pub field counts: List[SlugCount];
    pub field slugs_rev: List[Str];
}

fn find_slug_count(counts: List[SlugCount], base: Str) -> Option[Int] {
    List.fold_left[SlugCount, Option[Int]](
        (found, entry) => if entry.base == base { Option[Int].Some { value: entry.count } } else { found },
        Option[Int].None {},
        counts
    )
}

fn update_slug_count(counts: List[SlugCount], base: Str, next_count: Int) -> List[SlugCount] {
    List.map[SlugCount, SlugCount](
        entry => if entry.base == base { SlugCount { base: base, count: next_count } } else { entry },
        counts
    )
}

fn heading_slugs_from_lines(outside_lines: List[Str]) -> List[Str] {
    let final_acc = List.fold_left[Str, SlugAcc](
        (acc, line) => match parse_heading_raw(line) {
            Option.None {} => acc,
            Option.Some { value: let raw } => {
                let base = slugify_heading(raw);
                match find_slug_count(acc.counts, base) {
                    Option.None {} => SlugAcc {
                        counts: text.push[SlugCount](SlugCount { base: base, count: 0 }, acc.counts),
                        slugs_rev: text.push[Str](base, acc.slugs_rev),
                    },
                    Option.Some { value: let prev } => {
                        let next_n = prev + 1;
                        let unique = text.cat3(base, "-", text.int_to_str(next_n));
                        SlugAcc {
                            counts: update_slug_count(acc.counts, base, next_n),
                            slugs_rev: text.push[Str](unique, acc.slugs_rev),
                        }
                    },
                }
            },
        },
        SlugAcc { counts: [], slugs_rev: [] },
        outside_lines
    );
    text.reverse[Str](final_acc.slugs_rev)
}

pub fn heading_slugs(md_text: Str) -> List[Str] {
    heading_slugs_from_lines(scan_fences(md_text).outside_lines)
}

pub type Document {
    pub field links: List[Str];
    pub field slugs: List[Str];
    pub field spore_blocks: List[SporeBlock];
}

pub fn analyze(md_text: Str) -> Document {
    let scanned = scan_fences(md_text);
    Document {
        links: extract_links_from_lines(scanned.outside_lines),
        slugs: heading_slugs_from_lines(scanned.outside_lines),
        spore_blocks: scanned.spore_blocks,
    }
}

fn test_markdown_links_and_fences() -> Bool {
    let doc = """
    See [guide](references/a.md#intro) and [titled](b.md "Title").
    Ignore ![img](pic.png) and `[inline](skip.md)`.
    ```spore
    # [fenced](skip2.md)
    pub fn test_ok() -> Bool {
        true
    }
    ```
    """;
    let links = extract_links(doc);
    let scanned = scan_fences(doc);
    let block_ok = match scanned.spore_blocks {
        List.Item { value: let blk, rest: List.Empty {} } =>
            if blk.index == 1, blk.line_no == 4, blk.has_test { true } else { false },
        _ => false,
    };
    if text.length[Str](links) == 2,
    text.contains_str(links, "references/a.md#intro"),
    text.contains_str(links, "b.md"),
    block_ok {
        true
    } else {
        false
    }
}

fn test_markdown_heading_slugs() -> Bool {
    let doc = """
    # Spore Formal Contract & Verification (`spore-verify`)
    ## Helper Split + `Bool.induct` (When `if h: cond` Will Not Reduce)
    ## [Linked](https://example.com) Section
    ## Repeated
    ## Repeated
    ```md
    ## Inside Fence
    ```
    """;
    let slugs = heading_slugs(doc);
    if text.contains_str(slugs, "spore-formal-contract-verification-spore-verify"),
    text.contains_str(slugs, "helper-split-boolinduct-when-if-h-cond-will-not-reduce"),
    text.contains_str(slugs, "linked-section"),
    text.contains_str(slugs, "repeated"),
    text.contains_str(slugs, "repeated-1"),
    text.not(text.contains_str(slugs, "inside-fence")) {
        true
    } else {
        false
    }
}
