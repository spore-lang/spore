//! Dependency witnesses in typed Core, before the runtime demand pass drops
//! erased inputs. A witness is a dependency path, not a dynamic call trace.
use super::*;
use std::collections::VecDeque;

impl Image {
    pub fn dependency_paths(&self, entry: &str) -> BTreeMap<String, String> {
        let mut parents = BTreeMap::from([(entry.to_owned(), String::new())]);
        let mut queue = VecDeque::from([entry.to_owned()]);
        while let Some(name) = queue.pop_front() {
            let mut pending = Vec::new();
            if let Some(d) = self.definitions.get(&name) {
                pending.extend([d.ty.clone(), d.body.clone()]);
            }
            if let Some(d) = self.trust.get(&name) {
                pending.push(d.ty.clone());
            }
            if let Some(fields) = self.field_types.get(&name) {
                pending.extend(fields.values().cloned());
            }
            if let Some(fields) = self.erased_field_types.get(&name) {
                pending.extend(fields.iter().cloned());
            }
            let mut seen = BTreeSet::new();
            while let Some(term) = pending.pop() {
                if !seen.insert(std::ptr::from_ref(&*term)) {
                    continue;
                }
                if let Global(key, _) | Nominal(key, _) | Specialized(key, _, _) = &*term
                    && !parents.contains_key(key)
                {
                    parents.insert(key.clone(), name.clone());
                    queue.push_back(key.clone());
                }
                term.for_each_child(|child| pending.push(child.clone()));
            }
        }
        parents
    }
}

/// Use the same embedded declarations and identities as name resolution.
/// This includes primitive types which need no executable definition.
pub fn primitive_names() -> Vec<String> {
    World::collect(&[])
        .expect("embedded declarations")
        .defs
        .into_iter()
        .filter_map(|(q, d)| (d.item.source == Source::Primitive).then_some(q))
        .collect()
}
