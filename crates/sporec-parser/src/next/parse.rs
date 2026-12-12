use super::*;
use crate::{
    error::ParseError,
    lexer::{Lexer, Token},
};

type Result<T> = std::result::Result<T, ParseError>;
pub fn parse(source: &str) -> Result<Module> {
    let tokens = Lexer::new(source).next_tokens().map_err(|errors| {
        let e = &errors[0];
        ParseError {
            message: e.message.clone(),
            span: e.span,
        }
    })?;
    Parser {
        source,
        tokens,
        pos: 0,
    }
    .module()
}
struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Spanned<Token>>,
    pos: usize,
}
impl<'a> Parser<'a> {
    fn span(&self) -> Span {
        self.tokens[self.pos].span
    }
    fn end(&self) -> usize {
        self.tokens[self.pos - 1].span.end
    }
    fn text(&self) -> &'a str {
        let s = self.span();
        &self.source[s.start..s.end.min(self.source.len())]
    }
    fn eat(&mut self, w: &str) -> bool {
        if self.text() == w {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn error(&self, message: impl Into<String>) -> ParseError {
        let mut span = self.span();
        span.end = span.end.min(self.source.len());
        ParseError {
            message: message.into(),
            span,
        }
    }
    fn need(&mut self, w: &str) -> Result<()> {
        if !self.eat(w) {
            return Err(self.error(format!("expected '{w}', found '{}'", self.text())));
        }
        Ok(())
    }
    fn name(&mut self) -> Result<String> {
        let value = self.text();
        if !value.starts_with(|c: char| c.is_alphabetic() || c == '_')
            || matches!(
                value,
                "fn" | "let"
                    | "if"
                    | "else"
                    | "match"
                    | "type"
                    | "static"
                    | "true"
                    | "false"
                    | "_"
                    | "module"
                    | "cases"
                    | "case"
                    | "field"
                    | "method"
                    | "axiom"
                    | "primitive"
                    | "pub"
                    | "when"
                    | "prefix"
                    | "infix"
                    | "infixl"
                    | "infixr"
            )
        {
            return Err(self.error("expected a name"));
        }
        self.pos += 1;
        Ok(value.into())
    }
    fn param_name(&mut self) -> Result<String> {
        if self.eat("_") {
            Ok("_".into())
        } else {
            self.name()
        }
    }
    fn list<T>(
        &mut self,
        close: &str,
        mut item: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut items = vec![];
        while !self.eat(close) {
            items.push(item(self)?);
            if self.eat(close) {
                break;
            }
            self.need(",")?;
        }
        Ok(items)
    }
    fn binders(&mut self, kind: Option<&str>) -> Result<Vec<String>> {
        if !self.eat("[") {
            return Ok(vec![]);
        }
        let mut names = BTreeSet::new();
        let xs = self.list("]", |p| {
            let n = p.name()?;
            if !names.insert(n.clone()) {
                return Err(p.error("duplicate binder"));
            }
            p.need(":")?;
            if let Some(k) = kind {
                p.need(k)?;
            } else {
                p.name()?;
            }
            Ok(n)
        })?;
        if xs.is_empty() {
            return Err(self.error("empty implicit parameter list"));
        }
        Ok(xs)
    }
    fn params(&mut self) -> Result<Params> {
        self.need("(")?;
        let mut seen = BTreeSet::new();
        self.list(")", |p| {
            let n = p.param_name()?;
            if n != "_" && !seen.insert(n.clone()) {
                return Err(p.error("duplicate parameter"));
            }
            p.need(":")?;
            Ok((n, p.ty()?))
        })
    }
    fn label(&mut self) -> Result<Label> {
        let mut name = self.name()?;
        while self.eat(".") {
            name.push('.');
            name.push_str(&self.name()?);
        }
        let args = if self.eat("[") {
            let args = self.list("]", |p| {
                let name = p.name()?;
                if p.eat("(") {
                    p.need(")")?;
                    Ok(Index::Call(name))
                } else {
                    Ok(Index::Name(name))
                }
            })?;
            if args.is_empty() {
                return Err(self.error("expected an instance argument"));
            }
            args
        } else {
            vec![]
        };
        Ok(Label { name, args })
    }
    fn arrow(&mut self) -> Result<Option<Vec<Spanned<Label>>>> {
        if self.eat("->") {
            return Ok(Some(vec![]));
        }
        if !self.eat("-") {
            return Ok(None);
        }
        if self.span().start != self.end() {
            return Err(self.error("expected adjacent '-['"));
        }
        self.need("[")?;
        let labels = self.list("]", |p| {
            let start = p.span().start;
            let label = p.label()?;
            Ok(Spanned::new(label, Span::new(start, p.end())))
        })?;
        if self.span().start != self.end() {
            return Err(self.error("expected adjacent ']->'"));
        }
        self.need("->")?;
        Ok(Some(labels))
    }
    fn ty(&mut self) -> Result<Ty> {
        let mut parts = if self.eat("(") {
            self.list(")", |p| {
                if p.tokens
                    .get(p.pos + 1)
                    .is_some_and(|t| matches!(t.node, Token::Colon))
                {
                    p.name()?;
                    p.need(":")?;
                }
                p.ty()
            })?
        } else {
            vec![Ty::Named(self.label()?)]
        };
        if let Some(labels) = self.arrow()? {
            let row = labels.into_iter().map(|s| s.node).collect();
            return Ok(Ty::Arrow(parts, row, Box::new(self.ty()?)));
        }
        match parts.len() {
            0 => Ok(Ty::named("Unit")),
            1 => Ok(parts.remove(0)),
            _ => Err(self.error("expected function arrow after parameter group")),
        }
    }
    fn module(&mut self) -> Result<Module> {
        let mut module = Module::default();
        while !self.text().is_empty() {
            let public = self.eat("pub");
            if self.eat("effect") {
                let span = self.span();
                let name = self.name()?;
                let parameters = self.binders(Some("Type"))?;
                self.need("{")?;
                let mut operations = vec![];
                while !self.eat("}") {
                    self.need("fn")?;
                    let name = self.name()?;
                    let params = self.params()?;
                    self.need("->")?;
                    let reply = self.ty()?;
                    self.need(";")?;
                    operations.push(Operation {
                        name,
                        params,
                        reply,
                    });
                }
                if operations.is_empty() {
                    return Err(self.error("empty effect interface"));
                }
                module.interfaces.push(Interface {
                    name,
                    span,
                    parameters,
                    operations,
                });
            } else if self.eat("type") {
                let span = self.span();
                let owner = self.name()?;
                let arity = self.binders(None)?.len();
                module
                    .types
                    .push((Spanned::new(owner.clone(), span), arity));
                if self.eat(";") {
                    continue;
                }
                self.need("{")?;
                while !self.eat("}") {
                    let public = self.eat("pub");
                    if self.eat("field") {
                        self.name()?;
                        self.need(":")?;
                        let span = self.span();
                        module.fields.push(Spanned::new(self.ty()?, span));
                        self.need(";")?;
                    } else {
                        self.need("method")?;
                        module.functions.push(self.function(
                            Some(&owner),
                            Source::Ordinary,
                            public,
                        )?);
                    }
                }
            } else if self.eat("static") {
                let span = self.span();
                let name = self.name()?;
                let result = if self.eat(":") {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.need("=")?;
                let mark = self.pos;
                if result.is_none()
                    && let Ok(ty @ Ty::Arrow(..)) = self.ty()
                    && self.eat(";")
                {
                    module.aliases.push((Spanned::new(name, span), ty));
                    continue;
                }
                self.pos = mark;
                let body = Some(self.expr(0)?);
                self.need(";")?;
                module.functions.push(Function {
                    public,
                    source: Source::Ordinary,
                    name,
                    span,
                    result,
                    body,
                    is_static: true,
                    params: vec![],
                    labels: vec![],
                    variables: vec![],
                    decreases: vec![],
                });
            } else {
                let source = if self.eat("axiom") {
                    Source::Axiom
                } else if self.eat("primitive") {
                    Source::Primitive
                } else {
                    Source::Ordinary
                };
                self.need("fn")?;
                module.functions.push(self.function(None, source, public)?);
            }
        }
        Ok(module)
    }
    fn function(&mut self, owner: Option<&str>, source: Source, public: bool) -> Result<Function> {
        let span = self.span();
        let mut name = self.name()?;
        if let Some(owner) = owner {
            name = format!("{owner}.{name}");
        }
        let variables = self.binders(Some("Effects"))?;
        let params = self.params()?;
        let arrow = self.arrow()?;
        let result = if arrow.is_some() {
            Some(self.ty()?)
        } else {
            None
        };
        let decreases = if self.eat("decreases") {
            if self.eat("(") {
                let measures = self.list(")", Self::name)?;
                if measures.is_empty() {
                    return Err(self.error("expected a measure"));
                }
                measures
            } else {
                vec![self.name()?]
            }
        } else {
            vec![]
        };
        let body = if !matches!(source, Source::Ordinary) || (owner.is_none() && self.text() == ";")
        {
            if !decreases.is_empty() || result.is_none() {
                return Err(self.error("expected a complete signature without decreases"));
            }
            self.need(";")?;
            None
        } else if owner.is_some() && self.eat("=") {
            let expr = self.expr(0)?;
            self.need(";")?;
            Some(expr)
        } else {
            Some(self.block()?)
        };
        Ok(Function {
            source,
            public,
            name,
            span,
            variables,
            params,
            labels: arrow.unwrap_or_default(),
            result,
            decreases,
            body,
            is_static: false,
        })
    }
    fn block(&mut self) -> Result<Expr> {
        self.need("{")?;
        let mut bindings = vec![];
        while self.eat("let") {
            let span = self.span();
            let name = self.param_name()?;
            self.need("=")?;
            bindings.push((span, name, self.expr(0)?));
            self.need(";")?;
        }
        let mut body = self.expr(0)?;
        self.need("}")?;
        for (span, name, value) in bindings.into_iter().rev() {
            body = Spanned::new(Term::Let(name, Box::new(value), Box::new(body)), span);
        }
        Ok(body)
    }
    fn operation(&mut self) -> Result<(Label, String)> {
        let mut label = self.label()?;
        let op = if self.eat(".") {
            self.name()?
        } else if label.args.is_empty()
            && let Some((prefix, name)) = label.name.rsplit_once('.')
        {
            let op = name.to_owned();
            label.name = prefix.to_owned();
            op
        } else {
            return Err(self.error("expected Interface.operation"));
        };
        self.need("(")?;
        Ok((label, op))
    }
    fn binding(&mut self) -> Result<String> {
        if !self.eat("let") {
            self.need("_")?;
            return Ok("_".into());
        }
        self.name()
    }
    fn handle(&mut self) -> Result<Term> {
        let value = self.block()?;
        self.need("with")?;
        self.need("{")?;
        let mut arms = vec![];
        let mut returned = None;
        while !self.eat("}") {
            if self.eat("return") {
                if returned.is_some() {
                    return Err(self.error("duplicate return arm"));
                }
                self.need("(")?;
                let name = self.binding()?;
                self.need(")")?;
                self.need("=>")?;
                returned = Some((name, Box::new(self.expr(0)?)));
            } else {
                self.need("on")?;
                let (label, operation) = self.operation()?;
                let args = self.list(")", Self::binding)?;
                let resume = if self.eat("resume") {
                    Some(self.param_name()?)
                } else {
                    None
                };
                self.need("=>")?;
                arms.push(Arm {
                    label,
                    operation,
                    args,
                    resume,
                    body: self.expr(0)?,
                });
            }
            if self.eat("}") {
                break;
            }
            self.need(",")?;
        }
        if arms.is_empty() && returned.is_none() {
            return Err(self.error("expected a handler arm"));
        }
        Ok(Term::Handle(Box::new(value), Handler { arms, returned }))
    }
    fn match_nat(&mut self) -> Result<Term> {
        let value = Box::new(self.expr(0)?);
        self.need("{")?;
        let mut zero = None;
        let mut succ = None;
        while !self.eat("}") {
            self.need("Nat")?;
            self.need(".")?;
            if zero.is_none() && self.eat("Zero") {
                self.need("{")?;
                self.need("}")?;
                self.need("=>")?;
                zero = Some(Box::new(self.expr(0)?));
            } else if succ.is_none() && self.eat("Succ") {
                self.need("{")?;
                self.need("previous")?;
                self.need(":")?;
                let name = self.binding()?;
                self.need("}")?;
                self.need("=>")?;
                succ = Some((name, Box::new(self.expr(0)?)));
            } else {
                return Err(self.error("invalid or repeated Nat arm"));
            }
            if self.eat("}") {
                break;
            }
            self.need(",")?;
        }
        let (Some(zero), Some((previous, succ))) = (zero, succ) else {
            return Err(self.error("incomplete Nat match"));
        };
        Ok(Term::MatchNat {
            value,
            zero,
            previous,
            succ,
        })
    }
    fn atom(&mut self) -> Result<Term> {
        let next = self.tokens.get(self.pos + 1).map(|s| &s.node);
        let operation = matches!(next, Some(Token::Ident(_) | Token::Effect));
        let block = matches!(next, Some(Token::LBrace));
        if operation && self.eat("perform") {
            let (label, op) = self.operation()?;
            return Ok(Term::Perform(label, op, self.list(")", |p| p.expr(0))?));
        }
        if block && self.eat("handle") {
            return self.handle();
        }
        if self.eat("match") {
            return self.match_nat();
        }
        if self.eat("if") {
            let cond = self.expr(0)?;
            let yes = self.block()?;
            self.need("else")?;
            return Ok(Term::If(
                Box::new(cond),
                Box::new(yes),
                Box::new(self.block()?),
            ));
        }
        if self.text() == "{" {
            return Ok(self.block()?.node);
        }
        if self.eat("(") {
            let start = self.pos;
            if let Ok(names) = self.list(")", Self::param_name)
                && self.eat("=>")
            {
                return Ok(Term::Lambda(names, Box::new(self.expr(0)?)));
            }
            self.pos = start;
            if self.eat(")") {
                return Ok(Term::Unit);
            }
            let expr = self.expr(0)?;
            self.need(")")?;
            return Ok(expr.node);
        }
        let term = match &self.tokens[self.pos].node {
            Token::Int(x) => Term::Int(*x),
            Token::Bool(b) => Term::Bool(*b),
            Token::Str(s) => Term::Str(s.clone()),
            _ => {
                let mut name = self.name()?;
                if self.eat("=>") {
                    return Ok(Term::Lambda(vec![name], Box::new(self.expr(0)?)));
                }
                while self.eat(".") {
                    name.push('.');
                    name.push_str(&self.name()?);
                }
                if name == "Nat.Zero" {
                    self.need("{")?;
                    self.need("}")?;
                    return Ok(Term::Nat(None));
                }
                if name == "Nat.Succ" {
                    self.need("{")?;
                    self.need("previous")?;
                    self.need(":")?;
                    let prev = self.expr(0)?;
                    self.need("}")?;
                    return Ok(Term::Nat(Some(Box::new(prev))));
                }
                return Ok(Term::Var(name));
            }
        };
        self.pos += 1;
        Ok(term)
    }
    fn expr(&mut self, min: u8) -> Result<Expr> {
        let start = self.span().start;
        let mut node = self.atom()?;
        loop {
            let expr = Spanned::new(node, Span::new(start, self.end()));
            if self.eat("(") {
                node = Term::Call(Box::new(expr), self.list(")", |p| p.expr(0))?);
                continue;
            }
            let op = self.text();
            let precedence = match op {
                "==" | "!=" | "<" | "<=" | ">" | ">=" => 1,
                "+" | "-" => 2,
                "*" => 3,
                _ => return Ok(expr),
            };
            if precedence < min {
                return Ok(expr);
            }
            self.pos += 1;
            node = Term::Binary(
                op.into(),
                Box::new(expr),
                Box::new(self.expr(precedence + 1)?),
            );
        }
    }
}
