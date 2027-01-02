use super::{Code, Label, Node, Result, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(super) struct RecBuild {
    pub id: u64,
    pub slots: Vec<Option<Value>>,
}

pub(super) enum SccEdge {
    Internal(usize),
    External(Value),
}

impl SccEdge {
    pub(super) fn to_value(&self, group: &Rc<SccGroup>) -> Value {
        match self {
            Self::Internal(index) => Value(Rc::new(Node::Scc {
                group: Rc::clone(group),
                index: *index,
            })),
            Self::External(value) => value.clone(),
        }
    }
}

pub(super) enum SccMember {
    Record {
        tag: &'static str,
        label: Label,
        fields: Vec<(&'static str, SccEdge)>,
    },
    Compiled(u32, Vec<SccEdge>),
    Closure(Code, Vec<SccEdge>),
}

impl SccMember {
    fn drain_external(&mut self, pending: &mut Vec<Value>) {
        let unique = |value: &Value| Rc::strong_count(&value.0) == 1;
        let mut take = |edge: SccEdge| {
            if let SccEdge::External(v) = edge
                && unique(&v)
            {
                pending.push(v);
            }
        };
        match self {
            Self::Record { fields, .. } => {
                for (_, edge) in fields.drain(..) {
                    take(edge);
                }
            }
            Self::Compiled(_, env) | Self::Closure(_, env) => {
                for edge in env.drain(..) {
                    take(edge);
                }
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
        while let Some(mut value) = pending.pop() {
            if let Some(node) = Rc::get_mut(&mut value.0) {
                node.detach(&mut pending);
            }
        }
    }
}

pub(super) fn seal(id: u64, slots: &[Option<Value>]) -> Result<Vec<Value>> {
    let mut targets = Vec::with_capacity(slots.len());
    for i in 0..slots.len() {
        let mut cur_idx = i;
        let mut seen = BTreeSet::new();
        let target = loop {
            if !seen.insert(cur_idx) {
                return Err("cyclic alias in rec block".into());
            }
            let val = slots[cur_idx]
                .as_ref()
                .ok_or("uninitialized rec slot at seal")?;
            match &*val.0 {
                Node::RecSlot(slot_rec, next_idx) if *slot_rec == id => {
                    cur_idx = *next_idx;
                }
                _ => break val.clone(),
            }
        };
        targets.push(target);
    }

    let mut contains_memo = BTreeMap::new();
    let mut nodes: Vec<Value> = Vec::new();
    let mut ptr_to_idx: BTreeMap<usize, usize> = BTreeMap::new();
    for target in &targets {
        collect_pending(id, target, &mut contains_memo, &mut ptr_to_idx, &mut nodes);
    }

    if nodes.is_empty() {
        return Ok(targets);
    }

    let n = nodes.len();
    let mut adj = vec![Vec::new(); n];
    for u in 0..n {
        let children = node_children(&nodes[u]);
        for child in children {
            let resolved = resolve_rec_slot(id, &child, &targets);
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
            let rebuilt = rebuild_acyclic(&nodes[u], id, &targets, &ptr_to_idx, &built)?;
            built[u] = Some(rebuilt);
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
            built[u] = Some(Value(Rc::new(Node::Scc {
                group: Rc::clone(&group),
                index: local_idx,
            })));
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

fn resolve_rec_slot(id: u64, value: &Value, targets: &[Value]) -> Value {
    match &*value.0 {
        Node::RecSlot(slot_rec, idx) if *slot_rec == id => targets[*idx].clone(),
        _ => value.clone(),
    }
}

fn node_children(value: &Value) -> Vec<Value> {
    match &*value.0 {
        Node::Record { fields, .. } => fields.iter().map(|(_, v)| v.clone()).collect(),
        Node::Compiled(_, env) | Node::Closure(_, env) => env.clone(),
        Node::Ticket { request, .. } => vec![request.clone()],
        _ => vec![],
    }
}

fn contains_rec_slot(id: u64, value: &Value, memo: &mut BTreeMap<usize, bool>) -> bool {
    let ptr = Rc::as_ptr(&value.0) as usize;
    if let Some(&cached) = memo.get(&ptr) {
        return cached;
    }
    memo.insert(ptr, false);
    let hit = stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || match &*value.0 {
        Node::RecSlot(slot_rec, _) => *slot_rec == id,
        Node::Record { fields, .. } => fields.iter().any(|(_, v)| contains_rec_slot(id, v, memo)),
        Node::Compiled(_, env) | Node::Closure(_, env) => {
            env.iter().any(|v| contains_rec_slot(id, v, memo))
        }
        Node::Ticket { request, .. } => contains_rec_slot(id, request, memo),
        _ => false,
    });
    memo.insert(ptr, hit);
    hit
}

fn collect_pending(
    id: u64,
    value: &Value,
    memo: &mut BTreeMap<usize, bool>,
    ptr_to_idx: &mut BTreeMap<usize, usize>,
    nodes: &mut Vec<Value>,
) {
    if matches!(&*value.0, Node::RecSlot(slot_rec, _) if *slot_rec == id) {
        return;
    }
    if !contains_rec_slot(id, value, memo) {
        return;
    }
    let ptr = Rc::as_ptr(&value.0) as usize;
    if ptr_to_idx.contains_key(&ptr) {
        return;
    }
    let idx = nodes.len();
    ptr_to_idx.insert(ptr, idx);
    nodes.push(value.clone());
    for child in node_children(value) {
        collect_pending(id, &child, memo, ptr_to_idx, nodes);
    }
}

fn map_child_value(
    child: &Value,
    id: u64,
    targets: &[Value],
    ptr_to_idx: &BTreeMap<usize, usize>,
    built: &[Option<Value>],
) -> Value {
    let resolved = resolve_rec_slot(id, child, targets);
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
    let resolved = resolve_rec_slot(id, child, targets);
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
    let child = |v: &Value| map_child_value(v, id, targets, ptr_to_idx, built);
    Ok(match &*value.0 {
        Node::Record { tag, label, fields } => Value(Rc::new(Node::Record {
            tag,
            label: label.clone(),
            fields: fields.iter().map(|(k, v)| (*k, child(v))).collect(),
        })),
        Node::Compiled(fid, env) => Value(Rc::new(Node::Compiled(
            *fid,
            env.iter().map(child).collect(),
        ))),
        Node::Closure(code, env) => Value(Rc::new(Node::Closure(
            *code,
            env.iter().map(child).collect(),
        ))),
        Node::Ticket { id: tid, request } => Value(Rc::new(Node::Ticket {
            id: tid.clone(),
            request: child(request),
        })),
        _ => return Err("unexpected node kind in acyclic rec seal".into()),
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
    Ok(match &*value.0 {
        Node::Record { tag, label, fields } => SccMember::Record {
            tag,
            label: label.clone(),
            fields: fields.iter().map(|(k, v)| (*k, edge(v))).collect(),
        },
        Node::Compiled(fid, env) => SccMember::Compiled(*fid, env.iter().map(edge).collect()),
        Node::Closure(code, env) => SccMember::Closure(*code, env.iter().map(edge).collect()),
        _ => return Err("node kind cannot participate in cyclic SCC".into()),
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
    subst: &[(&str, Value)],
    memo: &mut BTreeMap<usize, Rc<SccGroup>>,
) -> Rc<SccGroup> {
    let ptr = Rc::as_ptr(group) as usize;
    if let Some(existing) = memo.get(&ptr) {
        return Rc::clone(existing);
    }
    let edge = |e: &SccEdge| -> SccEdge {
        match e {
            SccEdge::Internal(idx) => SccEdge::Internal(*idx),
            SccEdge::External(v) => SccEdge::External(v.at_levels(subst)),
        }
    };
    let members = group
        .members
        .iter()
        .map(|member| match member {
            SccMember::Record { tag, label, fields } => SccMember::Record {
                tag,
                label: label.at_levels(subst),
                fields: fields.iter().map(|(k, e)| (*k, edge(e))).collect(),
            },
            SccMember::Compiled(id, env) => {
                SccMember::Compiled(*id, env.iter().map(edge).collect())
            }
            SccMember::Closure(code, env) => {
                SccMember::Closure(*code, env.iter().map(edge).collect())
            }
        })
        .collect();
    let next = Rc::new(SccGroup { members });
    memo.insert(ptr, Rc::clone(&next));
    next
}
