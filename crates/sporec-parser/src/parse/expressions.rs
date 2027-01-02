use super::*;

impl Parser<'_> {
    pub(super) fn full(&mut self) -> Result<Expr> {
        if self.text() == "return" {
            let start = self.span().start;
            self.bump();
            let value = if matches!(self.text(), ";" | "}" | "," | ")" | "]") {
                None
            } else {
                Some(self.expression(Mode::Full)?)
            };
            return Ok(expr(Term::Return(value), self.since(start)));
        }
        self.expression(Mode::Full)
    }
    pub(super) fn reference(&mut self) -> Result<Expr> {
        let start = self.span().start;
        Ok(expr(
            Term::Name(self.name()?, self.levels()?),
            self.since(start),
        ))
    }
    fn purity_atom(&mut self, atoms: &mut Vec<Expr>) -> Result<()> {
        descend(|| {
            if self.eat("(") {
                self.purity_join(atoms)?;
                self.need(")")
            } else {
                let start = self.span().start;
                let name = self.name()?;
                atoms.push(expr(Term::Name(name, vec![]), self.since(start)));
                Ok(())
            }
        })
    }
    fn purity_join(&mut self, atoms: &mut Vec<Expr>) -> Result<()> {
        self.purity_atom(atoms)?;
        while self.eat("\\/") {
            self.purity_atom(atoms)?;
        }
        Ok(())
    }
    fn generic_arg(&mut self) -> Result<Expr> {
        if let Some(join) = self.attempt(|p| {
            let start = p.span().start;
            let mut atoms = Vec::new();
            p.purity_join(&mut atoms)?;
            if atoms.len() < 2 || !matches!(p.text(), "," | "]") {
                return Err(p.error("not a purity join"));
            }
            Ok(expr(Term::PurityJoin(atoms), p.since(start)))
        }) {
            return Ok(join);
        }
        self.full()
    }
    fn arrow_at(&self, i: usize) -> bool {
        if matches!(self.at(i), "->" | "~>") {
            return true;
        }
        if self.at(i) != "-"
            || self.at(i + 1) != "["
            || self.tokens[i].end != self.tokens[i + 1].start
        {
            return false;
        }
        let last = self.mate[i + 1];
        self.at(last + 1) == "->" && self.tokens[last].end == self.tokens[last + 1].start
    }
    pub(super) fn arrow(&mut self) -> Result<Option<ArrowPurity>> {
        if self.eat("~>") {
            return Ok(Some(ArrowPurity::Runtime));
        }
        if self.eat("->") {
            return Ok(Some(ArrowPurity::Pure));
        }
        if !self.arrow_at(self.pos) {
            return Ok(None);
        }
        self.pos += 2;
        let mut atoms = Vec::new();
        self.purity_join(&mut atoms)?;
        self.need("]")?;
        self.need("->")?;
        Ok(Some(ArrowPurity::Explicit(atoms)))
    }
    fn arrow_param(&mut self) -> Result<Param> {
        if let Some(p) = self.attempt(|p| p.param(true)) {
            return Ok(p);
        }
        Ok(Param::bare("_".into(), Some(self.full()?)))
    }
    fn binders(&mut self, mode: Mode) -> Result<Option<Term>> {
        let end = self.mate[self.pos];
        let implicit = self.text() == "[";
        let group = implicit || self.text() == "(";
        let single = lex::ident(self.text()) || self.text() == "_";
        let tail = if group { end + 1 } else { self.pos + 1 };
        if (group || single) && self.at(tail) == "=>" {
            let params = if implicit {
                self.generics(Binders::Function)?
            } else if group {
                self.bump();
                self.list(")", false, |p| p.param(false))?
            } else {
                vec![Param::bare(self.param_name()?, None)]
            };
            self.need("=>")?;
            return Ok(Some(Term::Lambda {
                implicit,
                params,
                body: self.expression(mode)?,
            }));
        }
        if group && self.arrow_at(tail) && (implicit || self.ahead(1) != ":") {
            let params = if implicit {
                self.generics(Binders::Function)?
            } else {
                self.bump();
                self.list(")", false, Self::arrow_param)?
            };
            let purity = self.arrow()?.ok_or_else(|| self.error("expected arrow"))?;
            return Ok(Some(Term::Arrow {
                implicit,
                params,
                purity,
                result: self.expression(mode)?,
            }));
        }
        Ok(None)
    }
    pub(super) fn expression(&mut self, mode: Mode) -> Result<Expr> {
        descend(|| {
            let start = self.span().start;
            if mode != Mode::Control {
                if self.text() == "@" && self.ahead(1) != "[" {
                    let term = self.dimension(mode)?;
                    return Ok(expr(term, self.since(start)));
                }
                if let Some(term) = self.binders(mode)? {
                    return Ok(expr(term, self.since(start)));
                }
            }
            let mut value = self.chain(mode)?;
            if mode != Mode::Control {
                if self.eat("when") {
                    let conditions = self.refinement(mode)?;
                    value = expr(Term::Refine(value, conditions), self.since(start));
                }
                if let Some(purity) = self.arrow()? {
                    let result = self.expression(mode)?;
                    let params = vec![Param::bare("_".into(), Some(value))];
                    value = expr(
                        Term::Arrow {
                            implicit: false,
                            params,
                            purity,
                            result,
                        },
                        self.since(start),
                    );
                }
            }
            Ok(value)
        })
    }
    fn priority(&self, s: &str, prefix: bool) -> (Fixity, Priority) {
        if let Some(v) = self.fixities.get(&(s.to_owned(), prefix)) {
            return v.clone();
        }
        let (f, n) = match s {
            _ if prefix => (Fixity::Prefix, "70"),
            "*" | "/" | "%" => (Fixity::Left, "70"),
            "==" | "!=" | "<" | ">" | "<=" | ">=" => (Fixity::NonAssoc, "50"),
            "<:" => (Fixity::NonAssoc, "40"),
            "~=" | "~~" => (Fixity::NonAssoc, "30"),
            _ => (Fixity::Left, "60"),
        };
        (f, Priority::new(n))
    }
    pub(super) fn chain(&mut self, mode: Mode) -> Result<Expr> {
        self.operand(mode, None, &mut vec![])
    }
    fn operand(
        &mut self,
        mode: Mode,
        min: Option<(&Priority, bool)>,
        stack: &mut Vec<(Priority, Fixity)>,
    ) -> Result<Expr> {
        descend(|| {
            let start = self.span().start;
            let mut x = if lex::operator(self.text()) && !matches!(self.text(), "~=" | "~~" | "<:")
            {
                let op = self.bump();
                let (_, power) = self.priority(op, true);
                let y = self.operand(mode, Some((&power, true)), stack)?;
                expr(Term::Operator(op.into(), vec![y]), self.since(start))
            } else {
                self.trailed(mode)?
            };
            loop {
                let s = self.text();
                if !lex::operator(s)
                    || (mode == Mode::Target && s == "<:")
                    || self.arrow_at(self.pos)
                {
                    break;
                }
                let (assoc, priority) = self.priority(s, false);
                if min.is_some_and(|(n, strict)| &priority < n || strict && &priority == n) {
                    break;
                }
                // A weaker infix cuts the chain. A prefix never does, even
                // if it absorbs a following infix into its operand.
                while stack.last().is_some_and(|(n, _)| n > &priority) {
                    stack.pop();
                }
                if let Some((n, prev)) = stack.last()
                    && *n == priority
                {
                    if (*prev != assoc || assoc == Fixity::NonAssoc) && self.conflict.is_none() {
                        self.conflict = Some(Located {
                            node: s.into(),
                            span: self.span(),
                        });
                    }
                } else {
                    stack.push((priority.clone(), assoc));
                }
                self.bump();
                let y = self.operand(mode, Some((&priority, assoc != Fixity::Right)), stack)?;
                x = expr(Term::Operator(s.into(), vec![x, y]), self.since(start));
            }
            Ok(x)
        })
    }
    pub(super) fn trailed(&mut self, mode: Mode) -> Result<Expr> {
        let start = self.span().start;
        if matches!(mode, Mode::Control | Mode::Full) && self.eat("await") {
            let value = descend(|| self.trailed(mode))?;
            return Ok(expr(Term::Await(value), self.since(start)));
        }
        let mut x = self.atom(mode == Mode::Full)?;
        loop {
            let node = match self.text() {
                "(" => {
                    self.bump();
                    Term::Apply(x, self.list(")", false, Self::full)?)
                }
                "[" => {
                    self.bump();
                    Term::Specialize(x, self.list("]", true, Self::generic_arg)?)
                }
                "." => {
                    self.bump();
                    if self.text().starts_with(|c: char| c.is_ascii_digit()) {
                        Term::Member(x, self.natural()?, vec![])
                    } else {
                        Term::Member(x, self.name()?, self.levels()?)
                    }
                }
                "@" if self.ahead(1) != "[" => {
                    self.bump();
                    let coords = if self.eat("(") {
                        self.list(")", true, Self::coordinate)?
                    } else {
                        vec![self.coordinate()?]
                    };
                    Term::Project(x, coords)
                }
                "{" if mode == Mode::Full => {
                    self.bump();
                    let fields = self.list("}", false, |p| {
                        let name = p.located_name()?;
                        p.need(":")?;
                        Ok((name, p.full()?))
                    })?;
                    Term::Record(x, fields)
                }
                _ => break,
            };
            x = expr(node, self.since(start));
        }
        Ok(x)
    }
    fn atom(&mut self, full: bool) -> Result<Expr> {
        let start = self.span().start;
        let term = match self.text() {
            "if" if full => self.conditional()?,
            "match" if full => {
                self.bump();
                let subject = self.expression(Mode::Control)?;
                self.need("{")?;
                let branches = self.list("}", false, Self::branch)?;
                Term::Match(subject, branches)
            }
            "{" if full => return self.block(),
            "task"
                if full
                    && self.ahead(1) == "{"
                    && let Some(body) = self.attempt(|p| {
                        p.bump();
                        p.block()
                    }) =>
            {
                Term::Task(body)
            }
            "@{}" | "_" => Term::Hole(self.bump() == "@{}"),
            "[" => {
                self.bump();
                Term::List(self.list("]", false, Self::full)?)
            }
            "(" => {
                self.bump();
                if self.eat(")") {
                    Term::Tuple(vec![])
                } else if self.text() == ":"
                    || ((lex::ident(self.text()) || self.text() == "_") && self.ahead(1) == ":")
                {
                    if self.text() == ":" && self.ahead(1) == ")" {
                        self.pos += 2;
                        Term::TupleType(vec![])
                    } else {
                        let first = self.tuple_field()?;
                        self.need(",")?;
                        let mut params = vec![first];
                        params.extend(self.list(")", false, Self::tuple_field)?);
                        Term::TupleType(params)
                    }
                } else {
                    let first = self.full()?;
                    if self.eat(")") {
                        return Ok(first);
                    }
                    self.need(",")?;
                    let mut values = vec![first];
                    values.extend(self.list(")", false, Self::full)?);
                    Term::Tuple(values)
                }
            }
            "when" => {
                self.bump();
                Term::Evidence(self.match_group()?)
            }
            s if s.starts_with(|c: char| c.is_ascii_digit()) => Term::Number(self.bump().into()),
            s if s.contains('"') => Term::Str(self.bump().into()),
            _ => return self.reference(),
        };
        Ok(expr(term, self.since(start)))
    }
    fn tuple_field(&mut self) -> Result<Param> {
        let n = if self.text() == ":" {
            "_".into()
        } else {
            self.param_name()?
        };
        self.need(":")?;
        Ok(Param::bare(n, Some(self.full()?)))
    }
    fn coordinate(&mut self) -> Result<String> {
        if self.eat("(") {
            let c = self.coordinate()?;
            self.need(")")?;
            Ok(c)
        } else if matches!(self.text(), "0" | "1") {
            Ok(self.bump().into())
        } else {
            self.name()
        }
    }
    fn dimension(&mut self, mode: Mode) -> Result<Term> {
        self.need("@")?;
        let params = if self.eat("(") {
            self.list(")", true, Self::param_name)?
        } else {
            vec![self.param_name()?]
        };
        let lambda = self.eat("=>");
        if !lambda {
            self.need("->")?;
        }
        let body = self.expression(mode)?;
        let boundary = if !lambda && self.text() == "@" && self.ahead(1) == "[" {
            self.bump();
            if !self.adjacent() {
                return Err(self.error("split boundary delimiter"));
            }
            self.bump();
            self.list("]", true, |p| {
                let f = p.face(false)?;
                p.need("=>")?;
                Ok((f, p.full()?))
            })?
        } else {
            vec![]
        };
        if self.text() == "@" && self.ahead(1) == "[" {
            return Err(self.error("group nested boundary clauses"));
        }
        Ok(Term::Dimension {
            params,
            lambda,
            body,
            boundary,
        })
    }
    fn endpoint(&mut self) -> Result<bool> {
        if self.eat("0") {
            Ok(false)
        } else {
            self.need("1")?;
            Ok(true)
        }
    }
    fn face(&mut self, meet: bool) -> Result<Face> {
        let mut face = if !meet {
            self.face(true)?
        } else if self.eat("(") {
            let x = self.face(false)?;
            self.need(")")?;
            x
        } else if lex::ident(self.text()) {
            let name = self.name()?;
            self.need("=")?;
            Face::End(name, self.endpoint()?)
        } else {
            Face::Constant(self.endpoint()?)
        };
        if meet {
            while self.eat("&") {
                let x = if self.eat("(") {
                    let x = self.face(false)?;
                    self.need(")")?;
                    x
                } else if lex::ident(self.text()) {
                    let name = self.name()?;
                    self.need("=")?;
                    Face::End(name, self.endpoint()?)
                } else {
                    Face::Constant(self.endpoint()?)
                };
                face = Face::And(Box::new(face), Box::new(x))
            }
        } else {
            while self.eat("|") {
                face = Face::Or(Box::new(face), Box::new(self.face(true)?))
            }
        }
        Ok(face)
    }
}
