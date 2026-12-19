//! Scan the next edition independently of the bootstrap keyword and numeric
//! tables. In particular an integer token does not have a machine word limit.
use crate::{error::ParseError, lexer::Span};

pub(super) fn keyword(s: &str) -> bool {
    matches!(
        s,
        "type"
            | "module"
            | "cases"
            | "case"
            | "let"
            | "static"
            | "fn"
            | "field"
            | "method"
            | "axiom"
            | "primitive"
            | "pub"
            | "when"
            | "await"
            | "if"
            | "else"
            | "match"
            | "import"
            | "property"
            | "where"
            | "as"
            | "prefix"
            | "infix"
            | "infixl"
            | "infixr"
    )
}
pub(super) fn ident(s: &str) -> bool {
    !keyword(s)
        && s != "_"
        && !s.contains('"')
        && s.starts_with(|c: char| c == '_' || c.is_alphabetic())
}
fn part(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}
fn symbolic(c: char) -> bool {
    "+-*/%=<>!:&|^?$".contains(c)
}
pub(super) fn operator(token: &str) -> bool {
    matches!(token, "~=" | "~~" | "<:")
        || (!token.is_empty()
            && token.chars().all(symbolic)
            && !matches!(token, "->" | "=>" | "=" | ":" | ":>" | "?"))
}
fn newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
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
            self.skip(part)
        }
        if self.rest().starts_with(part) {
            return Err("invalid digit or suffix");
        }
        Ok(())
    }
    fn string(&mut self) -> Result<(), &'static str> {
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
                        .any(|s: &&str| !s.trim().is_empty() && !s.starts_with(indent))
                    {
                        return Err("block string line does not match closing indentation");
                    }
                    return Ok(());
                }
                self.skip(|c| !newline(c));
                lines.push(&self.s[line..self.pos]);
            }
        } else {
            while let Some(c) = self.next() {
                match c {
                    '"' => return Ok(()),
                    '\\' => {
                        self.next();
                    }
                    _ => {}
                }
            }
        }
        Err("unterminated string")
    }
    fn token(&mut self, start: usize, level: &mut bool) -> Result<(), &'static str> {
        let c = self.next().unwrap();
        match c {
            '@' => {
                if self.take("<") {
                    *level = true;
                } else {
                    self.take("{}");
                }
            }
            '\\' if self.take("/") => {}
            '>' if *level => *level = false,
            '~' if (self.take("~") || self.take("=") || self.take(">"))
                && !self.rest().starts_with(symbolic) => {}
            '.' if self.take("..") => {}
            c if symbolic(c) => self.skip(symbolic),
            c if c.is_ascii_digit() && self.s[..start].trim_end().ends_with('.') => {
                self.skip(|c| c.is_ascii_digit())
            }
            c if c.is_ascii_digit() => self.number(start)?,
            '"' => self.string()?,
            c if c.is_alphabetic() || c == '_' => {
                self.skip(part);
                let word = &self.s[start..self.pos];
                if !keyword(word) && word.chars().all(char::is_alphabetic) && self.take("\"") {
                    self.string()?;
                }
            }
            '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.' => {}
            _ => return Err("invalid token"),
        }
        Ok(())
    }
}

pub(super) fn scan(s: &str) -> Result<Vec<Span>, ParseError> {
    let mut scanner = Scanner { s, pos: 0 };
    let mut tokens = vec![];
    let mut level = false;
    loop {
        scanner.skip(char::is_whitespace);
        if scanner.take("#") {
            scanner.skip(|c| !newline(c));
            continue;
        }
        let start = scanner.pos;
        if scanner.rest().is_empty() {
            tokens.push(Span::new(start, start));
            return Ok(tokens);
        }
        if let Err(message) = scanner.token(start, &mut level) {
            return Err(ParseError {
                message: message.to_owned(),
                span: Span::new(start, scanner.pos),
            });
        }
        tokens.push(Span::new(start, scanner.pos));
    }
}
