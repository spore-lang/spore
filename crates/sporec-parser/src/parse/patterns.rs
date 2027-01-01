use super::*;

impl Parser<'_> {
    pub(super) fn pattern(&mut self) -> Result<Pattern> {
        descend(|| {
            if self.eat("let") {
                return Ok(Pattern::Bind(self.name()?));
            }
            if self.eat("_") {
                return Ok(Pattern::Any);
            }
            if self.text().starts_with(|c: char| c.is_ascii_digit()) {
                return Ok(Pattern::Number(self.bump().into()));
            }
            if self.text() == "("
                && !matches!(
                    self.at(self.mate[self.pos] + 1),
                    "{" | "(" | "[" | "." | "@"
                )
            {
                self.bump();
                if self.eat(")") {
                    return Ok(Pattern::Tuple(vec![]));
                }
                let first = self.pattern()?;
                if self.eat(")") {
                    return Ok(first);
                }
                self.need(",")?;
                let mut fields = vec![first];
                fields.extend(self.list(")", false, Self::pattern)?);
                return Ok(Pattern::Tuple(fields));
            }
            let head = self.trailed(Mode::Header)?;
            self.need("{")?;
            let mut fields = vec![];
            let mut rest = false;
            while !self.eat("}") {
                if self.eat("...") {
                    rest = true;
                    self.eat(",");
                    self.need("}")?;
                    break;
                }
                let name = self.located_name()?;
                self.need(":")?;
                fields.push((name, self.pattern()?));
                if self.eat("}") {
                    break;
                }
                self.need(",")?;
            }
            Ok(Pattern::Record(head, fields, rest))
        })
    }
    pub(super) fn branch(&mut self) -> Result<Branch> {
        let pattern = self.pattern()?;
        let guard = self
            .eat("when")
            .then(|| self.refinement(Mode::Full))
            .transpose()?;
        self.need("=>")?;
        Ok(Branch {
            pattern,
            guard,
            body: self.full()?,
        })
    }
    fn matching(&mut self) -> Result<Pattern> {
        let p = self.pattern()?;
        self.need("=")?;
        Ok(p)
    }
    // A pattern followed by '=' has priority, even in a named test.
    fn test(&mut self, mode: Mode) -> Result<Test> {
        descend(|| {
            if let Some(pattern) = self.attempt(Self::matching) {
                return Ok(Test {
                    pattern,
                    subject: self.expression(mode)?,
                });
            }
            if self.starts_match_group()
                && let Some(test) = self.attempt(Self::match_group)
            {
                return Ok(test);
            }
            Ok(Test {
                pattern: Pattern::Default,
                subject: self.expression(mode)?,
            })
        })
    }
    fn starts_match_group(&self) -> bool {
        if self.text() != "(" || self.ahead(1) == ")" {
            return false;
        }
        let next = self.at(self.mate[self.pos] + 1);
        !matches!(next, "(" | "[" | "." | "@") && !lex::operator(next)
    }
    pub(super) fn match_group(&mut self) -> Result<Test> {
        let start = self.span().start;
        self.need("(")?;
        let first = self.test(Mode::Full)?;
        if self.eat(")") {
            return Ok(first);
        }
        self.need(",")?;
        let mut fields = vec![first];
        fields.extend(self.list(")", false, |p| p.test(Mode::Full))?);
        Ok(Test::tuple(fields, self.since(start)))
    }
    pub(super) fn refinement(&mut self, mode: Mode) -> Result<Test> {
        if self.starts_match_group()
            && let Some(test) = self.attempt(Self::match_group)
        {
            return Ok(test);
        }
        Ok(Test {
            pattern: Pattern::Default,
            subject: self.chain(mode)?,
        })
    }
    fn control_condition(&mut self) -> Result<(Option<String>, Test)> {
        let name = if lex::ident(self.text()) && self.ahead(1) == ":" {
            let n = self.name()?;
            self.bump();
            Some(n)
        } else {
            None
        };
        let start = self.span().start;
        let mut test = self.test(Mode::Control)?;
        if self.text() == "," {
            let mut parts = vec![test];
            while self.eat(",") {
                parts.push(self.test(Mode::Control)?);
            }
            test = Test::tuple(parts, self.since(start));
        }
        Ok((name, test))
    }
    fn guard_header(&mut self) -> Result<(Option<String>, Test)> {
        self.need("guard")?;
        let condition = self.control_condition()?;
        self.need("else")?;
        Ok(condition)
    }
    pub(super) fn conditional(&mut self) -> Result<Term> {
        self.need("if")?;
        let (name, test) = self.control_condition()?;
        let yes = self.block()?;
        self.need("else")?;
        let no = if self.text() == "if" {
            let start = self.span().start;
            expr(descend(|| self.conditional())?, self.since(start))
        } else {
            self.block()?
        };
        Ok(Term::If(name, test, yes, no))
    }
    fn binding(&mut self) -> Result<Statement> {
        let start = self.span().start;
        let mut levels = vec![];
        let pattern = if self.text() == "@<"
            || (lex::ident(self.text()) && matches!(self.ahead(1), ":" | "="))
        {
            levels = self.level_params()?;
            Pattern::Bind(self.name()?)
        } else {
            self.pattern()?
        };
        let pattern = Located {
            node: pattern,
            span: self.since(start),
        };
        let ty = if self.eat(":") {
            Some(self.full()?)
        } else {
            None
        };
        let value = if self.eat("=") {
            Some(self.full()?)
        } else if ty.is_some() && matches!(pattern.node, Pattern::Bind(_)) {
            None
        } else {
            return Err(self.error("missing initial value"));
        };
        self.need(";")?;
        Ok(Statement::Let {
            levels,
            pattern,
            annotation: ty,
            initializer: value,
        })
    }
    pub(super) fn block(&mut self) -> Result<Expr> {
        let start = self.span().start;
        self.need("{")?;
        self.scope(|p| {
            let mut stmts = vec![];
            let mut result = None;
            while !p.eat("}") {
                if p.eat("let") {
                    stmts.push(p.binding()?);
                    continue;
                }
                if p.text() == "guard" {
                    let guard_pos = p.pos;
                    let start = p.span().start;
                    if let Some((name, test)) = p.attempt(Self::guard_header) {
                        if let Some(marker) = p.markers.get_mut(guard_pos) {
                            *marker = true;
                        }
                        let otherwise = p.block()?;
                        p.need(";")?;
                        stmts.push(Statement::Guard {
                            name,
                            test,
                            otherwise,
                            span: p.since(start),
                        });
                        continue;
                    }
                }
                if p.text() == "fn"
                    || p.source_modifier(p.pos) == Source::Axiom
                    || p.operator_head(p.pos).is_some()
                    || (p.text() == "overload" && lex::ident(p.ahead(1)))
                {
                    stmts.push(Statement::Decl(Box::new(p.item(Scope::Block)?)));
                    continue;
                }
                let value = p.full()?;
                if p.eat("}") {
                    result = Some(value);
                    break;
                }
                p.need(";")?;
                stmts.push(Statement::Do(value));
            }
            if result.is_none() && stmts.is_empty() {
                return Err(p.error("empty expression block"));
            }
            Ok(expr(Term::Block(stmts, result), p.since(start)))
        })
    }
}
