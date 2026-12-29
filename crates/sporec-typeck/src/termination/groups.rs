//! Strongly connected call groups and their internal size-change edges.
use super::*;

#[derive(Default)]
pub(super) struct Group {
    pub(super) names: Vec<String>,
    pub(super) edges: BTreeSet<Edge>,
}

pub(super) struct Components {
    pub(super) groups: Vec<Group>,
    callees: Vec<Vec<usize>>,
}

impl Calls {
    pub(super) fn components(&self) -> Components {
        let ids: BTreeMap<_, _> = self
            .owners
            .keys()
            .enumerate()
            .map(|(i, name)| (name, i))
            .collect();
        let mut next = vec![vec![]; ids.len()];
        let mut prev = vec![vec![]; ids.len()];
        for edge in &self.edges {
            if let Some(&to) = ids.get(&edge.to) {
                let from = ids[&edge.from];
                next[from].push(to);
                prev[to].push(from);
            }
        }

        // Kosaraju on the reverse graph first numbers callees before callers.
        let mut seen = vec![false; ids.len()];
        let mut order = Vec::new();
        for v in 0..ids.len() {
            visit(v, &prev, &mut seen, &mut order);
        }
        seen.fill(false);
        let mut component = vec![0; ids.len()];
        let mut members = Vec::new();
        let mut groups = Vec::new();
        for v in order.into_iter().rev() {
            if !seen[v] {
                visit(v, &next, &mut seen, &mut members);
                for w in members.drain(..) {
                    component[w] = groups.len();
                }
                groups.push(Group::default());
            }
        }

        // Keep name order within a group and retain every distinct change
        // matrix on an internal edge, including singleton self calls.
        for (&name, &v) in &ids {
            groups[component[v]].names.push(name.clone());
        }
        let mut callees = vec![vec![]; groups.len()];
        for edge in &self.edges {
            if let Some(&to) = ids.get(&edge.to) {
                let from = component[ids[&edge.from]];
                let to = component[to];
                if from == to {
                    groups[from].edges.insert(edge.clone());
                } else {
                    callees[from].push(to);
                }
            }
        }
        Components { groups, callees }
    }
}

fn visit(v: usize, graph: &[Vec<usize>], seen: &mut [bool], order: &mut Vec<usize>) {
    if !std::mem::replace(&mut seen[v], true) {
        descend(|| {
            for &w in &graph[v] {
                visit(w, graph, seen, order);
            }
        });
        order.push(v);
    }
}

impl Components {
    // Preserve the first diagnostic: fewest reachable names, then smallest
    // name. Count a shared descendant only once, without storing closures.
    pub(super) fn ordered(mut self) -> impl Iterator<Item = Group> {
        let mut counts = Vec::with_capacity(self.groups.len());
        let mut seen = vec![usize::MAX; self.groups.len()];
        let mut pending = Vec::new();
        for (i, group) in self.groups.iter().enumerate() {
            let out = &mut self.callees[i];
            out.sort_unstable();
            out.dedup();
            let mut count = group.names.len();
            if let [only] = out[..] {
                count += counts[only];
            } else {
                pending.extend_from_slice(out);
                while let Some(j) = pending.pop() {
                    if seen[j] != i {
                        seen[j] = i;
                        count += self.groups[j].names.len();
                        pending.extend_from_slice(&self.callees[j]);
                    }
                }
            }
            counts.push(count);
        }
        let mut ranked: Vec<_> = counts.into_iter().zip(self.groups).collect();
        ranked.sort_unstable_by(|(a, x), (b, y)| (a, &x.names[0]).cmp(&(b, &y.names[0])));
        ranked.into_iter().map(|(_, group)| group)
    }
}
