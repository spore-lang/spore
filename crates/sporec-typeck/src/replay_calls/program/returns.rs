//! Keep source scopes, terminal application positions, and their checked
//! counterparts together. The two result forms share the same traversal.
use super::recursion::Caller;
use super::{
    bare, global,
    indexed::{Callee, Continuation, Indexed, Transfer},
    instances::Instance,
    local::Visit,
    project, seq,
    types::Types,
};
use crate::core::{Form, Subst, T};
use sporec_parser::{Expr, Item, Pattern, Span, Statement, Term};
use std::cell::RefCell;

// Erase only the terminal application, preserving every scrutinee, ordered
// pattern and guard. The image projection below independently checks
// the head, level and implicit carrier for each accepted leaf.
#[derive(Clone)]
pub(super) struct OperandSite {
    pub(super) argument: Span,
    pub(super) body: Option<Span>,
}

impl OperandSite {
    pub(super) fn read(xs: &[Expr], first: usize) -> Vec<Self> {
        xs.iter()
            .enumerate()
            .map(|(j, v)| Self {
                argument: v.span,
                body: match &v.node {
                    Term::Lambda { body, .. } if j >= first => Some(body.span),
                    _ => None,
                },
            })
            .collect()
    }

    pub(super) fn failed(&self, span: Span) -> bool {
        self.argument == span || self.body == Some(span)
    }
}

#[derive(Clone)]
pub(super) struct Leaf {
    pub(super) block: Option<super::indexed::block::Block>,
    pub(super) arguments: Option<Vec<Expr>>,
    pub(super) hidden: Vec<Span>,
    pub(super) operands: Vec<OperandSite>,
    pub(super) transfer: Option<Transfer>,
    pub(super) post: Option<Continuation>,
    pub(super) span: Span,
    pub(super) path: Vec<usize>,
    pub(super) groups: Vec<Vec<String>>,
}

impl Leaf {
    pub(super) fn path(&self) -> Option<String> {
        seq(self.path.iter().map(|i| Some(i.to_string())))
    }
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
    Site(usize),
    Again(usize),
    Block(usize),
    Binding(Box<Self>),
    Rows(Vec<Self>),
}

impl Returns {
    fn encode(&self, calls: &[Option<String>]) -> Option<String> {
        Some(match self {
            Self::Site(_) => "Positions.site".into(),
            Self::Block(i) => match calls.get(*i) {
                Some(call) => call.clone()?,
                None => format!("(Positions.terminal (laterLeaf {i}))"),
            },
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

pub(super) fn contains_child(e: &Expr, name: &str) -> bool {
    let Term::Apply(f, xs) = &e.node else {
        return false;
    };
    matches!(&f.node,Term::Specialize(target,_) if bare(target)==Some(name))
        || xs.iter().any(|x| contains_child(x, name))
}

fn block(
    caller: &Caller<'_>,
    post: &[Statement],
    last: &Expr,
    path: &[usize],
    groups: &[Vec<String>],
    leaves: &mut Vec<Leaf>,
) -> Option<(Expr, Returns)> {
    let b = super::indexed::block::Block::read(caller, post, last)?;
    let i = leaves.len();
    leaves.push(Leaf {
        span: b.span()?.merge(last.span),
        block: Some(b),
        arguments: None,
        hidden: vec![],
        operands: vec![],
        transfer: None,
        post: None,
        path: path.to_vec(),
        groups: groups.to_vec(),
    });
    Some((caller.goal.clone(), Returns::Block(i)))
}

fn continued(
    caller: &Caller<'_>,
    post: &[Statement],
    last: &Expr,
    path: &mut Vec<usize>,
    groups: &mut Vec<Vec<String>>,
    leaves: &mut Vec<Leaf>,
) -> Option<(Expr, Returns)> {
    if caller.indexed?.branching {
        return block(caller, post, last, path, groups, leaves);
    }
    let (child, after) = Continuation::read(caller.indexed?, caller.goal, post, last)?;
    let (value, shape) = witnesses(caller, child, path, groups, leaves)?;
    let Returns::Again(i) = shape else {
        return None;
    };
    let leaf = leaves.get_mut(i)?;
    leaf.post.is_none().then_some(())?;
    leaf.post = Some(after);
    Some((value, shape))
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
            // Keep the ordinary lexical prefix. Once the child is
            // bound, the remaining computations belong to its return
            // path and must be checked with that binder in scope.
            let start = ss
                .iter()
                .position(|s| {
                    matches!(s,Statement::Let {initializer:Some(x),..}
                if contains_child(x,caller.name))
                })
                .unwrap_or(ss.len());
            let (ss, post) = ss.split_at(start);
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
            let (value, mut returns) = if post.is_empty() {
                witnesses(caller, last, path, groups, leaves)?
            } else {
                continued(caller, post, last, path, groups, leaves)?
            };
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
                sporec_parser::expr(Term::Block(ss.to_vec(), Some(value)), e.span),
                returns,
            ))
        }
        Term::Match(subject, _)
            if caller.indexed.is_some_and(|i| i.branching)
                && contains_child(subject, caller.name) =>
        {
            block(caller, &[], e, path, groups, leaves)
        }
        Term::Record(..) | Term::Apply(..) if caller.indexed.is_some_and(|i| i.branching) => {
            block(caller, &[], e, path, groups, leaves)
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
            if bare(f).is_some() && contains_child(e, caller.name) {
                return continued(caller, &[], e, path, groups, leaves);
            }
            let (index, arguments, transfer, terminal) =
                if bare(f) == Some(caller.indexed.map_or("refl", |i| i.callback())) {
                    let x = match caller.indexed {
                        Some(i) => i.direct(xs)?,
                        None => {
                            let [x] = xs.as_slice() else { return None };
                            x
                        }
                    };
                    (x.clone(), None, None, Returns::Site(leaves.len()))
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
            let operands = caller.indexed.map_or_else(Vec::new, |indexed| {
                OperandSite::read(
                    xs,
                    arguments.as_ref().map_or(xs.len(), Vec::len) + indexed.count(),
                )
            });
            leaves.push(Leaf {
                block: None,
                transfer,
                post: None,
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

pub(super) fn refl_argument<'a>(t: &'a T, ty: &T, expected: &str) -> Option<&'a T> {
    let Form::Call(f, args) = &**t else {
        return None;
    };
    let [z] = args.as_slice() else { return None };
    let (name, [_], [u]) = global(f, 0)? else {
        return None;
    };
    (name == expected && u == ty).then_some(z)
}

// Substitute at exactly the terminal positions. Witnesses and
// selectors share every checked let, scrutinee, guard and row.
impl Returns {
    pub(super) fn project(
        &self,
        body: &T,
        terminal: &impl Fn(&T, usize, bool) -> Option<T>,
    ) -> Option<T> {
        let body = body.unblock();
        match (self, &**body) {
            (Self::Binding(next), Form::Let(k, x, b)) => {
                Some(Form::Let(k.clone(), x.clone(), next.project(b, terminal)?).into())
            }
            (Self::Rows(rows), Form::Match(x, bs)) if rows.len() == bs.len() => {
                let mut arms = bs.clone();
                for ((_, b), shape) in arms.iter_mut().zip(rows) {
                    *b = shape.project(b, terminal)?;
                }
                Some(Form::Match(x.clone(), arms).into())
            }
            (Self::Site(i) | Self::Block(i), _) => terminal(body, *i, false),
            (Self::Again(i), _) => terminal(body, *i, true),
            _ => None,
        }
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
    pub(super) fn indexed_return(
        &self,
        c: Callee<'_>,
        body: &T,
        output: impl Fn(usize, &T, T) -> Option<T>,
    ) -> Option<T> {
        self.returns.project(body, &|t, i, recursive| {
            let site = self.leaves.get(i)?;
            if let Some(block) = &site.block {
                block.checked(c, t)?;
                return output(i, t, c.leading().clone());
            }
            (recursive == site.transfer.is_some()).then_some(())?;
            let call = match &site.post {
                Some(post) => post.checked(c, t)?,
                None => t,
            };
            let (_, index) = c.index(call, site.transfer.as_ref())?;
            output(i, call, index)
        })
    }

    pub(super) fn branching(&self) -> bool {
        self.indexed.as_ref().is_some_and(|s| s.branching)
    }

    pub(super) fn changing(&self) -> bool {
        self.branching()
            || self.indexed.as_ref().is_some_and(|i| !i.standard())
            || self.leaves.iter().any(|site| {
                site.post.is_some() || site.transfer.as_ref().is_some_and(|t| !t.identity())
            })
    }

    // A weak-head trace of the result may force the child zero or many
    // times. Follow the actual child one step at a time instead.
    // This cap is only for generating closed examples. Exhaustion emits
    // no certificate; the open proof derives the chain by termination.
    pub(super) fn itinerary(
        &self,
        run: &super::Probe<'_>,
        selector: &T,
        input: &Subst,
        goal: &T,
    ) -> Option<(String, String)> {
        let callee = self.indexed.as_ref()?.header(&run.ends.checker)?;
        let mut sub = input.clone();
        let mut visits = Vec::new();
        let mut children = Vec::new();
        let slots = &run.ends.slots;
        for _ in 0..4096 {
            let (i, call) = super::indexed::block::select(run, &selector.sub(&sub))?;
            let site = self.leaves.get(i)?;
            let args = seq(slots
                .iter()
                .map(|s| run.value(sub.get(&s.key)?, &RefCell::default())))?;
            visits.push(format!("({} , {args})", site.path()?));
            if site.arguments.is_none() {
                return Some((
                    seq(visits.into_iter().map(Some))?,
                    seq(children.into_iter().map(Some))?,
                ));
            }
            let (next, observation) = callee.child(run, goal, &call)?;
            children.push(observation);
            sub = next;
        }
        None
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
            let response = i.delivered(run, args, goal)?;
            let (actual, term) = (response.leading, response.value?);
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
            if let Some(block) = &site.block {
                let locals = visit.telescope(&site.groups)?;
                let scope = project::Scope::lexical(schema, &locals)?;
                let code = block.code(
                    &scope,
                    names,
                    visit.arguments.as_deref()?,
                    (visit.pair == (false, false)).then_some(calls.len()),
                )?;
                calls.push(Some(format!("(Positions.returning {code})")));
                continue;
            }
            calls.push(match (&site.arguments, &visit.arguments) {
                (None, None) => None,
                (Some(xs), Some(ts)) if xs.len() == ts.len() => {
                    let locals = visit.telescope(&site.groups)?;
                    let scope = project::Scope::lexical(schema, &locals)?;
                    let data = seq(xs.iter().zip(ts).map(|(x, t)| scope.term(names, x, t)))?;
                    Some(match &site.transfer {
                        Some(transfer) if !transfer.identity() || site.post.is_some() => {
                            transfer.code(Some(&data), site.post.as_ref())?
                        }
                        _ => format!("(Positions.again {data})"),
                    })
                }
                // The expressions are present in the source, but
                // there are no checked data operands at this position.
                (Some(_), None) if visit.pair == (false, false) => {
                    Some(site.transfer.as_ref()?.code(None, None)?)
                }
                _ => return None,
            });
        }
        self.returns.encode(&calls)
    }
}

pub(super) fn syntax(items: &[Item]) -> Option<Source> {
    let (caller, declarations) = items.split_last()?;
    let (left, right, indexed, params) =
        if let Term::Operator(op, ends) = &caller.annotation.as_ref()?.node {
            let [left, right] = ends.as_slice() else {
                return None;
            };
            (project::helper(caller) && caller.generics.is_empty() && op == "~=").then_some(())?;
            (left.clone(), right.clone(), None, caller.params.as_slice())
        } else {
            let (indexed, goal) = Indexed::read(caller, declarations)?;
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
        dependent: indexed.is_some() || !matches!(returns, Returns::Site(_)),
        returns,
        indexed,
    })
}
