//! Read the published definition independently of the live observations.
//! Source ordinals must name the very same binders in the checked body.
use super::super::{Callee, scope};
use super::{Block, Form, Line, Split, Sum, T};
use crate::core::Pat;

#[derive(Default, Clone)]
struct Keys<'a> {
    saved: Vec<&'a str>,
    sums: Vec<Option<&'a str>>,
}

fn binder<'t>(key: &'t str, name: &str) -> Option<&'t str> {
    (key.split_once('#')?.1 == name).then_some(key)
}

impl Keys<'_> {
    fn line(&mut self, callee: Callee<'_>, line: &Line, value: &T) -> Option<()> {
        let scope = scope(callee.fields, callee.functions);
        let mut inner = line.embedded.iter();
        let expr = scope.expression(
            value,
            &scope.fields,
            &|key| self.saved.iter().position(|k| *k == key),
            &|t| t == callee.goal,
            &mut |call| {
                let (slot, request) = inner.next()?;
                callee.index(call, Some(&request.transfer))?;
                Some(super::Operand::Saved(*slot))
            },
        )?;
        self.saved
            .resize(self.saved.len() + line.embedded.len(), "");
        (expr == line.value && inner.next().is_none()).then_some(())
    }
}

impl<'t> Keys<'t> {
    fn split<B>(
        &self,
        sum: &Sum,
        branch: &Split<B>,
        t: &'t T,
        read: impl Fn(Self, &B, &'t T) -> Option<()>,
    ) -> Option<()> {
        let Form::Match(x, arms) = &**t else {
            return None;
        };
        match (&branch.subject, self.sums.get(branch.index)?) {
            (Some(_), Some(key)) if x == &T::local(key) => {}
            (None, None) if branch.index + 1 == self.sums.len() => {}
            _ => return None,
        }
        (arms.len() == branch.rows.len()).then_some(())?;
        for (row, (arm, body)) in branch.rows.iter().zip(arms) {
            let Pat::Record(tag, parts) = &arm.pattern else {
                return None;
            };
            arm.guards.is_empty().then_some(())?;
            let mut inner = self.clone();
            match (row.binder.as_ref(), tag.as_str(), parts.as_slice()) {
                (Some(name), t, [(field, Pat::Bind(k))])
                    if t == sum.some && field == &sum.field =>
                {
                    inner.saved.push(binder(k, name)?)
                }
                (None, t, []) if t == sum.none => {}
                _ => return None,
            }
            read(inner, &row.body, body)?;
        }
        Some(())
    }

    fn check(mut self, c: Callee<'_>, code: &Block, t: &'t T) -> Option<()> {
        use Block::*;
        let t = t.unblock();
        match (code, &**t) {
            (Give(l, None), _) => self.line(c, l, t),
            (Give(_, Some(_)) | Nothing(_), _) => {
                let (ty, payload) = c.source.sum.as_ref()?.fields(t)?;
                (ty == c.source.payload(c.result)?).then_some(())?;
                match (code, payload) {
                    (Give(l, _), Some(x)) => self.line(c, l, x),
                    (Nothing(_), None) => Some(()),
                    _ => None,
                }
            }
            (Define(name, line, next), Form::Let(key, value, b)) => {
                self.line(c, line, value)?;
                self.saved.push(binder(key, name)?);
                self.check(c, next, b)
            }
            (Ask(Some(name), request, next), Form::Let(key, call, b)) => {
                c.index(call, Some(&request.transfer))?;
                let key = binder(key, name)?;
                if c.source.sum.is_some() {
                    self.sums.push(Some(key));
                } else {
                    self.saved.push(key);
                }
                self.check(c, next, b)
            }
            (Ask(None, request, next), _) => {
                c.index(next.immediate(t)?, Some(&request.transfer))?;
                self.sums.push(None);
                self.check(c, next, t)
            }
            (GiveSum(j, span), _) => match (span, self.sums.get(*j)?) {
                (Some(_), Some(key)) => (t == &T::local(key)).then_some(()),
                (None, None) if *j + 1 == self.sums.len() => Some(()),
                _ => None,
            },
            (Inspect(branch), _) => self.split(c.source.sum.as_ref()?, branch, t, |inner, b, u| {
                inner.check(c, b, u)
            }),
            (BindMatch(name, branch, next), Form::Let(key, value, b)) => {
                self.split(c.source.sum.as_ref()?, branch, value, |mut inner, l, u| {
                    inner.line(c, l, u)
                })?;
                self.saved.push(binder(key, name)?);
                self.check(c, next, b)
            }
            _ => None,
        }
    }
}

impl Block {
    pub(in super::super::super) fn checked(&self, callee: Callee<'_>, body: &T) -> Option<()> {
        Keys::default().check(callee, self, body)
    }
}
