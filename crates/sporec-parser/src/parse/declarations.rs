use super::*;

impl Item {
    fn new(kind: Kind, span: Span) -> Self {
        Self {
            kind,
            name: Located {
                node: String::new(),
                span,
            },
            public: None,
            source: Source::Ordinary,
            erased: false,
            levels: vec![],
            generics: vec![],
            params: vec![],
            purity: ArrowPurity::Pure,
            annotation: None,
            parent: None,
            constraints: vec![],
            decreases: None,
            body: None,
            members: vec![],
            pattern: None,
            fixity: None,
            candidates: vec![],
        }
    }
}
impl Parser<'_> {
    pub(super) fn doc(&self, suffix: &str) -> bool {
        self.text() == "@"
            && self.ahead(1) == "doc"
            && self.ahead(2) == "."
            && self.ahead(3) == suffix
    }
    pub(super) fn attribute(&mut self, module: bool) -> Result<()> {
        let start = self.span().start;
        let special = module || self.doc("example");
        self.need("@")?;
        let kind = self.bump();
        if !matches!(kind, "doc" | "deprecated" | "since") {
            return Err(self.error("unknown attribute"));
        }
        if special {
            self.need(".")?;
            self.need(if module { "module" } else { "example" })?;
        }
        let head = self.since(start);
        if self.source[start..head.end]
            .chars()
            .any(char::is_whitespace)
        {
            return Err(self.error("split attribute name"));
        }
        self.need("(")?;
        let text = self.text();
        if !text.starts_with('"')
            || (if text.starts_with("\"\"\"") {
                kind != "doc" || (special && !module)
            } else {
                text.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
            })
        {
            return Err(self.error("expected literal documentation text"));
        }
        let literal = self.span();
        self.bump();
        self.need(")")?;
        if let Some(docs) = &mut self.docs {
            docs.attributes.insert(start, (head, literal, self.pos));
        }
        Ok(())
    }
    fn attributes(&mut self) -> Result<()> {
        while self.text() == "@" {
            self.attribute(false)?;
        }
        Ok(())
    }
    fn path_name(&mut self) -> Result<String> {
        let mut name = self.name()?;
        while self.eat(".") {
            name.push('.');
            name.push_str(&self.name()?);
        }
        Ok(name)
    }
    fn binder(&mut self, d: &mut Item) -> Result<()> {
        if d.kind != Kind::Field {
            d.levels = self.level_params()?;
        }
        d.name = Located {
            span: self.span(),
            node: self.name()?,
        };
        d.generics = match d.kind {
            Kind::Type | Kind::Case => self.generics(Binders::Type)?,
            Kind::Fn | Kind::Method => self.generics(Binders::Function)?,
            _ => vec![],
        };
        Ok(())
    }
    fn relation(&mut self) -> Result<(bool, Expr)> {
        let upper = self.eat("<:");
        if !upper {
            self.need(":")?;
        }
        Ok((upper, self.expression(Mode::Target)?))
    }
    fn type_decl(&mut self, d: &mut Item) -> Result<()> {
        self.binder(d)?;
        if matches!(self.text(), ":" | "<:") {
            let (upper, expr) = self.relation()?;
            if upper {
                d.parent = Some(expr)
            } else {
                d.annotation = Some(expr)
            }
        }
        if self.eat("where") {
            loop {
                let start = self.span().start;
                let mut subject = self.reference()?;
                if self.eat("[") {
                    let args = self.list("]", true, Self::full)?;
                    subject = expr(Term::Specialize(subject, args), self.since(start));
                }
                let (upper, value) = self.relation()?;
                d.constraints.push((subject, upper, value));
                if !self.eat(",") || matches!(self.text(), "{" | ";") {
                    break;
                }
            }
        }
        if !self.eat(";") {
            self.need("{")?;
            d.members = self.items(Scope::Type, "}")?;
        }
        Ok(())
    }
    fn callable(&mut self, d: &mut Item) -> Result<()> {
        self.binder(d)?;
        d.params = self.params()?;
        if d.source == Source::Axiom && self.text() != "->" {
            return Err(self.error("an axiom function requires '->'"));
        }
        if let Some(purity) = self.arrow()? {
            d.purity = purity;
            if d.kind != Kind::Method
                && let Some(annotation) = self.attempt(|p| {
                    let a = p.full()?;
                    p.need(";")?;
                    Ok(a)
                })
            {
                d.annotation = Some(annotation);
                return Ok(());
            }
            d.annotation = Some(self.expression(Mode::Header)?);
        }
        if d.source != Source::Ordinary {
            return Err(self.error("expected a complete signature"));
        }
        if self.eat("decreases") {
            d.decreases = Some(self.expression(Mode::Header)?);
        }
        d.body = Some(self.block()?);
        Ok(())
    }
    fn overload(&mut self) -> Result<Vec<Expr>> {
        self.need("{")?;
        let mut xs = vec![];
        loop {
            xs.push(self.full()?);
            self.need(";")?;
            if self.eat("}") {
                return Ok(xs);
            }
        }
    }
    fn value_decl(&mut self, d: &mut Item) -> Result<()> {
        if matches!(d.kind, Kind::Static | Kind::Property | Kind::Field) {
            self.binder(d)?;
        }
        if self.eat(":") {
            d.annotation = Some(self.full()?);
        } else if d.source != Source::Ordinary || matches!(d.kind, Kind::Field | Kind::Property) {
            return Err(self.error("expected an annotation"));
        }
        if d.source == Source::Ordinary && self.eat("=") {
            d.body = Some(self.full()?);
        } else if d.source == Source::Ordinary
            && !(d.kind == Kind::Field || (d.kind == Kind::Static && d.annotation.is_some()))
        {
            return Err(self.error("missing initializer"));
        }
        self.need(";")
    }
    pub(super) fn items(&mut self, scope: Scope, end: &str) -> Result<Vec<Item>> {
        descend(|| {
            self.scope(|p| {
                let mut items = vec![];
                while !p.eat(end) {
                    items.push(p.item(scope)?);
                }
                Ok(items)
            })
        })
    }
    pub(super) fn item(&mut self, scope: Scope) -> Result<Item> {
        let mut d = Item::new(Kind::Assertion, self.span());
        if scope == Scope::Module && self.eat("import") {
            d.kind = Kind::Import;
            d.name = Located {
                span: self.span(),
                node: self.name()?,
            };
            if matches!(self.text(), "." | "as") {
                return Err(self.error(format!(
                    "use 'import {};' and qualify members at the use site",
                    d.name.node
                )));
            }
            self.need(";")?;
            return Ok(d);
        }
        let member = scope == Scope::Type;
        if member && self.eat("match") {
            d.kind = Kind::DefaultMatch;
            d.pattern = Some(self.pattern()?);
            self.need(";")?;
            return Ok(d);
        }
        if member && self.eat("as") {
            d.kind = match self.bump() {
                "type" => Kind::AsType,
                "fn" => Kind::AsFn,
                "super" => Kind::AsSuper,
                _ => return Err(self.error("unknown interpretation")),
            };
            self.value_decl(&mut d)?;
            return Ok(d);
        }
        if member && self.text() == "refines" && lex::ident(self.ahead(1)) {
            self.bump();
            d.kind = Kind::Refines;
            let span = self.span();
            d.body = Some(expr(Term::Name(self.name()?, vec![]), span));
            self.need(";")?;
            return Ok(d);
        }
        let start = self.pos;
        self.attributes()?;
        let signature = self.pos;
        if self.eat("pub") {
            d.public = Some(if self.eat("(") {
                let path = self.path_name()?;
                self.need(")")?;
                path
            } else {
                String::new()
            });
        }
        let contract = self.pos;
        let decorated = start != contract;
        if member && self.text() == "erased" && self.ahead(1) == "field" {
            self.bump();
            d.erased = true;
        }
        if self.eat("primitive") {
            d.source = Source::Primitive;
        } else if self.eat("axiom") {
            d.source = Source::Axiom;
        }
        if d.source != Source::Ordinary
            && !(matches!(self.text(), "static" | "fn")
                || (d.source == Source::Primitive && self.text() == "type"))
        {
            return Err(self.error("invalid source modifier"));
        }
        match self.text() {
            "module" if scope == Scope::Module => {
                self.bump();
                d.kind = Kind::Module;
                d.name = Located {
                    span: self.span(),
                    node: self.name()?,
                };
                if !self.eat(";") {
                    self.need("{")?;
                    d.members = self.items(Scope::Module, "}")?;
                }
            }
            "type" => {
                self.bump();
                d.kind = Kind::Type;
                self.type_decl(&mut d)?;
            }
            "cases" if member && !decorated => {
                self.bump();
                d.kind = Kind::Cases;
                self.need("{")?;
                while !self.eat("}") {
                    let start = self.pos;
                    self.attributes()?;
                    let case = self.pos;
                    self.need("case")?;
                    let mut branch = Item::new(Kind::Case, self.span());
                    self.type_decl(&mut branch)?;
                    self.record(&branch, start, case, case);
                    d.members.push(branch);
                }
            }
            "fn" | "method" if self.text() == "fn" || member => {
                d.kind = if self.bump() == "fn" {
                    Kind::Fn
                } else {
                    Kind::Method
                };
                self.callable(&mut d)?;
            }
            "static" | "field" | "property" if self.text() == "static" || member => {
                d.kind = match self.bump() {
                    "static" => Kind::Static,
                    "field" => Kind::Field,
                    _ => Kind::Property,
                };
                self.value_decl(&mut d)?;
            }
            "overload" if lex::ident(self.ahead(1)) => {
                self.bump();
                d.kind = Kind::Overload;
                d.name = Located {
                    span: self.span(),
                    node: self.name()?,
                };
                d.candidates = self.overload()?;
            }
            f if !decorated && fixity(f).is_some() => {
                self.bump();
                d.kind = Kind::Operator;
                self.need(":")?;
                d.fixity = Some((fixity(f).unwrap(), Priority::new(&self.natural()?)));
                d.name.span = self.span();
                let literal = self.bump();
                let Some(symbol) = literal
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .filter(|s| lex::operator(s))
                else {
                    return Err(self.error("expected an operator literal"));
                };
                d.name.node = symbol.into();
                self.need("=")?;
                if self.text() == "overload" && self.ahead(1) == "{" {
                    self.bump();
                    d.candidates = self.overload()?;
                } else {
                    d.body = Some(self.full()?);
                }
                self.need(";")?;
            }
            _ if decorated => {
                return Err(
                    self.error("expected a declaration that accepts attributes or visibility")
                );
            }
            _ => {
                d.levels = self.level_params()?;
                if self.text() == "[" && self.at(self.mate[self.pos] + 1) != ":" {
                    d.generics = self.generics(Binders::Judgment)?;
                }
                d.body = Some(self.trailed(Mode::Header)?);
                self.need(":")?;
                d.annotation = Some(self.expression(Mode::Header)?);
                self.need(";")?;
            }
        }
        self.record(&d, start, signature, contract);
        Ok(d)
    }
}
