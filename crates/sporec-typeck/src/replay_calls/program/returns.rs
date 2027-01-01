//! Keep source scopes, terminal application positions, and their checked
//! counterparts together. The two result forms share the same traversal.
use super::recursion::{Caller, specialize};
use super::{
    bare, global,
    indexed::{Callee, Indexed, Transfer},
    instances::Instance,
    local::Visit,
    project, seq,
    types::Types,
};
use crate::core::{Form, Slot, Subst, T};
use sporec_parser::{Expr, Item, Pattern, Span, Statement, Term};
use std::cell::RefCell;

// Erase only the terminal application, preserving every scrutinee, ordered
// pattern and guard. The image projection below independently checks
// the head, level and implicit carrier for each accepted leaf.
pub(super) struct OperandSite {
    pub(super) argument: Span,
    pub(super) body: Option<Span>,
}

impl OperandSite {
    pub(super) fn failed(&self, span: Span) -> bool {
        self.argument == span || self.body == Some(span)
    }
}

pub(super) struct Leaf {
    pub(super) arguments: Option<Vec<Expr>>,
    pub(super) hidden: Vec<Span>,
    pub(super) operands: Vec<OperandSite>,
    pub(super) transfer: Option<Transfer>,
    pub(super) span: Span,
    pub(super) path: Vec<usize>,
    pub(super) groups: Vec<Vec<String>>,
}

pub(super) fn bindings(p: &Pattern) -> Vec<String> {
    match p {
        Pattern::Bind(n) => vec![n.clone()],
        Pattern::Tuple(ps) => ps.iter().flat_map(bindings).collect(),
        Pattern::Record(_, ps, _) => ps.iter().flat_map(|(_, p)| bindings(p)).collect(),
        Pattern::Default | Pattern::Any | Pattern::Number(_) => vec![],
    }
}

// Keep the positions of the actual terminal applications. In
// particular k(if b { x } else { y }) contributes exactly one site.
pub(super) enum Returns {
    Site,
    Again(usize),
    Binding(Box<Self>),
    Rows(Vec<Self>),
}

impl Returns {
    fn encode(&self, calls: &[Option<String>]) -> Option<String> {
        Some(match self {
            Self::Site => "Positions.site".into(),
            Self::Again(i) => match calls.get(*i) {
                Some(args) => args.clone()?,
                None => "Positions.deferred".into(),
            },
            Self::Binding(next) => format!("(Positions.binding {})", next.encode(calls)?),
            Self::Rows(rows) => {
                let mut arms = "Positions.end′".to_owned();
                for row in rows.iter().rev() {
                    arms = format!("(Positions.row {} {arms})", row.encode(calls)?);
                }
                format!("(Positions.split {arms})")
            }
        })
    }
}

fn witnesses(
    caller: &Caller<'_>,
    e: &Expr,
    path: &mut Vec<usize>,
    groups: &mut Vec<Vec<String>>,
    leaves: &mut Vec<Leaf>,
) -> Option<(Expr, Returns)> {
    match &e.node {
        Term::Block(ss, Some(last)) => {
            let depth = path.len();
            let outer = groups.len();
            for s in ss {
                let Statement::Let { pattern, .. } = s else {
                    return None;
                };
                groups.push(bindings(&pattern.node));
                // A destructuring let enters the single arm checked by block.
                if !matches!(pattern.node, Pattern::Bind(_)) {
                    path.push(0);
                }
            }
            let (value, mut returns) = witnesses(caller, last, path, groups, leaves)?;
            for s in ss.iter().rev() {
                let Statement::Let { pattern, .. } = s else {
                    return None;
                };
                returns = if matches!(pattern.node, Pattern::Bind(_)) {
                    Returns::Binding(Box::new(returns))
                } else {
                    Returns::Rows(vec![returns])
                };
            }
            groups.truncate(outer);
            path.truncate(depth);
            if ss.is_empty() {
                return Some((value, returns));
            }
            Some((
                sporec_parser::expr(Term::Block(ss.clone(), Some(value)), e.span),
                returns,
            ))
        }
        Term::If(None, ..) => witnesses(caller, &project::conditional(e)?, path, groups, leaves),
        Term::Match(x, bs) => {
            let mut arms = bs.clone();
            let mut children = vec![];
            for (i, arm) in arms.iter_mut().enumerate() {
                path.push(i);
                let outer = groups.len();
                groups.push(bindings(&arm.pattern));
                if let Some(guard) = &arm.guard {
                    groups.push(bindings(&guard.pattern));
                }
                let (body, shape) = witnesses(caller, &arm.body, path, groups, leaves)?;
                arm.body = body;
                children.push(shape);
                groups.truncate(outer);
                path.pop();
            }
            Some((
                sporec_parser::expr(Term::Match(x.clone(), arms), e.span),
                Returns::Rows(children),
            ))
        }
        Term::Apply(f, xs) => {
            let (index, arguments, transfer, terminal) =
                if bare(f) == Some(caller.indexed.map_or("refl", |i| i.callback())) {
                    let x = match caller.indexed {
                        Some(i) => i.direct(xs)?,
                        None => {
                            let [x] = xs.as_slice() else { return None };
                            x
                        }
                    };
                    (x.clone(), None, None, Returns::Site)
                } else {
                    let (goal, inputs, transfer) = caller.recursive(f, xs)?;
                    (goal, Some(inputs), transfer, Returns::Again(leaves.len()))
                };
            let hidden = match &f.node {
                Term::Specialize(_, args) if transfer.is_some() => {
                    args.iter().map(|x| x.span).collect()
                }
                _ => vec![],
            };
            let operands = if let Some(indexed) = caller.indexed {
                let first = arguments.as_ref().map_or(xs.len(), Vec::len) + indexed.count();
                xs.iter()
                    .enumerate()
                    .map(|(j, v)| OperandSite {
                        argument: v.span,
                        body: match &v.node {
                            Term::Lambda { body, .. } if j >= first => Some(body.span),
                            _ => None,
                        },
                    })
                    .collect()
            } else {
                vec![]
            };
            leaves.push(Leaf {
                transfer,
                hidden,
                operands,
                arguments,
                span: e.span,
                path: path.clone(),
                groups: groups.clone(),
            });
            Some((index, terminal))
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(super) enum Head<'a> {
    Callback(Callee<'a>, &'a [Leaf]),
    Identity {
        owner: &'a str,
        slots: &'a [Slot],
        ty: &'a T,
        left: &'a T,
    },
}

fn refl_argument<'a>(t: &'a T, ty: &T, expected: &str) -> Option<&'a T> {
    let Form::Call(f, args) = &**t else {
        return None;
    };
    let [z] = args.as_slice() else { return None };
    let (name, [_], [u]) = global(f, 0)? else {
        return None;
    };
    (name == expected && u == ty).then_some(z)
}

pub(super) fn checked_witness(body: &T, head: Head<'_>, layout: &Returns) -> Option<T> {
    match (&**body.unblock(), layout) {
        (Form::Let(k, x, b), Returns::Binding(next)) => {
            Some(Form::Let(k.clone(), x.clone(), checked_witness(b, head, next)?).into())
        }
        (Form::Match(x, bs), Returns::Rows(rows)) if rows.len() == bs.len() => {
            let mut arms = bs.clone();
            for ((_, b), shape) in arms.iter_mut().zip(rows) {
                *b = checked_witness(b, head, shape)?;
            }
            Some(Form::Match(x.clone(), arms).into())
        }
        (Form::Call(f, args), Returns::Site | Returns::Again(_)) => match head {
            Head::Callback(c, sites) => {
                let transfer = match layout {
                    Returns::Site => None,
                    Returns::Again(i) => Some(sites.get(*i)?.transfer.as_ref()?),
                    _ => return None,
                };
                let (_, index) = c.index(body.unblock(), transfer)?;
                Some(index)
            }
            Head::Identity {
                owner, slots, left, ..
            } if matches!(layout, Returns::Again(_)) => {
                let (name, [], []) = global(f, 0)? else {
                    return None;
                };
                (name == owner).then_some(())?;
                Some(left.sub(&specialize(slots, args)?))
            }
            Head::Identity { ty, .. } => refl_argument(body.unblock(), ty, "builtin.refl").cloned(),
        },
        _ => None,
    }
}

pub(super) struct Source {
    pub(super) owner: String,
    pub(super) terms: [Expr; 3],
    pub(super) returns: Returns,
    pub(super) leaves: Vec<Leaf>,
    pub(super) dependent: bool,
    pub(super) indexed: Option<Indexed>,
}

impl Source {
    pub(super) fn changing(&self) -> bool {
        self.indexed.as_ref().is_some_and(|i| !i.standard())
            || self
                .leaves
                .iter()
                .filter_map(|site| site.transfer.as_ref())
                .any(|t| !t.identity())
    }

    // Reduce the actual declaration to its final head, including
    // every beta-reduced field. Check the index independently.
    pub(super) fn sample(
        &self,
        run: &super::Probe<'_>,
        input: &Subst,
        goal: &T,
    ) -> Option<(String, Option<String>)> {
        let c = &run.ends.checker;
        let args = run
            .ends
            .slots
            .iter()
            .map(|s| input.get(&s.key).cloned())
            .collect::<Option<Vec<_>>>()?;
        let (actual, returned) = if let Some(i) = &self.indexed {
            let (actual, term) = i.delivered(run, args, goal)?;
            if !self.changing() {
                i.unchanged(&term)?;
            }
            (actual, Some(term.code()?))
        } else {
            let call = T::from(Form::Global(self.owner.clone(), vec![])).call(args);
            let head = c.observe_head(run.env, &call, &RefCell::default())?;
            (
                refl_argument(&head, &run.ends.ty, "builtin.Id.refl")?.clone(),
                None,
            )
        };
        run.compare(goal, &actual)?.then_some(())?;
        Some((run.value(&actual, &RefCell::default())?, returned))
    }

    // Read the actual operands as a second telescope. Even an argument
    // ignored by the result must be present in the recursive transfer.
    pub(super) fn layout(
        &self,
        schema: &Types,
        names: &[Instance],
        prefix: &[Visit],
    ) -> Option<String> {
        let mut calls = vec![];
        for (site, visit) in self.leaves.iter().zip(prefix) {
            calls.push(match (&site.arguments, &visit.arguments) {
                (None, None) => None,
                (Some(xs), Some(ts)) if xs.len() == ts.len() => {
                    let locals = visit.telescope(&site.groups)?;
                    let scope = project::Scope::lexical(schema, &locals)?;
                    let data = seq(xs.iter().zip(ts).map(|(x, t)| scope.term(names, x, t)))?;
                    Some(match &site.transfer {
                        Some(transfer) if !transfer.identity() => transfer.code(Some(&data))?,
                        _ => format!("(Positions.again {data})"),
                    })
                }
                // The expressions are present in the source, but
                // there are no checked data operands at this position.
                (Some(_), None) if visit.pair == (false, false) => {
                    Some(site.transfer.as_ref()?.code(None)?)
                }
                _ => return None,
            });
        }
        self.returns.encode(&calls)
    }
}

pub(super) fn syntax(caller: &Item) -> Option<Source> {
    let (left, right, indexed, params) =
        if let Term::Operator(op, ends) = &caller.annotation.as_ref()?.node {
            let [left, right] = ends.as_slice() else {
                return None;
            };
            (project::helper(caller) && caller.generics.is_empty() && op == "~=").then_some(())?;
            (left.clone(), right.clone(), None, caller.params.as_slice())
        } else {
            let (indexed, goal) = Indexed::read(caller)?;
            let data = indexed.inputs(&caller.params)?;
            (goal.clone(), goal, Some(indexed), data)
        };
    let body = caller.body.as_ref()?;
    let Term::Block(_, Some(_)) = &body.node else {
        return None;
    };
    let mut leaves = vec![];
    let (witness, returns) = witnesses(
        &Caller {
            name: &caller.name.node,
            params,
            goal: &left,
            indexed: indexed.as_ref(),
        },
        body,
        &mut vec![],
        &mut vec![params.iter().map(|p| p.name.node.clone()).collect()],
        &mut leaves,
    )?;
    Some(Source {
        owner: format!("#root.{}", caller.name.node),
        terms: [left, right, witness],
        leaves,
        dependent: indexed.is_some() || !matches!(returns, Returns::Site),
        returns,
        indexed,
    })
}
