use crate::ast::*;
use crate::error::ParseError;
use crate::lex;
use crate::span::Span;
use std::collections::BTreeMap;

mod declarations;
pub mod documentation;
mod expressions;
mod patterns;

type Result<T> = std::result::Result<T, ParseError>;

// Delimiters are paired iteratively. Grammar recursion (including bare
// arrows, prefixes and pattern heads) may exceed a small worker stack.
fn descend<A>(parse: impl FnOnce() -> A) -> A {
    stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, parse)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Full,
    Header,
    Target,
    Control,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Module,
    Type,
    Block,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Binders {
    Type,
    Function,
    Judgment,
}

pub fn parse(source: &str) -> Result<Module> {
    parser(source, lex::scan(source, |_| {})?)?.module()
}

/// An edit must be one complete expression. Group it so infix precedence and
/// trailing comments cannot change the surrounding program.
pub fn fill_expression(source: &str) -> Result<String> {
    let mut p = parser(source, lex::scan(source, |_| {})?)?;
    for (i, &span) in p.tokens.iter().enumerate() {
        if matches!(p.at(i), "@{}" | "import") || p.source_modifier(i) != Source::Ordinary {
            return Err(ParseError {
                span,
                message: "a fill cannot add holes, assumptions or imports".into(),
                help: None,
            });
        }
    }
    p.full()?;
    if !p.text().is_empty() {
        return Err(p.error("expected one complete expression"));
    }
    let end = p.tokens[p.pos - 1].end;
    Ok(format!("({})", &source[..end]))
}

/// Formatting needs to distinguish clause and fixity markers from names,
/// even when a comment or line break splits a declaration.
pub(crate) fn layout_markers(source: &str, tokens: Vec<Span>) -> Result<Vec<bool>> {
    let mut p = parser(source, tokens)?;
    p.markers.resize(p.tokens.len(), false);
    p.module()?;
    Ok(p.markers)
}

fn parser(source: &str, tokens: Vec<Span>) -> Result<Parser<'_>> {
    let mut mate = vec![0; tokens.len()];
    let mut pending = vec![];
    for (i, &span) in tokens.iter().enumerate() {
        let text = &source[span.start..span.end];
        match text {
            "(" | "[" | "{" => pending.push((
                i,
                match text {
                    "(" => ")",
                    "[" => "]",
                    _ => "}",
                },
            )),
            ")" | "]" | "}" => {
                if let Some((j, expected)) = pending.pop()
                    && expected == text
                {
                    mate[j] = i;
                } else {
                    return Err(ParseError {
                        span,
                        message: "unmatched closing delimiter".into(),
                        help: None,
                    });
                }
            }
            _ => {}
        }
    }
    if let Some((i, expected)) = pending.pop() {
        return Err(ParseError {
            span: tokens[i],
            message: format!("missing '{expected}'"),
            help: None,
        });
    }
    Ok(Parser {
        source,
        docs: None,
        markers: vec![],
        tokens,
        mate,
        pos: 0,
        fixities: BTreeMap::new(),
        conflict: None,
    })
}

struct Parser<'s> {
    source: &'s str,
    tokens: Vec<Span>,
    docs: Option<documentation::Locations>,
    markers: Vec<bool>,
    mate: Vec<usize>,
    pos: usize,
    fixities: BTreeMap<(String, bool), (Fixity, Priority)>,
    conflict: Option<Located<String>>,
}
impl<'s> Parser<'s> {
    fn module(&mut self) -> Result<Module> {
        if self.doc("module") {
            self.attribute(true)?;
        }
        Ok(Module {
            items: self.items(Scope::Module, "")?,
            conflict: self.conflict.take(),
        })
    }
    fn at(&self, i: usize) -> &'s str {
        let Some(s) = self.tokens.get(i) else {
            return "";
        };
        &self.source[s.start..s.end]
    }
    fn text(&self) -> &'s str {
        self.at(self.pos)
    }
    fn ahead(&self, n: usize) -> &'s str {
        self.at(self.pos + n)
    }
    fn span(&self) -> Span {
        self.tokens[self.pos]
    }
    fn since(&self, start: usize) -> Span {
        Span::new(start, self.tokens[self.pos.saturating_sub(1)].end)
    }
    fn bump(&mut self) -> &'s str {
        let text = self.text();
        if !text.is_empty() {
            self.pos += 1;
        }
        text
    }
    fn bump_marker(&mut self) {
        if let Some(marker) = self.markers.get_mut(self.pos) {
            *marker = true;
        }
        self.bump();
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.text() == s {
            self.bump();
            true
        } else {
            false
        }
    }
    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError {
            span: self.span(),
            message: message.into(),
            help: None,
        }
    }
    fn need(&mut self, s: &str) -> Result<()> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(self.error(format!("expected '{s}', found '{}'", self.text())))
        }
    }
    fn adjacent(&self) -> bool {
        self.pos > 0 && self.tokens[self.pos - 1].end == self.span().start
    }
    fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Option<T> {
        let mark = self.pos;
        let previous = self.conflict.clone();
        match f(self) {
            Ok(v) => Some(v),
            Err(_) => {
                self.pos = mark;
                self.conflict = previous;
                None
            }
        }
    }
    fn name(&mut self) -> Result<String> {
        if lex::ident(self.text()) {
            Ok(self.bump().to_owned())
        } else {
            let err = self.error("expected an identifier");
            if lex::keyword(self.text()) {
                Err(err.with_help(format!(
                    "`{}` is a reserved keyword and cannot be used as an identifier",
                    self.text()
                )))
            } else {
                Err(err)
            }
        }
    }
    fn located_name(&mut self) -> Result<Located<String>> {
        let span = self.span();
        Ok(Located {
            node: self.name()?,
            span,
        })
    }
    fn param_name(&mut self) -> Result<String> {
        if self.eat("_") {
            Ok("_".into())
        } else {
            self.name()
        }
    }
    fn natural(&mut self) -> Result<String> {
        if self.text().is_empty() || !self.text().bytes().all(|c| c.is_ascii_digit()) {
            return Err(self.error("expected a decimal natural number"));
        }
        Ok(self.bump().into())
    }
    fn list<T>(
        &mut self,
        end: &str,
        nonempty: bool,
        mut f: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut result = vec![];
        if !nonempty && self.eat(end) {
            return Ok(result);
        }
        loop {
            result.push(f(self)?);
            if self.eat(end) {
                break;
            }
            self.need(",")?;
            if self.eat(end) {
                break;
            }
        }
        Ok(result)
    }
    fn levels(&mut self) -> Result<Vec<Level>> {
        if self.eat("@<") {
            self.list(">", true, Self::level)
        } else {
            Ok(vec![])
        }
    }
    fn level(&mut self) -> Result<Level> {
        let mut xs = vec![];
        loop {
            let mut atom = if self.eat("(") {
                let l = self.level()?;
                self.need(")")?;
                l
            } else if self.text().starts_with(|c: char| c.is_ascii_digit()) {
                Level::Number(self.natural()?)
            } else {
                Level::Var(self.param_name()?)
            };
            while self.eat("+") {
                atom = Level::Add(Box::new(atom), self.natural()?)
            }
            xs.push(atom);
            if !self.eat("\\/") {
                break;
            }
        }
        Ok(if xs.len() == 1 {
            xs.remove(0)
        } else {
            Level::Join(xs)
        })
    }
    fn level_params(&mut self) -> Result<Vec<String>> {
        if self.eat("@<") {
            self.list(">", true, Self::name)
        } else {
            Ok(vec![])
        }
    }
    fn generics(&mut self, binders: Binders) -> Result<Vec<Param>> {
        if !self.eat("[") {
            return Ok(vec![]);
        }
        self.list("]", true, |p| {
            let start = p.span().start;
            let variance = if binders == Binders::Type && p.eat("+") {
                1
            } else if binders == Binders::Type && p.eat("-") {
                -1
            } else {
                0
            };
            let erased = binders == Binders::Function && p.erased();
            let mut param = Param::bare(p.name()?, None);
            param.variance = variance;
            param.erased = erased;
            p.constraint(&mut param, false)?;
            param.name.span = p.since(start);
            Ok(param)
        })
    }
    fn erased(&mut self) -> bool {
        (matches!(self.ahead(1), "field" | "_") || lex::ident(self.ahead(1))) && self.eat("erased")
    }
    fn constraint(&mut self, p: &mut Param, required: bool) -> Result<()> {
        p.upper = self.eat("<:");
        if p.upper || self.eat(":") {
            p.ty = Some(self.full()?);
        } else if required {
            return Err(self.error("expected a parameter constraint"));
        }
        Ok(())
    }
    fn param(&mut self, required: bool) -> Result<Param> {
        let start = self.span().start;
        let erased = self.erased();
        let mut param = Param::bare(self.param_name()?, None);
        param.erased = erased;
        if param.name.node != "_" {
            param.generics = self.generics(Binders::Function)?
        }
        self.constraint(&mut param, required)?;
        param.name.span = self.since(start);
        Ok(param)
    }
    fn params(&mut self) -> Result<Vec<Param>> {
        self.need("(")?;
        self.list(")", false, |p| p.param(true))
    }
    fn source_modifier(&self, i: usize) -> Source {
        match (self.at(i), self.at(i + 1)) {
            ("extern", "fn") => Source::Extern,
            ("axiom", "fn" | "static") => Source::Axiom,
            ("primitive", "type" | "fn" | "static") => Source::Primitive,
            _ => Source::Ordinary,
        }
    }
    // The colon alone also starts a membership judgment, even in `prefix: 70;`.
    fn operator_head(&self, i: usize) -> Option<(Fixity, &'s str)> {
        let role = match self.at(i) {
            "prefix" => Fixity::Prefix,
            "infix" => Fixity::NonAssoc,
            "infixl" => Fixity::Left,
            "infixr" => Fixity::Right,
            _ => return None,
        };
        if self.at(i + 1) != ":" || !self.at(i + 2).bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let symbol = self.at(i + 3).strip_prefix('"')?.strip_suffix('"')?;
        lex::operator(symbol).then_some((role, symbol))
    }
    fn scope<T>(&mut self, body: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let saved = self.fixities.clone();
        let mut i = self.pos;
        // Fixity declarations cover the entire scope, including earlier uses.
        while !matches!(self.at(i), "}" | "") {
            if let Some((role, s)) = self.operator_head(i) {
                self.fixities.insert(
                    (s.into(), role == Fixity::Prefix),
                    (role, Priority::new(self.at(i + 2))),
                );
            }
            i = self.mate[i].max(i) + 1;
        }
        let value = body(self);
        self.fixities = saved;
        value
    }
}
