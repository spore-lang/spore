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
            open: false,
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
    fn starts_visibility(&self) -> bool {
        if self.text() != "pub" {
            return false;
        }
        // `pub(client)` can also be a call in the head of a judgment.
        let next = if self.ahead(1) == "(" {
            self.at(self.mate[self.pos + 1] + 1)
        } else {
            self.ahead(1)
        };
        lex::keyword(next) || lex::ident(next)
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
        if self.text() == "where" {
            self.bump_marker();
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
            self.need("{").map_err(|err| {
                if d.kind == Kind::Case && self.text() == "," && err.help.is_none() {
                    err.with_help(
                        "terminate branches in `cases { ... }` with `;` (or `{ ... }`), not `,`",
                    )
                } else {
                    err
                }
            })?;
            d.members = self.items(Scope::Type, "}")?;
        }
        Ok(())
    }
    fn callable(&mut self, d: &mut Item) -> Result<()> {
        self.binder(d)?;
        d.params = self.params()?;
        if d.source == Source::Extern && self.text() != "~>" {
            return Err(self.error("an extern function requires '~>'"));
        }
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
        if member && self.text() == "as" && matches!(self.ahead(1), "type" | "fn" | "super") {
            self.bump_marker();
            d.kind = match self.bump() {
                "type" => Kind::AsType,
                "fn" => Kind::AsFn,
                _ => Kind::AsSuper,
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
        if self.starts_visibility() {
            self.bump();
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
        if matches!(self.ahead(1), "fn" | "static") && self.eat("open") {
            d.open = true;
        } else {
            d.source = self.source_modifier(self.pos);
            if d.source == Source::Extern && scope != Scope::Module {
                return Err(self.error("extern fn is a module declaration"));
            }
            if d.source != Source::Ordinary {
                self.bump();
            }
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
            "cases" if member && !decorated && self.ahead(1) == "{" => {
                self.bump();
                d.kind = Kind::Cases;
                self.need("{")?;
                while !self.eat("}") {
                    let start = self.pos;
                    self.attributes()?;
                    let binder = self.pos;
                    let legacy_case = self.text() == "case"
                        && lex::ident(self.ahead(1))
                        && self.ahead(1) != "where";
                    let mut branch = Item::new(Kind::Case, self.span());
                    self.type_decl(&mut branch).map_err(|err| {
                        if legacy_case && err.help.is_none() {
                            err.with_help(
                                "omit `case` inside `cases { ... }`; write `Name;` or `Name { ... }` directly",
                            )
                        } else {
                            err
                        }
                    })?;
                    self.record(&branch, start, binder, binder);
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
            _ if !decorated && let Some((role, symbol)) = self.operator_head(self.pos) => {
                d.kind = Kind::Operator;
                d.fixity = Some((role, Priority::new(self.ahead(2))));
                self.bump_marker();
                self.pos += 2;
                d.name.span = self.span();
                d.name.node = symbol.into();
                self.bump();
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
