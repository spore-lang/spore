//! Scan the next edition independently of the bootstrap keyword and numeric
//! tables. In particular an integer token does not have a machine word limit.
use crate::{error::ParseError, span::Span};

/// Reserved in every position, including ordinary string prefixes.
pub const HARD_KEYWORDS: &[&str] = &[
    "await", "else", "field", "fn", "if", "import", "let", "match", "method", "module", "property",
    "static", "type", "when",
];

/// Recognized by the parser only in their respective productions.
pub const CONTEXTUAL_KEYWORDS: &[&str] = &[
    "as",
    "axiom",
    "cases",
    "decreases",
    "erased",
    "extern",
    "infix",
    "infixl",
    "infixr",
    "open",
    "overload",
    "prefix",
    "primitive",
    "pub",
    "refines",
    "super",
    "task",
    "where",
];

pub(crate) fn keyword(s: &str) -> bool {
    HARD_KEYWORDS.contains(&s)
}
pub(crate) fn ident(s: &str) -> bool {
    !keyword(s)
        && s != "_"
        && !s.contains('"')
        && s.starts_with(|c: char| c == '_' || c.is_alphabetic())
}
pub fn is_identifier_part(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}
fn symbolic(c: char) -> bool {
    "+-*/%=<>!:&|^?$".contains(c)
}
pub(crate) fn operator(token: &str) -> bool {
    matches!(token, "~=" | "~~" | "<:")
        || (!token.is_empty()
            && token.chars().all(symbolic)
            && !matches!(token, "->" | "=>" | "=" | ":" | ":>" | "?"))
}
fn newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

pub(crate) fn lines(text: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(newline) {
        lines.push((text.len() - rest.len(), &rest[..i]));
        let end = &rest[i..];
        rest = end
            .strip_prefix("\r\n")
            .unwrap_or_else(|| &end[end.chars().next().unwrap().len_utf8()..]);
    }
    lines.push((text.len() - rest.len(), rest));
    lines
}

/// Decode a lexed block literal. Each callback receives the byte offset of a
/// content line after stripping the closing indentation, relative to the token.
pub fn block_string(literal: &str, mut line_offset: impl FnMut(usize)) -> String {
    let mut body = lines(literal);
    let indent = body.pop().unwrap().1.trim_end_matches('"');
    let mut text = String::new();
    for (i, (offset, line)) in body.into_iter().skip(1).enumerate() {
        let value = line.strip_prefix(indent).unwrap_or("");
        line_offset(offset + line.len() - value.len());
        if i > 0 {
            text.push('\n');
        }
        text.push_str(value);
    }
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Word,
    Marker,
    Number,
    Quoted,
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

pub(crate) enum Item<'a> {
    Token { text: &'a str, kind: TokenKind },
    Comment(&'a str),
    Newline,
}

struct Scanner<'s> {
    s: &'s str,
    pos: usize,
}

impl<'s> Scanner<'s> {
    fn rest(&self) -> &'s str {
        &self.s[self.pos..]
    }
    fn next(&mut self) -> Option<char> {
        let c = self.rest().chars().next()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn skip(&mut self, f: impl Fn(char) -> bool) {
        self.pos += self.rest().find(|c| !f(c)).unwrap_or(self.rest().len());
    }
    fn take(&mut self, s: &str) -> bool {
        if !self.rest().starts_with(s) {
            return false;
        }
        self.pos += s.len();
        true
    }
    fn number(&mut self, start: usize) -> Result<(), &'static str> {
        let radix = match self.s[start..].get(..2) {
            Some("0x") => 16,
            Some("0b") => 2,
            Some("0o") => 8,
            _ => 10,
        };
        if radix != 10 {
            self.pos += 1;
            self.skip(|c| c == '_');
            if !self.rest().starts_with(|c: char| c.is_digit(radix)) {
                return Err("expected digits after radix prefix");
            }
        }
        self.skip(|c| c == '_' || c.is_digit(radix));
        if !self.s[..self.pos].ends_with('_')
            && self.rest().starts_with('.')
            && self.rest()[1..].starts_with(|c: char| c.is_ascii_digit())
        {
            if radix != 10 {
                return Err("fractional part on a radix literal");
            }
            self.pos += 1;
            self.skip(|c| c == '_' || c.is_ascii_digit());
        }
        if radix == 10 && self.rest().starts_with(['e', 'E']) {
            let exp = self.rest()[1..]
                .strip_prefix(['+', '-'])
                .unwrap_or(&self.rest()[1..]);
            if exp.starts_with(|c: char| c.is_ascii_digit()) {
                self.pos = self.s.len() - exp.len();
                self.skip(|c| c == '_' || c.is_ascii_digit());
            }
        }
        if self.rest().starts_with(char::is_alphabetic) {
            self.skip(is_identifier_part)
        }
        if self.rest().starts_with(is_identifier_part) {
            return Err("invalid digit or suffix");
        }
        Ok(())
    }
    fn string(&mut self) -> Result<TokenKind, &'static str> {
        if self.rest().starts_with("\"\"") {
            let start = self.pos - 1;
            self.skip(|c| c == '"');
            let width = self.pos - start;
            self.skip(|c| matches!(c, ' ' | '\t'));
            if !self.rest().starts_with(newline) {
                return Err("expected a newline after block quotes");
            }
            let mut lines = Vec::new();
            while !self.rest().is_empty() {
                if !self.take("\r\n") {
                    self.next();
                }
                let line = self.pos;
                self.skip(|c| matches!(c, ' ' | '\t'));
                if self.rest().starts_with("\"\"\"") {
                    let indent = &self.s[line..self.pos];
                    let at = self.pos;
                    self.skip(|c| c == '"');
                    if self.pos - at != width {
                        self.skip(|c| !newline(c));
                        lines.push(&self.s[line..self.pos]);
                        continue;
                    }
                    if lines
                        .iter()
                        .any(|s: &&str| !s.starts_with(indent) && !indent.starts_with(*s))
                    {
                        return Err("block string line does not match closing indentation");
                    }
                    return Ok(TokenKind::BlockString);
                }
                self.skip(|c| !newline(c));
                lines.push(&self.s[line..self.pos]);
            }
        } else {
            while let Some(c) = self.next() {
                match c {
                    '"' => return Ok(TokenKind::Quoted),
                    '\\' => {
                        self.next();
                    }
                    _ => {}
                }
            }
        }
        Err("unterminated string")
    }
    fn token(&mut self, start: usize, level: &mut bool) -> Result<TokenKind, &'static str> {
        use TokenKind::*;
        Ok(match self.next().unwrap() {
            '@' if self.take("<") => {
                *level = true;
                LevelOpen
            }
            '@' if self.take("{}") => Hole,
            '@' => At,
            '\\' if self.take("/") => Operator,
            '>' if *level => {
                *level = false;
                LevelClose
            }
            '~' if (self.take("~") || self.take("=") || self.take(">"))
                && !self.rest().starts_with(symbolic) =>
            {
                if self.s[..self.pos].ends_with('>') {
                    RuntimeArrow
                } else {
                    Operator
                }
            }
            '.' if self.take("..") => Ellipsis,
            c if symbolic(c) => {
                self.skip(symbolic);
                match &self.s[start..self.pos] {
                    ":" => Colon,
                    "=" => Assign,
                    "->" => Arrow,
                    "=>" => FatArrow,
                    _ => Operator,
                }
            }
            c if c.is_ascii_digit() => {
                if self.s[..start].trim_end().ends_with('.') {
                    self.skip(|c| c.is_ascii_digit());
                } else {
                    self.number(start)?;
                }
                Number
            }
            '"' => self.string()?,
            c if c.is_alphabetic() || c == '_' => {
                self.skip(is_identifier_part);
                let word = &self.s[start..self.pos];
                if !keyword(word)
                    && word.chars().all(char::is_alphabetic)
                    && !self.rest().starts_with("\"\"\"")
                    && self.take("\"")
                {
                    self.string()?
                } else {
                    Word
                }
            }
            '(' => LParen,
            ')' => RParen,
            '[' => LBracket,
            ']' => RBracket,
            '{' => LBrace,
            '}' => RBrace,
            ',' => Comma,
            ';' => Semi,
            '.' => Dot,
            _ => return Err("invalid token"),
        })
    }
}

pub(crate) fn scan<'s>(
    s: &'s str,
    mut emit: impl FnMut(Item<'s>),
) -> Result<Vec<Span>, ParseError> {
    let mut scanner = Scanner { s, pos: 0 };
    let mut tokens = vec![];
    let mut level = false;
    loop {
        scanner.skip(|c| c.is_whitespace() && !newline(c));
        let start = scanner.pos;
        if scanner.rest().starts_with(newline) {
            if !scanner.take("\r\n") {
                scanner.next();
            }
            emit(Item::Newline);
            continue;
        }
        if scanner.take("#") {
            scanner.skip(|c| !newline(c));
            emit(Item::Comment(&s[start..scanner.pos]));
            continue;
        }
        if scanner.rest().is_empty() {
            tokens.push(Span::new(start, start));
            return Ok(tokens);
        }
        let kind = scanner
            .token(start, &mut level)
            .map_err(|message| ParseError {
                message: message.to_owned(),
                span: Span::new(start, scanner.pos),
                help: None,
            })?;
        emit(Item::Token {
            text: &s[start..scanner.pos],
            kind,
        });
        tokens.push(Span::new(start, scanner.pos));
    }
}
