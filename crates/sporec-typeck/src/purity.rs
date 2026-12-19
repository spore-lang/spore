//! A normalized symbolic join. The empty join is Pure. A single
//! Runtime absorbs all variables, including after substitution.
use super::*;

#[derive(
    Default, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct Purity(BTreeSet<T>);

impl Purity {
    pub fn is_pure(&self) -> bool {
        self.0.is_empty()
    }
    pub fn is_runtime(&self) -> bool {
        self.0.first().is_some_and(|t| t.is("Runtime"))
    }
    pub(super) fn runtime() -> Self {
        Self(BTreeSet::from([T::named("Runtime")]))
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = &T> {
        self.0.iter()
    }
    pub(super) fn is_subset(&self, bound: &Self) -> bool {
        bound.is_runtime() || self.0.is_subset(&bound.0)
    }
    pub(super) fn merge(&mut self, other: Self) {
        if other.is_runtime() {
            *self = other;
        } else if !self.is_runtime() {
            self.0.extend(other.0);
        }
    }
    pub(super) fn term(&self) -> T {
        match self.0.len() {
            0 => T::named("Pure"),
            1 => self.0.first().unwrap().clone(),
            _ => Nominal("#purity".into(), self.iter().cloned().collect()).into(),
        }
    }
    pub(super) fn sub(&self, sub: &Subst) -> Self {
        self.iter().map(|t| t.sub(sub)).collect()
    }
    pub(super) fn pure(&self, span: Span) -> Result<()> {
        if self.is_pure() {
            Ok(())
        } else {
            Err(error(
                span,
                "effectful_index",
                "a static computation must be pure and total",
            ))
        }
    }
}

impl FromIterator<T> for Purity {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let mut join = Self::default();
        for t in items {
            if t.is("Runtime") {
                return Self::runtime();
            } else if t.is("#purity") {
                join.merge(t.args().iter().cloned().collect());
            } else if !t.is("Pure") {
                join.0.insert(t);
            }
        }
        join
    }
}

impl Checker {
    pub(super) fn purity(&self, env: &Env, arrow: &ast::ArrowPurity) -> Result<Purity> {
        match arrow {
            ast::ArrowPurity::Pure => Ok(Purity::default()),
            ast::ArrowPurity::Runtime => Ok(Purity::runtime()),
            ast::ArrowPurity::Explicit(terms) => self.join_purity(env, terms),
        }
    }
    fn join_purity(&self, env: &Env, terms: &[Expr]) -> Result<Purity> {
        terms.iter().map(|x| self.purity_atom(env, x)).collect()
    }

    pub(super) fn purity_atom(&self, env: &Env, x: &Expr) -> Result<T> {
        match &x.node {
            Term::PurityJoin(xs) => return Ok(self.join_purity(env, xs)?.term()),
            Term::Name(n, levels) if levels.is_empty() => {
                if let Some(v) = env.locals.get(n) {
                    if v.ty.is("Purity") {
                        return Ok(v.term.clone());
                    }
                } else if matches!(n.as_str(), "Pure" | "Runtime") {
                    return Ok(T::named(n));
                }
            }
            _ => {}
        }
        Err(error(
            x.span,
            "invalid_purity",
            "expected Pure, Runtime or a purity parameter",
        ))
    }
}
