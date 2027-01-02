use super::super::super::{bare, recursion::Caller, returns::OperandSite};
use super::{Block, Line, Operand, Request, Row, Split};
use sporec_parser::{Branch, Expr, Pattern, Statement, Term};

// Count occurrences on one path. Distinct recursive leaves of a
// single ordinary data match still use the one-call rule.
pub(in super::super) fn siblings(e: &Expr, name: &str) -> bool {
    fn count(e: &Expr, name: &str) -> usize {
        let go = |e: &Expr| count(e, name);
        match &e.node {
            Term::Apply(f, xs) => {
                usize::from(matches!(&f.node,Term::Specialize(t, _) if bare(t)==Some(name)))
                    + xs.iter().map(go).sum::<usize>()
            }
            Term::Block(ss, Some(t)) => {
                go(t)
                    + ss.iter()
                        .map(|s| match s {
                            Statement::Let {
                                initializer: Some(t),
                                ..
                            } => go(t),
                            _ => 0,
                        })
                        .sum::<usize>()
            }
            Term::Match(x, rows) => go(x) + rows.iter().map(|r| go(&r.body)).max().unwrap_or(0),
            Term::If(None, _, l, r) => go(l).max(go(r)),
            _ => 0,
        }
    }
    count(e, name) > 1
}

#[derive(Clone, Default)]
struct Context {
    saved: Vec<String>,
    sums: Vec<(Option<String>, Expr)>,
    opened: Vec<usize>,
    direct: Vec<(usize, Expr)>,
}

impl Context {
    fn reserve(&self, caller: &Caller<'_>, key: &str) -> Option<()> {
        let indexed = caller.indexed?;
        (key != caller.name
            && !self.saved.iter().any(|s| s == key)
            && !self.sums.iter().any(|(s, _)| s.as_deref() == Some(key))
            && !indexed
                .fields
                .iter()
                .chain(&indexed.functions)
                .any(|s| s == key)
            && !caller.params.iter().any(|p| p.name.node == key))
        .then_some(())
    }

    fn line(&mut self, caller: &Caller<'_>, expr: &Expr) -> Option<Line> {
        let index = caller.indexed?;
        let scope = index.scope();
        let mut embedded = vec![];
        let value = scope.expression(
            expr,
            &scope.fields,
            &|name| self.saved.iter().position(|n| n == name),
            &|x| x == caller.goal,
            &mut |call| {
                (index.sum.is_none()).then_some(())?;
                let slot = self.saved.len() + embedded.len();
                embedded.push((slot, Request::read(caller, call)?));
                Some(Operand::Saved(slot))
            },
        )?;
        // These slots have no source names and cannot escape the line.
        self.saved
            .resize(self.saved.len() + embedded.len(), String::new());
        Some(Line {
            expr: expr.clone(),
            value,
            embedded,
        })
    }

    fn row<B>(
        &self,
        index: usize,
        caller: &Caller<'_>,
        row: &Branch,
        read: &impl Fn(Self, &Expr) -> Option<B>,
    ) -> Option<Row<B>> {
        let Pattern::Record(t, fields, false) = &row.pattern else {
            return None;
        };
        let sum = caller.indexed?.sum.as_ref()?;
        let (_, tag) = sum.tag(t)?;
        row.guard.is_none().then_some(())?;
        let mut inner = self.clone();
        let binder = match (tag, fields.as_slice()) {
            (true, [(key, Pattern::Bind(x))]) if key.node == sum.field => {
                self.reserve(caller, x)?;
                inner.saved.push(x.clone());
                inner.opened.push(index);
                Some(x.clone())
            }
            (false, []) => None,
            _ => return None,
        };
        Some(Row {
            binder,
            body: read(inner, &row.body)?,
        })
    }

    fn split<B>(
        &mut self,
        caller: &Caller<'_>,
        e: &Expr,
        read: impl Fn(Self, &Expr) -> Option<B>,
    ) -> Option<(Option<Request>, Box<Split<B>>)> {
        let Term::Match(x, rows) = &e.node else {
            return None;
        };
        let [a, b] = rows.as_slice() else { return None };
        let request = Request::read(caller, x);
        let index = if request.is_some() {
            self.sums.push((None, x.clone()));
            self.sums.len() - 1
        } else {
            let name = bare(x)?;
            self.sums
                .iter()
                .position(|(s, _)| s.as_deref() == Some(name))?
        };
        // Ordinary reopens use their own sum number. A second call
        // with identical source arguments may borrow an earlier payload
        // only while that binder is live. Keep both source positions.
        let call = &self.sums.get(index)?.1;
        let opened_as = self
            .opened
            .iter()
            .copied()
            .find(|&i| self.sums[i].1 == *call)
            .unwrap_or(index);
        let rows = [
            self.row(index, caller, a, &read)?,
            self.row(index, caller, b, &read)?,
        ];
        (rows[0].binder.is_some() != rows[1].binder.is_some()).then_some(())?;
        let subject = request.is_none().then_some(x.span);
        Some((
            request,
            Box::new(Split {
                index,
                opened_as,
                span: e.span,
                subject,
                rows,
            }),
        ))
    }

    fn read(mut self, caller: &Caller<'_>, ss: &[Statement], e: &Expr) -> Option<Block> {
        let index = caller.indexed?;
        if let Some((statement, rest)) = ss.split_first() {
            let Statement::Let {
                levels,
                pattern,
                annotation: None,
                initializer: Some(x),
            } = statement
            else {
                return None;
            };
            let Pattern::Bind(name) = &pattern.node else {
                return None;
            };
            levels.is_empty().then_some(())?;
            self.reserve(caller, name)?;
            if let Some(mut request) = Request::read(caller, x) {
                if index.sum.is_some() {
                    self.sums.push((Some(name.clone()), x.clone()));
                } else {
                    request.previous = self.direct.iter().find(|(_, e)| e == x).map(|(i, _)| *i);
                    self.direct.push((self.saved.len(), x.clone()));
                    self.saved.push(name.clone());
                }
                return Some(Block::Ask(
                    Some(name.clone()),
                    Box::new(request),
                    Box::new(self.read(caller, rest, e)?),
                ));
            }
            if index.sum.is_some() && matches!(x.node, Term::Match(..)) {
                let (request, branch) =
                    self.split(caller, x, |mut scope, t| scope.line(caller, t))?;
                self.saved.push(name.clone());
                let tail = Box::new(self.read(caller, rest, e)?);
                return Some(Block::asking(
                    request,
                    Block::BindMatch(name.clone(), branch, tail),
                ));
            }
            let line = self.line(caller, x)?;
            self.saved.push(name.clone());
            return Some(Block::Define(
                name.clone(),
                line,
                Box::new(self.read(caller, rest, e)?),
            ));
        }
        match &e.node {
            Term::Block(ss, Some(last)) => self.read(caller, ss, last),
            Term::Match(..) if index.sum.is_some() => {
                let (request, branch) =
                    self.split(caller, e, |scope, t| scope.read(caller, &[], t))?;
                Some(Block::asking(request, Block::Inspect(branch)))
            }
            Term::Apply(..) if index.sum.is_some() => {
                let request = Request::read(caller, e)?;
                Some(Block::asking(
                    Some(request),
                    Block::GiveSum(self.sums.len(), None),
                ))
            }
            Term::Record(t, fields) if index.sum.is_some() => {
                let sum = index.sum.as_ref()?;
                let (base, tag) = sum.tag(t)?;
                (base == &index.output).then_some(())?;
                match (tag, fields.as_slice()) {
                    (true, [(key, value)]) if key.node == sum.field => {
                        Some(Block::Give(self.line(caller, value)?, Some(e.span)))
                    }
                    (false, []) => Some(Block::Nothing(e.span)),
                    _ => None,
                }
            }
            _ if index.sum.is_some() => {
                let name = bare(e)?;
                let j = self
                    .sums
                    .iter()
                    .position(|(s, _)| s.as_deref() == Some(name))?;
                Some(Block::GiveSum(j, Some(e.span)))
            }
            _ => Some(Block::Give(self.line(caller, e)?, None)),
        }
    }
}

impl Request {
    fn read(caller: &Caller<'_>, e: &Expr) -> Option<Self> {
        let Term::Apply(f, xs) = &e.node else {
            return None;
        };
        let Term::Specialize(_, hidden) = &f.node else {
            return None;
        };
        let (_, data, transfer) = caller.recursive(f, xs)?;
        let inputs = OperandSite::read(xs, data.len() + caller.indexed?.count());
        Some(Self {
            previous: None,
            transfer: transfer?,
            data,
            hidden: hidden.iter().map(|x| x.span).collect(),
            inputs,
            span: e.span,
        })
    }
}

impl Block {
    fn asking(request: Option<Request>, next: Self) -> Self {
        match request {
            Some(r) => Self::Ask(None, Box::new(r), Box::new(next)),
            None => next,
        }
    }

    pub(in super::super::super) fn read(
        caller: &Caller<'_>,
        ss: &[Statement],
        last: &Expr,
    ) -> Option<Self> {
        Context::default().read(caller, ss, last)
    }
}
