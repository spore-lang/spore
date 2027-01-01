//! Keep source scopes, terminal application positions, and their checked
//! counterparts together. The two result forms share the same traversal.
use super::recursion::{Caller, specialize};
use super::{
    bare, global,
    indexed::{Callee, Indexed},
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
pub(super) struct Leaf {
    pub(super) arguments: Option<Vec<Expr>>,
    pub(super) operands: Vec<Span>,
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
                Some(args) => format!("(Positions.again {})", args.as_ref()?),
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
            let (index, arguments, terminal) =
                if bare(f) == Some(caller.indexed.map_or("refl", |i| i.callback.as_str())) {
                    let x = match caller.indexed {
                        Some(i) => i.direct(xs)?,
                        None => {
                            let [x] = xs.as_slice() else { return None };
                            x
                        }
                    };
                    (x.clone(), None, Returns::Site)
                } else {
                    let (goal, inputs) = caller.recursive(f, xs)?;
                    (goal, Some(inputs), Returns::Again(leaves.len()))
                };
            let operands = if caller.indexed.is_some_and(|i| i.count() > 0) {
                let len = xs.len() - usize::from(arguments.is_some());
                xs[..len].iter().map(|v| v.span).collect()
            } else {
                vec![]
            };
            leaves.push(Leaf {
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
    Callback(Callee<'a>),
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
            Head::Callback(c) => {
                let (actual, index) = c.index(body.unblock())?;
                (actual.is_some() == matches!(layout, Returns::Again(_))).then_some(index)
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
    // Reduce the actual checked declaration all the way to the original
    // callback or refl. The projected index has its own, independent run.
    pub(super) fn sample(&self, run: &super::Probe<'_>, input: &Subst, goal: &T) -> Option<String> {
        let c = &run.ends.checker;
        let args = run
            .ends
            .slots
            .iter()
            .map(|s| input.get(&s.key).cloned())
            .collect::<Option<Vec<_>>>()?;
        let actual = if let Some(i) = &self.indexed {
            i.delivered(run, args)?
        } else {
            let call = T::from(Form::Global(self.owner.clone(), vec![])).call(args);
            let head = c.observe_head(run.env, &call, &RefCell::default())?;
            refl_argument(&head, &run.ends.ty, "builtin.Id.refl")?.clone()
        };
        run.compare(goal, &actual)?.then_some(())?;
        run.value(&actual, &RefCell::default())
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
                    Some(seq(xs
                        .iter()
                        .zip(ts)
                        .map(|(x, t)| scope.term(names, x, t)))?)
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
