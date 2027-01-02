//! Replay the actual selector without requiring the result to force any
//! particular call. A tag protects the body of the selected branch until
//! each independent request has been observed, even for unused lets.
use super::super::super::{Probe, Source, project, seq};
use super::super::{Callee, Response};
use super::{Block, Form, Operand, Split, T};
use crate::core::Subst;
use std::cell::RefCell;

pub(in super::super) fn tagged(i: usize, body: &T) -> T {
    let fields = vec![
        ("0".into(), Form::Integer(i.into()).into()),
        ("1".into(), body.clone()),
    ];
    Form::Record(T::named("#tuple"), fields).into()
}

pub(in super::super::super) fn select(run: &Probe<'_>, t: &T) -> Option<(usize, T)> {
    let reduced = head(run, t)?;
    let [(_, tag), (_, body)] = project::tuple(&reduced, 2)? else {
        return None;
    };
    let Form::Integer(j) = &**tag else {
        return None;
    };
    Some((usize::try_from(j).ok()?, body.clone()))
}

fn head(run: &Probe<'_>, t: &T) -> Option<T> {
    run.ends
        .checker
        .observe_head(run.env, t, &RefCell::default())
}

impl Response {
    fn choice(&self) -> Option<String> {
        Some(match &self.value {
            Some(v) => format!("(hit {})", v.code()?),
            None => "miss".into(),
        })
    }
}

// Positions are determined by the visited source constructs, not by
// the (possibly equal) arguments, tags or answers of two calls.
struct Activation {
    row: String,
    path: Vec<usize>,
    sums: Vec<(T, bool)>,
}

struct Replay<'a, 'p> {
    run: &'a Probe<'p>,
    source: &'a Source,
    selector: &'a T,
    goal: &'a T,
    callee: Callee<'a>,
    events: Vec<String>,
    remaining: usize,
    ancestry: Vec<String>,
}

impl Replay<'_, '_> {
    fn enter(&mut self, response: &Response) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        (self.ancestry.len() <= 64).then_some(())?;
        let (i, body) = select(self.run, &self.selector.sub(&response.substitution))?;
        let leaf = self.source.leaves.get(i)?;
        let args = seq(self.run.ends.slots.iter().map(|s| {
            self.run
                .value(response.substitution.get(&s.key)?, &RefCell::default())
        }))?;
        let address = seq(self.ancestry.iter().rev().cloned().map(Some))?;
        let mut active = Activation {
            row: leaf.path()?,
            path: vec![],
            sums: vec![],
        };
        self.events
            .push(format!("(Run.enter ({address} , {} , {args}))", active.row));
        self.evaluate(leaf.block.as_ref()?, &body, &mut active, response)
    }

    fn selected<B>(&mut self, branch: &Split<B>, t: &T, active: &Activation) -> Option<(usize, T)> {
        let Form::Match(subject, arms) = &**t else {
            return None;
        };
        let j = branch.index;
        let (call, some) = active.sums.get(j)?;
        self.run.compare(call, subject)?.then_some(())?;
        let reduced = head(self.run, subject)?;
        let (_, payload) = self.callee.source.sum.as_ref()?.fields(&reduced)?;
        (payload.is_some() == *some).then_some(())?;
        let mut tagged_arms = arms.clone();
        for (i, (_, body)) in tagged_arms.iter_mut().enumerate() {
            *body = tagged(i, body);
        }
        let (i, body) = select(self.run, &Form::Match(subject.clone(), tagged_arms).into())?;
        (branch.rows.get(i)?.binder.is_some() == *some).then_some(())?;
        self.events.push(format!("(Run.selected {j} {i})"));
        Some((i, body))
    }

    fn evaluate(
        &mut self,
        code: &Block,
        t: &T,
        active: &mut Activation,
        result: &Response,
    ) -> Option<()> {
        let t = t.unblock();
        match (code, &**t) {
            (
                Block::Define(..) | Block::BindMatch(..) | Block::Ask(Some(_), ..),
                Form::Let(key, rhs, tail),
            ) => {
                let next = match code {
                    Block::Ask(_, _, next) => {
                        self.ask(rhs, active)?;
                        next
                    }
                    Block::BindMatch(_, branch, next) => {
                        let (_, chosen) = self.selected(branch, rhs, active)?;
                        self.run.compare(rhs, &chosen)?.then_some(())?;
                        let v = self.callee.read(
                            &self.run.ends.checker,
                            self.run.env,
                            self.goal,
                            &chosen,
                        )?;
                        self.events
                            .push(format!("(Run.bound-result {})", v.code()?));
                        active.path.push(2);
                        next
                    }
                    Block::Define(_, line, next) => {
                        self.embedded(
                            &line.value,
                            rhs,
                            line.embedded.first().map(|(j, _)| *j),
                            active,
                        )?;
                        active.path.push(0);
                        next
                    }
                    _ => return None,
                };
                let keep = T::from(Form::Let(key.clone(), rhs.clone(), tagged(0, tail)));
                let (_, body) = select(self.run, &keep)?;
                self.evaluate(next, &body, active, result)
            }
            (Block::Ask(None, _, next), _) => {
                self.ask(next.immediate(t)?, active)?;
                self.evaluate(next, t, active, result)
            }
            (Block::Inspect(branch), _) => {
                let (i, body) = self.selected(branch, t, active)?;
                active.path.push(i);
                self.evaluate(&branch.rows.get(i)?.body, &body, active, result)
            }
            (Block::GiveSum(j, _), _) => {
                let (call, _) = active.sums.get(*j)?;
                self.run.compare(t, call)?.then_some(())
            }
            (Block::Give(..) | Block::Nothing(_), _) => {
                if let Block::Give(line, _) = code {
                    self.embedded(
                        &line.value,
                        t,
                        line.embedded.first().map(|(j, _)| *j),
                        active,
                    )?;
                }
                let head = head(self.run, t)?;
                let value = if let Some(sum) = &self.callee.source.sum {
                    sum.fields(&head)?.1
                } else {
                    Some(&head)
                };
                let observed = match value {
                    Some(x) => Some(self.callee.read(
                        &self.run.ends.checker,
                        self.run.env,
                        self.goal,
                        x,
                    )?),
                    None => None,
                };
                (observed == result.value).then_some(())
            }
            _ => None,
        }
    }

    // Stop at original argument positions. An earlier let may have
    // substituted a recursive expression at several other leaves.
    fn embedded(
        &mut self,
        expr: &Operand,
        t: &T,
        first: Option<usize>,
        active: &mut Activation,
    ) -> Option<()> {
        let Some(index) = first else { return Some(()) };
        match expr {
            Operand::Saved(i) if *i >= index => self.ask(t, active),
            Operand::Use(_, args) => {
                let Form::Call(_, values) = &**t else {
                    return None;
                };
                (values.len() == args.len() + 1).then_some(())?;
                for (arg, value) in args.iter().zip(&values[1..]) {
                    self.embedded(arg, value, first, active)?;
                }
                Some(())
            }
            _ => Some(()),
        }
    }

    fn ask(&mut self, call: &T, active: &mut Activation) -> Option<()> {
        let child = self.callee.response(self.run, self.goal, call)?;
        let path = seq(active.path.iter().map(|i| Some(i.to_string())))?;
        self.ancestry.push(format!("({} , {path})", active.row));
        self.enter(&child)?;
        self.ancestry.pop();
        active.path.push(0);
        let indices = seq(child.indices.iter().map(|x| x.code()))?;
        self.events
            .push(format!("(Run.child {indices} {})", child.choice()?));
        if self.callee.source.sum.is_some() {
            active.sums.push((call.clone(), child.value.is_some()));
        }
        Some(())
    }
}

impl Source {
    // The cap bounds only closed fixture generation. The open theorem
    // constructs its full call tree from accessibility.
    pub(in super::super::super) fn branch_sample(
        &self,
        run: &Probe<'_>,
        input: &Subst,
        goal: &T,
    ) -> Option<(String, String, String)> {
        let index = self.indexed.as_ref()?;
        let args = run
            .ends
            .slots
            .iter()
            .map(|s| input.get(&s.key).cloned())
            .collect::<Option<_>>()?;
        let root = index.delivered(run, args, goal)?;
        run.compare(goal, &root.leading)?.then_some(())?;
        let mut replay = Replay {
            run,
            source: self,
            selector: run.ends.selector.as_ref()?,
            goal,
            callee: index.header(&run.ends.checker)?,
            events: vec![],
            remaining: 4096,
            ancestry: vec![],
        };
        replay.enter(&root)?;
        Some((
            run.value(&root.leading, &RefCell::default())?,
            root.choice()?,
            seq(replay.events.into_iter().map(Some))?,
        ))
    }
}
