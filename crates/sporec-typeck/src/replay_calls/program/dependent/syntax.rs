//! Translate the declared telescope and the pattern separately. Field
//! order in a declaration determines types, order in a row determines
//! tests and lexical scope, and the body determines the actual operands.
use super::super::{bare, project, types::ordinary};
use super::signature::parameters;
use sporec_parser::{ArrowPurity, Expr, Item, Kind, Pattern, Source, Span, Statement, Term};

pub(super) enum Head {
    Tuple,
    Record(String),
    Case(String, bool),
    Boolean(bool),
}

impl Head {
    pub(super) fn named(&self, name: &str) -> bool {
        match self {
            Self::Tuple => name == "#tuple",
            Self::Record(n) | Self::Case(n, _) => n == name,
            Self::Boolean(b) => name == if *b { "Bool.True" } else { "Bool.False" },
        }
    }

    pub(super) fn constructor(&self) -> &'static str {
        match self {
            Self::Tuple | Self::Record(_) => "product′",
            Self::Case(_, true) => "(alternative right)",
            Self::Case(_, false) => "(alternative left)",
            Self::Boolean(true) => "(boolean true)",
            Self::Boolean(false) => "(boolean false)",
        }
    }
}

pub(super) struct Layout<'a> {
    pub(super) head: Head,
    pub(super) fields: Vec<(&'a str, &'a Expr)>,
}

// Keep both the enclosing record and the declarations of the
// constructors that may be tested in its first field.
#[derive(Clone, Copy)]
pub(super) struct Shapes<'a> {
    pub(super) layouts: &'a [Layout<'a>],
    pub(super) tags: &'a [Layout<'a>],
}

impl<'a> Shapes<'a> {
    pub(super) fn named(self, name: &str) -> Option<&'a Layout<'a>> {
        self.layouts
            .iter()
            .chain(self.tags)
            .find(|l| l.head.named(name))
    }

    pub(super) fn tag(self, row: &Row) -> Option<&'a Layout<'a>> {
        self.tags.get(row.tested?)
    }
}

pub(super) fn path(t: &Expr) -> Option<String> {
    if let Term::Member(x, n, ls) = &t.node {
        return ls.is_empty().then_some(format!("{}.{n}", bare(x)?));
    }
    Some(bare(t)?.to_owned())
}

fn declared(item: &Item, head: Head) -> Option<Layout<'_>> {
    let fields = item
        .members
        .iter()
        .map(|x| {
            (ordinary(x, Kind::Field) && x.members.is_empty()).then_some(())?;
            Some((x.name.node.as_str(), x.annotation.as_ref()?))
        })
        .collect::<Option<_>>()?;
    Some(Layout { head, fields })
}

impl<'a> Layout<'a> {
    pub(super) fn read(items: &'a [Item], ty: &'a Expr) -> Option<Vec<Self>> {
        if let Term::TupleType(xs) = &ty.node {
            (items.is_empty() && xs.len() >= 2).then_some(())?;
            return Some(vec![Self {
                head: Head::Tuple,
                fields: parameters(xs)?,
            }]);
        }
        let name = bare(ty)?;
        if name == "Bool" && items.is_empty() {
            return Some(
                [false, true]
                    .map(|b| Self {
                        head: Head::Boolean(b),
                        fields: vec![],
                    })
                    .into(),
            );
        }
        let [item] = items else { return None };
        (ordinary(item, Kind::Type) && item.name.node == name).then_some(())?;
        if let [group] = item.members.as_slice()
            && ordinary(group, Kind::Cases)
        {
            let [l, r] = group.members.as_slice() else {
                return None;
            };
            return [l, r]
                .into_iter()
                .enumerate()
                .map(|(i, case)| {
                    ordinary(case, Kind::Case).then_some(())?;
                    declared(
                        case,
                        Head::Case(format!("{name}.{}", case.name.node), i == 1),
                    )
                })
                .collect();
        }
        Some(vec![declared(item, Head::Record(name.to_owned()))?])
    }

    pub(super) fn index(&self, name: &str) -> Option<usize> {
        if matches!(self.head, Head::Tuple) {
            let i: usize = name.parse().ok()?;
            return (i < self.fields.len() && name == i.to_string()).then_some(i);
        }
        self.fields.iter().position(|(n, _)| name == *n)
    }

    fn pattern(&self, pat: &Pattern, tags: &[Layout<'_>]) -> Option<(String, Option<usize>)> {
        let mut tested = None;
        let mut field = |position: usize, p: &Pattern| match p {
            Pattern::Record(..) if position == 0 => {
                let (i, pat) = tags.iter().enumerate().find_map(|(i, l)| {
                    let (pat, None) = l.pattern(p, &[])? else {
                        return None;
                    };
                    Some((i, pat))
                })?;
                tested.replace(i).is_none().then_some(pat)
            }
            Pattern::Bind(_) => Some("bind".to_owned()),
            Pattern::Any => Some("wild".to_owned()),
            _ => None,
        };
        let mut tests = vec![];
        match pat {
            Pattern::Tuple(ps) if matches!(self.head, Head::Tuple) => {
                (ps.len() == self.fields.len()).then_some(())?;
                for (i, p) in ps.iter().enumerate() {
                    tests.push((0, field(i, p)?));
                }
            }
            Pattern::Record(tag, ps, rest) if self.head.named(&path(tag)?) => {
                let mut pending: Vec<_> = self.fields.iter().map(|x| x.0).collect();
                for (n, p) in ps {
                    let i = pending.iter().position(|x| *x == n.node)?;
                    pending.remove(i);
                    tests.push((i, field(self.index(&n.node)?, p)?));
                }
                (*rest || pending.is_empty()).then_some(())?;
                tests.extend(pending.iter().map(|_| (0, "omitted".to_owned())));
            }
            _ => return None,
        }
        let fields = project::columns("tuple", tests)?;
        let result = match &self.head {
            Head::Tuple | Head::Record(_) => fields,
            Head::Case(_, r) => format!("(tag {} {fields})", if *r { "right" } else { "left" }),
            Head::Boolean(b) => format!("(test {b})"),
        };
        Some((result, tested))
    }
}

pub(super) struct Row {
    pub(super) shape: usize,
    pub(super) tested: Option<usize>,
    pub(super) bindings: Vec<String>,
    pub(super) sites: Vec<Span>,
}

impl Row {
    pub(super) fn position(&self) -> usize {
        self.tested.unwrap_or(self.shape)
    }
}

pub(super) struct Body {
    pub(super) clauses: String,
    pub(super) rows: Vec<Row>,
}

// A destructuring let is checked by the same single-arm match rule.
fn rows<'a>(t: &'a Expr, subject: &str) -> Option<Vec<(&'a Pattern, &'a Expr)>> {
    let Term::Block(ss, Some(body)) = &t.node else {
        return None;
    };
    match ss.as_slice() {
        [] => {
            let Term::Match(x, arms) = &body.node else {
                return None;
            };
            (bare(x)? == subject).then_some(())?;
            arms.iter()
                .map(|a| a.guard.is_none().then_some((&a.pattern, &a.body)))
                .collect()
        }
        [
            Statement::Let {
                levels,
                pattern,
                annotation: None,
                initializer: Some(x),
            },
        ] if levels.is_empty() && bare(x)? == subject => Some(vec![(&pattern.node, body)]),
        _ => None,
    }
}

impl Body {
    pub(super) fn arm(&self, side: usize) -> Option<usize> {
        self.rows.iter().position(|row| row.position() == side)
    }

    pub(super) fn term(&self) -> String {
        format!("(match (var 0) {})", self.clauses)
    }

    pub(super) fn read(item: &Item, shapes: Shapes<'_>, constants: &[&str]) -> Option<Self> {
        let family = !constants.is_empty();
        (item.kind == Kind::Fn
            && item.source == Source::Ordinary
            && !item.erased
            && item.purity == ArrowPurity::Pure
            && item.decreases.is_none()
            && item.constraints.is_empty())
        .then_some(())?;
        let params = parameters(&item.params)?;
        let subject = params.first()?.0;
        let outer = params.iter().map(|x| x.0).chain(constants.iter().copied());
        let mut selected = Vec::new();
        let mut arms = vec![];
        for (pattern, body) in rows(item.body.as_ref()?, subject)? {
            let (shape, (pat, tested)) = shapes
                .layouts
                .iter()
                .enumerate()
                .find_map(|(i, l)| Some((i, l.pattern(pattern, shapes.tags)?)))?;
            let bindings = super::super::bindings(pattern);
            let var = |t: &Expr| {
                let name = bare(t)?;
                let i = bindings
                    .iter()
                    .position(|n| n == name)
                    .or_else(|| Some(bindings.len() + outer.clone().position(|n| n == name)?))?;
                Some(format!("(var {i})"))
            };
            let mut sites = vec![];
            let value = match &body.node {
                Term::Apply(f, args) if !family && !args.is_empty() => {
                    let mut t = var(f)?;
                    for x in args {
                        t = format!("(app {t} {})", var(x)?);
                        sites.push(x.span);
                    }
                    t
                }
                Term::Tuple(xs) if xs.is_empty() && !family => "sole".to_owned(),
                _ => var(body)?,
            };
            sites.push(body.span);
            arms.push(format!("(arm {pat} done {value} "));
            selected.push(Row {
                shape,
                tested,
                bindings,
                sites,
            });
        }
        let clauses = format!("{}end{}", arms.concat(), ")".repeat(arms.len()));
        Some(Self {
            clauses,
            rows: selected,
        })
    }
}
