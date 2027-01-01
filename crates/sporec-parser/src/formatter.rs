//! Canonical, comment-preserving source formatter for Spore.
use crate::{
    error::ParseError,
    lex::{self, Item, TokenKind, TokenKind::*},
    parse::layout_markers,
};

const INDENT: &str = "    ";
type Token<'a> = (&'a str, TokenKind);

#[derive(Default)]
struct Line<'a> {
    tokens: Vec<Token<'a>>,
    comment: Option<&'a str>,
}

#[derive(Clone, Copy)]
struct OpenDelim {
    line_id: usize,
    close_indent: usize,
    child_indent: usize,
}

/// Validate and format the same token stream, including comments and line breaks.
pub fn format(source: &str) -> Result<String, ParseError> {
    let mut lines = Vec::new();
    let mut line = Line::default();
    let tokens = lex::scan(source, |item| match item {
        Item::Token { text, kind } => line.tokens.push((text, kind)),
        Item::Comment(text) => line.comment = Some(text.trim_end()),
        Item::Newline => lines.push(std::mem::take(&mut line)),
    })?;
    lines.push(line);
    let markers = layout_markers(source, tokens)?;
    for ((_, kind), marked) in lines
        .iter_mut()
        .flat_map(|line| &mut line.tokens)
        .zip(markers)
    {
        if marked {
            *kind = Marker;
        }
    }
    Ok(render_lines(&lines))
}

fn is_continuation_tail((text, kind): Token<'_>) -> bool {
    matches!(kind, Arrow | RuntimeArrow | FatArrow | Assign | Operator)
        || matches!(text, "when" | "decreases" | "else")
        || matches!((text, kind), ("where" | "as" | "guard", Marker))
}

fn render_lines(lines: &[Line<'_>]) -> String {
    let mut out = String::new();
    let mut stack: Vec<OpenDelim> = Vec::new();
    let mut continuation = false;
    let mut blank = false;

    for (line_id, line) in lines.iter().enumerate() {
        let tokens = &line.tokens;
        if tokens.is_empty() && line.comment.is_none() {
            blank = !out.is_empty();
            continue;
        }
        if blank {
            out.push('\n');
            blank = false;
        }
        let purity = purity_arrows(tokens);
        let leading_closers = tokens
            .iter()
            .take_while(|(_, k)| matches!(k, RBrace | RParen | RBracket))
            .count();
        let mut close_indent = None;
        for _ in 0..leading_closers {
            if let Some(open) = stack.pop() {
                close_indent = Some(open.close_indent);
            }
        }
        let base_indent = stack.last().map_or(0, |d| d.child_indent);
        let head_continuation = close_indent.is_none()
            && tokens.first().is_some_and(|&(text, kind)| {
                matches!(kind, Arrow | RuntimeArrow | FatArrow)
                    || matches!(text, "when" | "decreases")
                    || (kind == Marker && text == "where")
                    || purity.first().is_some_and(|&(dash, _)| dash == 0)
            });
        let line_indent = close_indent.unwrap_or(
            base_indent + usize::from(!tokens.is_empty() && (continuation || head_continuation)),
        );
        let indent = INDENT.repeat(line_indent);
        out.push_str(&indent);
        for (i, &(text, kind)) in tokens.iter().enumerate() {
            if i > 0 && needs_space(tokens, i, &purity) {
                out.push(' ');
            }
            if kind == BlockString {
                write_reindented_block_string(text, &indent, &mut out);
            } else {
                out.push_str(text);
            }
        }
        if let Some(comment) = line.comment {
            if !tokens.is_empty() {
                out.push(' ');
            }
            out.push_str(comment);
        }
        out.push('\n');

        // Openers on a single line share one indentation level.
        for &(_, kind) in tokens.iter().skip(leading_closers) {
            match kind {
                LBrace | LParen | LBracket => {
                    let entry = if let Some(top) = stack.last()
                        && top.line_id == line_id
                    {
                        *top
                    } else {
                        let owner = if head_continuation && kind == LBrace {
                            base_indent
                        } else {
                            line_indent
                        };
                        OpenDelim {
                            line_id,
                            close_indent: owner,
                            child_indent: owner + 1,
                        }
                    };
                    stack.push(entry);
                }
                RBrace | RParen | RBracket => {
                    stack.pop();
                }
                _ => {}
            }
        }
        if let Some(&last) = tokens.last() {
            continuation =
                stack.last().is_none_or(|d| d.line_id != line_id) && is_continuation_tail(last);
        }
    }
    out
}

/// Pairs the dash and closing bracket of `-[p]->`, not a subtraction of a list.
fn purity_arrows(tokens: &[Token<'_>]) -> Vec<(usize, usize)> {
    let mut marks = Vec::new();
    let mut brackets = Vec::new();
    for (i, &(_, kind)) in tokens.iter().enumerate() {
        match kind {
            LBracket => brackets.push(i),
            RBracket => {
                if let Some(open) = brackets.pop()
                    && open > 0
                    && tokens[open - 1].0 == "-"
                    && tokens.get(i + 1).is_some_and(|t| t.1 == Arrow)
                {
                    marks.push((open - 1, i));
                }
            }
            _ => {}
        }
    }
    marks
}

fn is_prefix_position(prev: Option<&Token<'_>>) -> bool {
    prev.is_none_or(|&(text, kind)| {
        matches!(
            kind,
            LParen
                | LBracket
                | LBrace
                | Comma
                | Semi
                | Colon
                | Assign
                | Arrow
                | RuntimeArrow
                | FatArrow
                | Operator
                | LevelOpen
        ) || lex::keyword(text)
            || matches!((text, kind), ("guard", Marker))
    })
}

fn needs_space(tokens: &[Token<'_>], i: usize, purity: &[(usize, usize)]) -> bool {
    let (text, prev) = tokens[i - 1];
    let kind = tokens[i].1;
    let before = i.checked_sub(2).map(|n| &tokens[n]);
    if (kind == LBracket && purity.iter().any(|&(dash, _)| dash == i - 1))
        || (kind == Arrow && purity.iter().any(|&(_, close)| close == i - 1))
    {
        return false;
    }
    if matches!(prev, LParen | LBracket | Dot | LevelOpen)
        || matches!(
            kind,
            RParen | RBracket | Comma | Semi | Dot | LevelOpen | LevelClose
        )
    {
        return false;
    }
    if prev == LBrace {
        return kind != RBrace;
    }
    if kind == RBrace {
        return true;
    }
    if prev == Operator && is_prefix_position(before) {
        // `- -1` and `--1` have different operator tokens.
        return kind == Operator;
    }
    if prev == At {
        return false;
    }
    match kind {
        At => {
            tokens.get(i + 1).is_some_and(|t| t.1 == LBracket)
                || !matches!(prev, Word | RParen | RBracket | RBrace)
                || lex::keyword(text)
        }
        Colon => prev == Comma,
        _ if prev == Colon => !before.is_some_and(|t| t.1 == Marker),
        LParen | LBracket => match prev {
            Word => {
                !before.is_some_and(|t| t.1 == Dot)
                    && (lex::keyword(text) || matches!(text, "decreases" | "erased"))
            }
            RParen | RBracket | LevelClose => false,
            _ => true,
        },
        _ => true,
    }
}

fn write_reindented_block_string(raw: &str, target_indent: &str, out: &mut String) {
    let normalized = raw
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n");
    let mut lines = normalized.split('\n');
    out.push_str(lines.next().unwrap().trim_end());
    let closing = lines.next_back().unwrap();
    let (indent, quotes) = closing.split_at(closing.find('"').unwrap());
    // Only the closing delimiter's indent is syntax; all other spaces are data.
    for line in lines {
        out.push('\n');
        if let Some(body) = line.strip_prefix(indent).filter(|body| !body.is_empty()) {
            out.push_str(target_indent);
            out.push_str(body);
        }
    }
    out.push('\n');
    out.push_str(target_indent);
    out.push_str(quotes);
}
