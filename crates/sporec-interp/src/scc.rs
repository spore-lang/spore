use super::*;
use num_bigint::BigInt;
use sporec_typeck::core::{Slot, T};
use std::collections::{BTreeMap, BTreeSet};

pub(super) enum SccEdge {
    Internal(usize),
    External(Value),
}

impl SccEdge {
    pub(super) fn to_value(&self, group: &Rc<SccGroup>) -> Value {
        match self {
            Self::Internal(index) => Data::SccNode {
                group: Rc::clone(group),
                index: *index,
            }
            .into(),
            Self::External(value) => value.clone(),
        }
    }
}

pub(super) enum SccMember {
    Record(T, Vec<(String, SccEdge)>),
    Closure(Vec<Slot>, T, BTreeMap<String, SccEdge>),
    ArrayIndex {
        closure: SccEdge,
        key: String,
        items: Vec<SccEdge>,
        tail: SccEdge,
    },
    Mapper {
        recur: String,
        input: String,
        body: T,
        closed: BTreeMap<String, SccEdge>,
    },
    Line(SccEdge, SccEdge),
    Induction {
        motive: SccEdge,
        step: SccEdge,
        children: SccEdge,
    },
    Ticket {
        id: BigInt,
        request: SccEdge,
    },
}

impl SccMember {
    fn drain_external(&mut self, pending: &mut Vec<Value>) {
        let mut take = |edge: SccEdge| {
            if let SccEdge::External(v) = edge {
                pending.push(v);
            }
        };
        match self {
            Self::Record(_, fields) => {
                for (_, edge) in fields.drain(..) {
                    take(edge);
                }
            }
            Self::Closure(_, _, closed) | Self::Mapper { closed, .. } => {
                for (_, edge) in std::mem::take(closed) {
                    take(edge);
                }
            }
            Self::ArrayIndex {
                closure,
                items,
                tail,
                ..
            } => {
                let dummy = Value::from(Data::Atom(Unit.into()));
                take(std::mem::replace(closure, SccEdge::External(dummy.clone())));
                take(std::mem::replace(tail, SccEdge::External(dummy)));
                for item in items.drain(..) {
                    take(item);
                }
            }
            Self::Line(a, b) => {
                let dummy = Value::from(Data::Atom(Unit.into()));
                take(std::mem::replace(a, SccEdge::External(dummy.clone())));
                take(std::mem::replace(b, SccEdge::External(dummy)));
            }
            Self::Induction {
                motive,
                step,
                children,
            } => {
                let dummy = Value::from(Data::Atom(Unit.into()));
                take(std::mem::replace(motive, SccEdge::External(dummy.clone())));
                take(std::mem::replace(step, SccEdge::External(dummy.clone())));
                take(std::mem::replace(children, SccEdge::External(dummy)));
            }
            Self::Ticket { request, .. } => {
                let dummy = Value::from(Data::Atom(Unit.into()));
                take(std::mem::replace(request, SccEdge::External(dummy)));
            }
        }
    }
}

pub(super) struct SccGroup {
    pub members: Vec<SccMember>,
}

impl SccGroup {
    pub(super) fn drain_external(&mut self, pending: &mut Vec<Value>) {
        for member in &mut self.members {
            member.drain_external(pending);
        }
    }
}

impl Drop for SccGroup {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        self.drain_external(&mut pending);
        while let Some(mut child) = pending.pop() {
            if let Some(data) = Rc::get_mut(&mut child.0) {
                data.detach(&mut pending);
            }
        }
    }
}

pub(super) fn seal(id: u64, slots: &[Option<Value>]) -> Result<Vec<Value>> {
    let mut targets = Vec::with_capacity(slots.len());
    for i in 0..slots.len() {
        let mut cur = i;
        let mut seen = BTreeSet::new();
        let target = loop {
            if !seen.insert(cur) {
                return Err("cyclic alias in rec block".into());
            }
            let val = slots[cur].as_ref().ok_or("uninitialized rec slot")?;
            match &**val {
                Data::RecSlot(rid, next) if *rid == id => cur = *next,
                _ => break val.clone(),
            }
        };
        targets.push(target);
    }

    let mut memo = BTreeMap::new();
    let mut nodes = Vec::new();
    let mut ptr_to_idx = BTreeMap::new();
    for target in &targets {
        collect_pending(id, target, &mut memo, &mut ptr_to_idx, &mut nodes);
    }

    if nodes.is_empty() {
        return Ok(targets);
    }

    let n = nodes.len();
    let mut adj = vec![Vec::new(); n];
    for u in 0..n {
        for child in data_children(&nodes[u]) {
            let resolved = resolve_slot(id, &child, &targets);
            let ptr = Rc::as_ptr(&resolved.0) as usize;
            if let Some(&w) = ptr_to_idx.get(&ptr) {
                adj[u].push(w);
            }
        }
    }

    let mut built: Vec<Option<Value>> = vec![None; n];
    for comp in tarjan_sccs(&adj) {
        let is_cyclic = comp.len() > 1 || adj[comp[0]].contains(&comp[0]);
        if !is_cyclic {
            let u = comp[0];
            built[u] = Some(rebuild_acyclic(
                &nodes[u],
                id,
                &targets,
                &ptr_to_idx,
                &built,
            )?);
            continue;
        }
        let local_of: BTreeMap<usize, usize> =
            comp.iter().enumerate().map(|(k, &u)| (u, k)).collect();
        let mut members = Vec::with_capacity(comp.len());
        for &u in &comp {
            members.push(build_member(
                &nodes[u],
                id,
                &targets,
                &ptr_to_idx,
                &local_of,
                &built,
            )?);
        }
        let group = Rc::new(SccGroup { members });
        for (local_idx, &u) in comp.iter().enumerate() {
            built[u] = Some(
                Data::SccNode {
                    group: Rc::clone(&group),
                    index: local_idx,
                }
                .into(),
            );
        }
    }

    Ok(targets
        .into_iter()
        .map(|target| {
            let ptr = Rc::as_ptr(&target.0) as usize;
            if let Some(&u) = ptr_to_idx.get(&ptr) {
                built[u].clone().unwrap()
            } else {
                target
            }
        })
        .collect())
}

fn resolve_slot(id: u64, value: &Value, targets: &[Value]) -> Value {
    match &**value {
        Data::RecSlot(rid, idx) if *rid == id => targets[*idx].clone(),
        _ => value.clone(),
    }
}

fn data_children(value: &Value) -> Vec<Value> {
    match &**value {
        Data::Record(_, fields) => fields.iter().map(|(_, v)| v.clone()).collect(),
        Data::Closure(_, _, closed) | Data::Mapper { closed, .. } => {
            closed.values().cloned().collect()
        }
        Data::ArrayIndex { closure, index, .. } => std::iter::once(closure.clone())
            .chain(index.items.iter().cloned())
            .chain(std::iter::once(index.tail.clone()))
            .collect(),
        Data::Line(a, b) => vec![a.clone(), b.clone()],
        Data::Induction {
            motive,
            step,
            children,
        } => vec![motive.clone(), step.clone(), children.clone()],
        Data::Ticket { request, .. } => vec![request.clone()],
        _ => vec![],
    }
}

fn contains_rec_slot(id: u64, root: &Value, memo: &mut BTreeMap<usize, bool>) -> bool {
    let mut state: BTreeMap<usize, Option<bool>> =
        memo.iter().map(|(&k, &v)| (k, Some(v))).collect();
    let mut stack = vec![(root.clone(), false)];
    while let Some((value, visited_children)) = stack.pop() {
        let ptr = Rc::as_ptr(&value.0) as usize;
        if visited_children {
            let hit = match &*value.0 {
                Data::RecSlot(slot_rec, _) => *slot_rec == id,
                _ => data_children(&value).into_iter().any(|c| {
                    state
                        .get(&(Rc::as_ptr(&c.0) as usize))
                        .and_then(|v| *v)
                        .unwrap_or(false)
                }),
            };
            state.insert(ptr, Some(hit));
            memo.insert(ptr, hit);
            continue;
        }
        if state.contains_key(&ptr) {
            continue;
        }
        state.insert(ptr, None);
        stack.push((value.clone(), true));
        for child in data_children(&value) {
            let cptr = Rc::as_ptr(&child.0) as usize;
            if !state.contains_key(&cptr) {
                stack.push((child, false));
            }
        }
    }
    memo.get(&(Rc::as_ptr(&root.0) as usize))
        .copied()
        .unwrap_or(false)
}

fn collect_pending(
    id: u64,
    root: &Value,
    memo: &mut BTreeMap<usize, bool>,
    ptr_to_idx: &mut BTreeMap<usize, usize>,
    nodes: &mut Vec<Value>,
) {
    let mut stack = vec![root.clone()];
    while let Some(value) = stack.pop() {
        if matches!(&*value, Data::RecSlot(rid, _) if *rid == id) {
            continue;
        }
        if !contains_rec_slot(id, &value, memo) {
            continue;
        }
        let ptr = Rc::as_ptr(&value.0) as usize;
        if ptr_to_idx.contains_key(&ptr) {
            continue;
        }
        let idx = nodes.len();
        ptr_to_idx.insert(ptr, idx);
        nodes.push(value.clone());
        for child in data_children(&value) {
            stack.push(child);
        }
    }
}

fn map_child(
    child: &Value,
    id: u64,
    targets: &[Value],
    ptr_to_idx: &BTreeMap<usize, usize>,
    built: &[Option<Value>],
) -> Value {
    let resolved = resolve_slot(id, child, targets);
    let ptr = Rc::as_ptr(&resolved.0) as usize;
    if let Some(&w) = ptr_to_idx.get(&ptr) {
        built[w].as_ref().unwrap().clone()
    } else {
        resolved
    }
}

fn map_edge(
    child: &Value,
    id: u64,
    targets: &[Value],
    ptr_to_idx: &BTreeMap<usize, usize>,
    local_of: &BTreeMap<usize, usize>,
    built: &[Option<Value>],
) -> SccEdge {
    let resolved = resolve_slot(id, child, targets);
    let ptr = Rc::as_ptr(&resolved.0) as usize;
    if let Some(&w) = ptr_to_idx.get(&ptr) {
        if let Some(&local_idx) = local_of.get(&w) {
            SccEdge::Internal(local_idx)
        } else {
            SccEdge::External(built[w].as_ref().unwrap().clone())
        }
    } else {
        SccEdge::External(resolved)
    }
}

fn rebuild_acyclic(
    value: &Value,
    id: u64,
    targets: &[Value],
    ptr_to_idx: &BTreeMap<usize, usize>,
    built: &[Option<Value>],
) -> Result<Value> {
    let child = |v: &Value| map_child(v, id, targets, ptr_to_idx, built);
    Ok(match &**value {
        Data::Record(ty, fields) => Data::Record(
            ty.clone(),
            fields.iter().map(|(k, v)| (k.clone(), child(v))).collect(),
        )
        .into(),
        Data::Closure(ps, body, closed) => Data::Closure(
            ps.clone(),
            body.clone(),
            closed.iter().map(|(k, v)| (k.clone(), child(v))).collect(),
        )
        .into(),
        Data::ArrayIndex {
            closure,
            key,
            index,
        } => Data::ArrayIndex {
            closure: child(closure),
            key: key.clone(),
            index: values::ListIndex {
                items: index.items.iter().map(child).collect(),
                tail: child(&index.tail),
            },
        }
        .into(),
        Data::Mapper {
            recur,
            input,
            body,
            closed,
        } => Data::Mapper {
            recur: recur.clone(),
            input: input.clone(),
            body: body.clone(),
            closed: closed.iter().map(|(k, v)| (k.clone(), child(v))).collect(),
        }
        .into(),
        Data::Line(a, b) => Data::Line(child(a), child(b)).into(),
        Data::Induction {
            motive,
            step,
            children,
        } => Data::Induction {
            motive: child(motive),
            step: child(step),
            children: child(children),
        }
        .into(),
        Data::Ticket { id: tid, request } => Data::Ticket {
            id: tid.clone(),
            request: child(request),
        }
        .into(),
        _ => return Err("unexpected data kind in acyclic rec seal".into()),
    })
}

fn build_member(
    value: &Value,
    id: u64,
    targets: &[Value],
    ptr_to_idx: &BTreeMap<usize, usize>,
    local_of: &BTreeMap<usize, usize>,
    built: &[Option<Value>],
) -> Result<SccMember> {
    let edge = |v: &Value| map_edge(v, id, targets, ptr_to_idx, local_of, built);
    Ok(match &**value {
        Data::Record(ty, fields) => SccMember::Record(
            ty.clone(),
            fields.iter().map(|(k, v)| (k.clone(), edge(v))).collect(),
        ),
        Data::Closure(ps, body, closed) => SccMember::Closure(
            ps.clone(),
            body.clone(),
            closed.iter().map(|(k, v)| (k.clone(), edge(v))).collect(),
        ),
        Data::ArrayIndex {
            closure,
            key,
            index,
        } => SccMember::ArrayIndex {
            closure: edge(closure),
            key: key.clone(),
            items: index.items.iter().map(edge).collect(),
            tail: edge(&index.tail),
        },
        Data::Mapper {
            recur,
            input,
            body,
            closed,
        } => SccMember::Mapper {
            recur: recur.clone(),
            input: input.clone(),
            body: body.clone(),
            closed: closed.iter().map(|(k, v)| (k.clone(), edge(v))).collect(),
        },
        Data::Line(a, b) => SccMember::Line(edge(a), edge(b)),
        Data::Induction {
            motive,
            step,
            children,
        } => SccMember::Induction {
            motive: edge(motive),
            step: edge(step),
            children: edge(children),
        },
        Data::Ticket { id: tid, request } => SccMember::Ticket {
            id: tid.clone(),
            request: edge(request),
        },
        _ => return Err("data kind cannot participate in cyclic SCC".into()),
    })
}

fn tarjan_sccs(adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    struct State<'a> {
        adj: &'a [Vec<usize>],
        index: usize,
        indices: Vec<Option<usize>>,
        lowlink: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        out: Vec<Vec<usize>>,
    }
    fn visit(v: usize, s: &mut State<'_>) {
        s.indices[v] = Some(s.index);
        s.lowlink[v] = s.index;
        s.index += 1;
        s.stack.push(v);
        s.on_stack[v] = true;
        for &w in &s.adj[v] {
            if s.indices[w].is_none() {
                visit(w, s);
                s.lowlink[v] = s.lowlink[v].min(s.lowlink[w]);
            } else if s.on_stack[w] {
                s.lowlink[v] = s.lowlink[v].min(s.indices[w].unwrap());
            }
        }
        if s.lowlink[v] == s.indices[v].unwrap() {
            let mut comp = Vec::new();
            while let Some(w) = s.stack.pop() {
                s.on_stack[w] = false;
                comp.push(w);
                if w == v {
                    break;
                }
            }
            s.out.push(comp);
        }
    }
    let n = adj.len();
    let mut state = State {
        adj,
        index: 0,
        indices: vec![None; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        out: Vec::new(),
    };
    for v in 0..n {
        if state.indices[v].is_none() {
            visit(v, &mut state);
        }
    }
    state.out
}

pub(super) fn at_levels_group(
    group: &Rc<SccGroup>,
    levels: &Subst,
    memo: &mut BTreeMap<usize, Rc<SccGroup>>,
) -> Rc<SccGroup> {
    let ptr = Rc::as_ptr(group) as usize;
    if let Some(existing) = memo.get(&ptr) {
        return Rc::clone(existing);
    }
    let edge = |e: &SccEdge| -> SccEdge {
        match e {
            SccEdge::Internal(idx) => SccEdge::Internal(*idx),
            SccEdge::External(v) => SccEdge::External(v.at_levels(levels)),
        }
    };
    let closed_at = |c: &BTreeMap<String, SccEdge>| -> BTreeMap<String, SccEdge> {
        c.iter().map(|(k, e)| (k.clone(), edge(e))).collect()
    };
    let members = group
        .members
        .iter()
        .map(|member| match member {
            SccMember::Record(ty, fields) => SccMember::Record(
                ty.sub(levels),
                fields.iter().map(|(k, e)| (k.clone(), edge(e))).collect(),
            ),
            SccMember::Closure(ps, body, closed) => SccMember::Closure(
                ps.iter()
                    .map(|p| Slot {
                        ty: p.ty.sub(levels),
                        ..p.clone()
                    })
                    .collect(),
                body.sub(levels),
                closed_at(closed),
            ),
            SccMember::ArrayIndex {
                closure,
                key,
                items,
                tail,
            } => SccMember::ArrayIndex {
                closure: edge(closure),
                key: key.clone(),
                items: items.iter().map(edge).collect(),
                tail: edge(tail),
            },
            SccMember::Mapper {
                recur,
                input,
                body,
                closed,
            } => SccMember::Mapper {
                recur: recur.clone(),
                input: input.clone(),
                body: body.sub(levels),
                closed: closed_at(closed),
            },
            SccMember::Line(a, b) => SccMember::Line(edge(a), edge(b)),
            SccMember::Induction {
                motive,
                step,
                children,
            } => SccMember::Induction {
                motive: edge(motive),
                step: edge(step),
                children: edge(children),
            },
            SccMember::Ticket { id, request } => SccMember::Ticket {
                id: id.clone(),
                request: edge(request),
            },
        })
        .collect();
    let next = Rc::new(SccGroup { members });
    memo.insert(ptr, Rc::clone(&next));
    next
}
