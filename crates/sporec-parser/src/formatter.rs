//! Canonical, comment-preserving source formatter for Spore.
//!
//! Formatting validates syntax with [`crate::parse`] first so syntactically
//! invalid source is never rewritten. Valid source is then formatted from a
//! lossless token-and-trivia stream with canonical 4-space indentation,
//! operator/punctuation spacing, blank-line collapsing, and block-string
//! re-indentation.

use crate::{error::ParseError, lex, span::Span};

const INDENT: &str = "    ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Word,
    Number,
    String,
    BlockString,
    Hole,
    Operator,
    LevelOpen,
    LevelClose,
    At,
    Colon,
    Comma,
    Semi,
    Dot,
    Ellipsis,
    Assign,
    Arrow,
    RuntimeArrow,
    FatArrow,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
}

#[derive(Debug, Clone)]
enum Item<'a> {
    Token { text: &'a str, kind: TokenKind },
    Comment(&'a str),
    Newline,
}

#[derive(Debug, Clone, Copy)]
struct OpenDelim {
    line_id: usize,
    close_indent: usize,
    child_indent: usize,
}

/// Format Spore source text into canonical layout.
///
/// Returns `Err(ParseError)` if `source` does not parse cleanly.
pub fn format(source: &str) -> Result<String, ParseError> {
    let _module = crate::parse(source)?;
    let items = tokenize(source)?;
    let lines = split_lines(&items);
    Ok(render_lines(&lines))
}

fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_part(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn is_symbolic(c: char) -> bool {
    "+-*/%=<>!:&|^?$".contains(c)
}

fn tokenize(source: &str) -> Result<Vec<Item<'_>>, ParseError> {
    let mut pos = 0usize;
    let mut level = false;
    let mut out = Vec::new();
    let bytes = source.as_bytes();

    while pos < source.len() {
        let rest = &source[pos..];
        let ch = rest.chars().next().unwrap();

        if ch == ' ' || ch == '\t' || ch == '\u{000b}' || ch == '\u{000c}' {
            pos += ch.len_utf8();
            continue;
        }
        if ch == '\r' {
            pos += 1;
            if pos < bytes.len() && bytes[pos] == b'\n' {
                pos += 1;
            }
            out.push(Item::Newline);
            continue;
        }
        if is_newline(ch) {
            pos += ch.len_utf8();
            out.push(Item::Newline);
            continue;
        }
        if ch == '#' {
            let start = pos;
            pos += 1;
            while pos < source.len() {
                let c = source[pos..].chars().next().unwrap();
                if is_newline(c) {
                    break;
                }
                pos += c.len_utf8();
            }
            out.push(Item::Comment(source[start..pos].trim_end()));
            continue;
        }

        let start = pos;
        let kind = scan_token(source, &mut pos, &mut level).map_err(|message| ParseError {
            message: message.to_owned(),
            span: Span::new(start, pos),
        })?;
        out.push(Item::Token {
            text: &source[start..pos],
            kind,
        });
    }

    Ok(out)
}

fn scan_token(source: &str, pos: &mut usize, level: &mut bool) -> Result<TokenKind, &'static str> {
    let start = *pos;
    let rest = &source[*pos..];
    let ch = rest.chars().next().unwrap();
    *pos += ch.len_utf8();

    let kind = match ch {
        '@' => {
            if source[*pos..].starts_with('<') {
                *pos += 1;
                *level = true;
                TokenKind::LevelOpen
            } else if source[*pos..].starts_with("{}") {
                *pos += 2;
                TokenKind::Hole
            } else {
                TokenKind::At
            }
        }
        '\\' if source[*pos..].starts_with('/') => {
            *pos += 1;
            TokenKind::Operator
        }
        '>' if *level => {
            *level = false;
            TokenKind::LevelClose
        }
        '~' if source[*pos..].starts_with('>') && !after_prefix_symbolic(source, *pos + 1) => {
            *pos += 1;
            TokenKind::RuntimeArrow
        }
        '~' if (source[*pos..].starts_with('~') || source[*pos..].starts_with('='))
            && !after_prefix_symbolic(source, *pos + 1) =>
        {
            *pos += 1;
            TokenKind::Operator
        }
        '.' if source[*pos..].starts_with("..") => {
            *pos += 2;
            TokenKind::Ellipsis
        }
        '.' => TokenKind::Dot,
        c if is_symbolic(c) => {
            while let Some(next) = source[*pos..].chars().next() {
                if is_symbolic(next) {
                    *pos += next.len_utf8();
                } else {
                    break;
                }
            }
            match &source[start..*pos] {
                ":" => TokenKind::Colon,
                "=" => TokenKind::Assign,
                "->" => TokenKind::Arrow,
                "=>" => TokenKind::FatArrow,
                _ => TokenKind::Operator,
            }
        }
        c if c.is_ascii_digit() => {
            if source[..start].trim_end().ends_with('.') {
                skip_while(source, pos, |c| c.is_ascii_digit());
            } else {
                scan_number(source, start, pos)?;
            }
            TokenKind::Number
        }
        '"' => scan_string(source, pos)?,
        c if c.is_alphabetic() || c == '_' => {
            skip_while(source, pos, is_part);
            let word = &source[start..*pos];
            if !lex::keyword(word)
                && word.chars().all(char::is_alphabetic)
                && source[*pos..].starts_with('"')
            {
                *pos += 1;
                scan_string(source, pos)?
            } else {
                TokenKind::Word
            }
        }
        '(' => TokenKind::LParen,
        ')' => TokenKind::RParen,
        '[' => TokenKind::LBracket,
        ']' => TokenKind::RBracket,
        '{' => TokenKind::LBrace,
        '}' => TokenKind::RBrace,
        ',' => TokenKind::Comma,
        ';' => TokenKind::Semi,
        _ => return Err("invalid token"),
    };

    Ok(kind)
}

fn after_prefix_symbolic(source: &str, idx: usize) -> bool {
    source
        .get(idx..)
        .and_then(|s| s.chars().next())
        .is_some_and(is_symbolic)
}

fn skip_while(source: &str, pos: &mut usize, pred: impl Fn(char) -> bool) {
    while let Some(c) = source[*pos..].chars().next() {
        if pred(c) {
            *pos += c.len_utf8();
        } else {
            break;
        }
    }
}

fn scan_number(source: &str, start: usize, pos: &mut usize) -> Result<(), &'static str> {
    let radix = match source[start..].get(..2) {
        Some("0x") => 16,
        Some("0b") => 2,
        Some("0o") => 8,
        _ => 10,
    };
    if radix != 10 {
        *pos += 1;
        skip_while(source, pos, |c| c == '_');
        if !source[*pos..].starts_with(|c: char| c.is_digit(radix)) {
            return Err("expected digits after radix prefix");
        }
    }
    skip_while(source, pos, |c| c == '_' || c.is_digit(radix));
    if !source[..*pos].ends_with('_')
        && source[*pos..].starts_with('.')
        && source[*pos + 1..].starts_with(|c: char| c.is_ascii_digit())
    {
        if radix != 10 {
            return Err("fractional part on a radix literal");
        }
        *pos += 1;
        skip_while(source, pos, |c| c == '_' || c.is_ascii_digit());
    }
    if radix == 10 && source[*pos..].starts_with(['e', 'E']) {
        let after = &source[*pos + 1..];
        let exp = after.strip_prefix(['+', '-']).unwrap_or(after);
        if exp.starts_with(|c: char| c.is_ascii_digit()) {
            *pos = source.len() - exp.len();
            skip_while(source, pos, |c| c == '_' || c.is_ascii_digit());
        }
    }
    if source[*pos..].starts_with(char::is_alphabetic) {
        skip_while(source, pos, is_part);
    }
    if source[*pos..].starts_with(is_part) {
        return Err("invalid digit or suffix");
    }
    Ok(())
}

fn scan_string(source: &str, pos: &mut usize) -> Result<TokenKind, &'static str> {
    if source[*pos..].starts_with("\"\"") {
        let start = *pos - 1;
        skip_while(source, pos, |c| c == '"');
        let width = *pos - start;
        skip_while(source, pos, |c| matches!(c, ' ' | '\t'));
        if !source[*pos..].starts_with(is_newline) {
            return Err("expected a newline after block quotes");
        }
        while *pos < source.len() {
            if source[*pos..].starts_with("\r\n") {
                *pos += 2;
            } else {
                let c = source[*pos..].chars().next().unwrap();
                *pos += c.len_utf8();
            }
            skip_while(source, pos, |c| matches!(c, ' ' | '\t'));
            if source[*pos..].starts_with("\"\"\"") {
                let at = *pos;
                skip_while(source, pos, |c| c == '"');
                if *pos - at == width {
                    return Ok(TokenKind::BlockString);
                }
            }
            skip_while(source, pos, |c| !is_newline(c));
        }
        Err("unterminated string")
    } else {
        while let Some(c) = source[*pos..].chars().next() {
            *pos += c.len_utf8();
            match c {
                '"' => return Ok(TokenKind::String),
                '\\' => {
                    if let Some(esc) = source[*pos..].chars().next() {
                        *pos += esc.len_utf8();
                    }
                }
                _ => {}
            }
        }
        Err("unterminated string")
    }
}

fn split_lines<'a>(items: &'a [Item<'a>]) -> Vec<Vec<&'a Item<'a>>> {
    let mut lines: Vec<Vec<&'a Item<'a>>> = vec![Vec::new()];
    for item in items {
        if matches!(item, Item::Newline) {
            lines.push(Vec::new());
        } else {
            lines.last_mut().unwrap().push(item);
        }
    }
    // Trim leading and trailing empty lines.
    while lines.first().is_some_and(Vec::is_empty) {
        lines.remove(0);
    }
    while lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}

fn is_open_delim(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket
    )
}

fn is_close_delim(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket
    )
}

fn is_continuation_tail(text: &str, kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Arrow | TokenKind::RuntimeArrow | TokenKind::FatArrow | TokenKind::Assign
    ) || (kind == TokenKind::Operator)
        || (kind == TokenKind::Word
            && matches!(text, "where" | "when" | "decreases" | "as" | "else"))
}

fn is_continuation_head(tokens: &[(&str, TokenKind)]) -> bool {
    let Some(&(text, kind)) = tokens.first() else {
        return false;
    };
    matches!(
        kind,
        TokenKind::Arrow | TokenKind::RuntimeArrow | TokenKind::FatArrow
    ) || (kind == TokenKind::Word && matches!(text, "where" | "when" | "decreases"))
        || (text == "-"
            && kind == TokenKind::Operator
            && detect_purity_arrows(tokens).dash_indices.contains(&0))
}

fn render_lines(lines: &[Vec<&Item<'_>>]) -> String {
    if lines.is_empty() {
        return String::new();
    }

    let mut out = String::new();
    let mut stack: Vec<OpenDelim> = Vec::new();
    let mut continuation = false;
    let mut blank_run = 0usize;

    for (line_id, line) in lines.iter().enumerate() {
        if line.is_empty() {
            blank_run += 1;
            if blank_run == 1 {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;

        let tokens: Vec<(&str, TokenKind)> = line
            .iter()
            .filter_map(|item| match item {
                Item::Token { text, kind } => Some((*text, *kind)),
                _ => None,
            })
            .collect();

        // Count leading closing delimiters that match open delimiters from prior lines.
        let leading_closers = tokens
            .iter()
            .take_while(|(_, kind)| is_close_delim(*kind))
            .count();

        let mut popped_close_indent = None;
        for _ in 0..leading_closers {
            if let Some(open) = stack.pop() {
                popped_close_indent = Some(open.close_indent);
            }
        }

        let base_indent = stack.last().map_or(0, |d| d.child_indent);
        let head_continuation =
            popped_close_indent.is_none() && !tokens.is_empty() && is_continuation_head(&tokens);
        let line_indent = if let Some(indent) = popped_close_indent {
            indent
        } else if !tokens.is_empty() && (continuation || head_continuation) {
            base_indent + 1
        } else {
            base_indent
        };

        let indent_str = INDENT.repeat(line_indent);
        out.push_str(&indent_str);
        format_line_contents(line, &tokens, &indent_str, &mut out);
        out.push('\n');

        // Update delimiter stack for the tokens after leading closers.
        let mut net_opened = 0usize;
        for &(_, kind) in tokens.iter().skip(leading_closers) {
            if is_open_delim(kind) {
                let entry = if let Some(top) = stack.last()
                    && top.line_id == line_id
                {
                    *top
                } else {
                    let owner_indent = if head_continuation && kind == TokenKind::LBrace {
                        base_indent
                    } else {
                        line_indent
                    };
                    OpenDelim {
                        line_id,
                        close_indent: owner_indent,
                        child_indent: owner_indent + 1,
                    }
                };
                stack.push(entry);
                net_opened += 1;
            } else if is_close_delim(kind)
                && let Some(popped) = stack.pop()
                && popped.line_id == line_id
            {
                net_opened = net_opened.saturating_sub(1);
            }
        }

        if let Some(&(last_text, last_kind)) = tokens.last() {
            continuation = net_opened == 0 && is_continuation_tail(last_text, last_kind);
        }
    }

    out
}

fn format_line_contents(
    line: &[&Item<'_>],
    tokens: &[(&str, TokenKind)],
    indent_str: &str,
    out: &mut String,
) {
    let purity_dashes = detect_purity_arrows(tokens);
    let mut tok_idx = 0usize;

    for (pos, item) in line.iter().enumerate() {
        match item {
            Item::Comment(text) => {
                if pos > 0 {
                    out.push(' ');
                }
                out.push_str(text);
            }
            Item::Token { text, kind } => {
                if tok_idx > 0 {
                    let prev = tokens[tok_idx - 1];
                    let prev_prev = tok_idx.checked_sub(2).map(|i| tokens[i]);
                    let next = tokens.get(tok_idx + 1).copied();
                    if needs_space(
                        prev_prev,
                        prev,
                        (*text, *kind),
                        next,
                        &purity_dashes,
                        tok_idx,
                    ) {
                        out.push(' ');
                    }
                }
                if *kind == TokenKind::BlockString {
                    write_reindented_block_string(text, indent_str, out);
                } else {
                    out.push_str(text);
                }
                tok_idx += 1;
            }
            Item::Newline => {}
        }
    }
}

/// Identifies token indices of `-` and matching `]` belonging to purity arrows `-[...]->`.
#[derive(Default)]
struct PurityArrowMarks {
    dash_indices: Vec<usize>,
    close_bracket_indices: Vec<usize>,
}

fn detect_purity_arrows(tokens: &[(&str, TokenKind)]) -> PurityArrowMarks {
    let mut marks = PurityArrowMarks::default();
    let mut i = 0;
    while i + 2 < tokens.len() {
        if tokens[i] == ("-", TokenKind::Operator) && tokens[i + 1].1 == TokenKind::LBracket {
            let mut depth = 0usize;
            let mut j = i + 1;
            while j < tokens.len() {
                match tokens[j].1 {
                    TokenKind::LBracket => depth += 1,
                    TokenKind::RBracket => {
                        depth -= 1;
                        if depth == 0 {
                            if tokens.get(j + 1).is_some_and(|t| t.1 == TokenKind::Arrow) {
                                marks.dash_indices.push(i);
                                marks.close_bracket_indices.push(j);
                            }
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
        }
        i += 1;
    }
    marks
}

fn is_prefix_position(prev: Option<(&str, TokenKind)>) -> bool {
    match prev {
        None => true,
        Some((text, kind)) => match kind {
            TokenKind::LParen
            | TokenKind::LBracket
            | TokenKind::LBrace
            | TokenKind::Comma
            | TokenKind::Semi
            | TokenKind::Colon
            | TokenKind::Assign
            | TokenKind::Arrow
            | TokenKind::RuntimeArrow
            | TokenKind::FatArrow
            | TokenKind::Operator
            | TokenKind::LevelOpen => true,
            TokenKind::Word => lex::keyword(text),
            _ => false,
        },
    }
}

fn is_fixity_keyword(text: &str) -> bool {
    matches!(text, "prefix" | "infix" | "infixl" | "infixr")
}

fn is_space_before_paren_word(text: &str) -> bool {
    lex::keyword(text) && text != "pub" || text == "decreases" || text == "erased"
}

fn is_space_before_bracket_word(text: &str) -> bool {
    lex::keyword(text) || text == "decreases" || text == "erased"
}

fn needs_space(
    prev_prev: Option<(&str, TokenKind)>,
    prev: (&str, TokenKind),
    curr: (&str, TokenKind),
    next: Option<(&str, TokenKind)>,
    purity: &PurityArrowMarks,
    curr_idx: usize,
) -> bool {
    let (p_text, p_kind) = prev;
    let (c_text, c_kind) = curr;
    let prev_idx = curr_idx - 1;

    // Purity arrow: `-[p]->` has no spaces between `-`/`[` or `]`/`->`.
    if c_kind == TokenKind::LBracket && purity.dash_indices.contains(&prev_idx) {
        return false;
    }
    if c_kind == TokenKind::Arrow && purity.close_bracket_indices.contains(&prev_idx) {
        return false;
    }

    // Never insert space after opening delimiters or before closing delimiters (except `{ ... }`).
    if matches!(
        p_kind,
        TokenKind::LParen | TokenKind::LBracket | TokenKind::Dot | TokenKind::LevelOpen
    ) {
        return false;
    }
    if matches!(
        c_kind,
        TokenKind::RParen
            | TokenKind::RBracket
            | TokenKind::Comma
            | TokenKind::Semi
            | TokenKind::Dot
            | TokenKind::LevelOpen
            | TokenKind::LevelClose
    ) {
        return false;
    }

    // Single-line braces: `{}` has no space inside; `{ x }` has spaces inside.
    if p_kind == TokenKind::LBrace {
        return c_kind != TokenKind::RBrace;
    }
    if c_kind == TokenKind::RBrace {
        return true;
    }

    // Prefix unary operator (e.g. `-1`, `-x`, `+A`, `-B`, `!ok`).
    if p_kind == TokenKind::Operator && is_prefix_position(prev_prev) {
        return false;
    }

    // `@` rules:
    // - Never space after `@` (`@doc`, `@i`, `@(i, j)`, `@[i = 0 => a]`, `p@i`).
    if p_kind == TokenKind::At {
        return false;
    }
    // - Before `@`: boundary `@[...]` has a space after an expression;
    //   dimension projection `p@i` / `(@i => ...)@1` has NO space after an expression atom.
    if c_kind == TokenKind::At {
        let next_is_boundary = next.is_some_and(|n| n.1 == TokenKind::LBracket);
        if !next_is_boundary
            && matches!(
                p_kind,
                TokenKind::Word | TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace
            )
            && !(p_kind == TokenKind::Word && lex::keyword(p_text))
        {
            return false;
        }
        return true;
    }

    // `:` rules:
    // - `prefix:70`, `infixl:60`, etc.: no space before or after `:`.
    if c_kind == TokenKind::Colon {
        return p_kind == TokenKind::Comma;
    }
    if p_kind == TokenKind::Colon {
        if prev_prev.is_some_and(|(t, k)| k == TokenKind::Word && is_fixity_keyword(t)) {
            return false;
        }
        return true;
    }

    // Call / generic / `pub(scope)` / member-attribute `@doc.module(...)` adjacency before `(` and `[`.
    if c_kind == TokenKind::LParen {
        return match p_kind {
            TokenKind::Word => {
                !prev_prev.is_some_and(|(_, k)| k == TokenKind::Dot)
                    && is_space_before_paren_word(p_text)
            }
            TokenKind::RParen | TokenKind::RBracket | TokenKind::LevelClose => false,
            _ => true,
        };
    }
    if c_kind == TokenKind::LBracket {
        return match p_kind {
            TokenKind::Word => {
                !prev_prev.is_some_and(|(_, k)| k == TokenKind::Dot)
                    && is_space_before_bracket_word(p_text)
            }
            TokenKind::RParen | TokenKind::RBracket | TokenKind::LevelClose => false,
            _ => true,
        };
    }

    // Everything else (words, numbers, strings, operators, arrows, `{`, `,`, `;`, `...`).
    let _ = c_text;
    true
}

fn write_reindented_block_string(raw: &str, target_indent: &str, out: &mut String) {
    let lines: Vec<&str> = raw.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    if lines.len() <= 1 {
        out.push_str(raw);
        return;
    }
    let closing = lines.last().copied().unwrap_or("");
    let old_indent_len = closing.len() - closing.trim_start_matches([' ', '\t']).len();
    let old_indent = &closing[..old_indent_len];

    out.push_str(lines[0].trim_end());
    for line in &lines[1..lines.len() - 1] {
        out.push('\n');
        if line.trim().is_empty() {
            continue;
        }
        let body = line.strip_prefix(old_indent).unwrap_or(line);
        out.push_str(target_indent);
        out.push_str(body.trim_end());
    }
    out.push('\n');
    out.push_str(target_indent);
    out.push_str(closing.trim());
}
