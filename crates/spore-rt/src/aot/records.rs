//! Returns and tail jumps are last-use boundaries for every local.
//! Keep only empty record allocations, bounded independently of call depth.
use super::{Label, Node, Value};
use crate::reuse::Reset;
use std::rc::Rc;

const MAX_FIELDS: usize = 16;
const MAX_IDLE: usize = 16;

#[derive(Default)]
pub(super) struct Records {
    by_arity: [Vec<Reset<Node>>; MAX_FIELDS + 1],
}

impl Records {
    pub(super) fn release(&mut self, slots: impl Iterator<Item = Option<Value>>) {
        for Value(owner) in slots.flatten() {
            // Skip aliases before touching the payload. Reset still checks
            // exclusive ownership (including weak references).
            if Rc::strong_count(&owner) != 1 {
                continue;
            }
            let Node::Record { fields, .. } = &*owner else {
                continue;
            };
            let Some(pool) = self.by_arity.get_mut(fields.len()) else {
                continue;
            };
            if pool.len() < MAX_IDLE
                && fields.capacity() <= MAX_FIELDS
                && let Some(reset) = Reset::new(owner, |node| {
                    let Node::Record { label, fields, .. } = node else {
                        unreachable!()
                    };
                    fields.clear();
                    if label.literal().is_none() {
                        *label = Label::from("");
                    }
                })
            {
                pool.push(reset);
            }
        }
    }

    pub(super) fn construct(
        &mut self,
        tag: &'static str,
        label: Label,
        fields: impl ExactSizeIterator<Item = (&'static str, Value)>,
    ) -> Value {
        // Natural constructors can produce a compact integer instead.
        if !matches!(tag, "builtin.Nat.Zero" | "builtin.Nat.Succ")
            && let Some(reset) = self.by_arity.get_mut(fields.len()).and_then(Vec::pop)
        {
            return Value(reset.reuse(|node| {
                let Node::Record {
                    tag: old,
                    label: text,
                    fields: storage,
                } = node
                else {
                    unreachable!()
                };
                *old = tag;
                *text = label;
                storage.extend(fields);
            }));
        }
        Value::record(tag, label, fields.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_releases_fields_and_levels_and_replaces_the_whole_layout() {
        let mut pool = Records::default();
        let handle = Value::handle(());
        let old = Value::record(
            "Old",
            Label::new("Old", vec![handle.clone()]),
            vec![("first", handle.clone())],
        );
        let node = Rc::as_ptr(&old.0);
        let storage = |v: &Value| match &*v.0 {
            Node::Record { fields, .. } => fields.as_ptr(),
            _ => unreachable!(),
        };
        let fields = storage(&old);
        pool.release([Some(old)].into_iter());
        assert_eq!(Rc::strong_count(&handle.0), 1);
        let new = pool.construct(
            "New",
            "Display".into(),
            [("next", Value::int(7))].into_iter(),
        );
        assert_eq!(Rc::as_ptr(&new.0), node);
        assert_eq!(storage(&new), fields);
        assert_eq!(new.tag(), Some("New"));
        assert!(new.field("first").is_none());
        assert_eq!(new.required("next").unwrap().render().unwrap(), "7");
        let Node::Record { label, .. } = &*new.0 else {
            unreachable!()
        };
        assert_eq!(label.literal(), Some("Display"));
    }

    #[test]
    fn aliases_and_oversized_records_stay_out_of_the_pool() {
        let mut pool = Records::default();
        let old = Value::record("Live", "Live", vec![]);
        let large = Value::record("Large", "Large", Vec::with_capacity(MAX_FIELDS + 1));
        pool.release([Some(old.clone()), None, Some(large)].into_iter());
        assert!(pool.by_arity.iter().all(Vec::is_empty));
        assert_eq!(old.tag(), Some("Live"));
        pool.release((0..MAX_IDLE + 4).map(|_| Some(Value::record("A", "A", vec![]))));
        assert_eq!(pool.by_arity[0].len(), MAX_IDLE);
        let zero = pool.construct("builtin.Nat.Zero", "".into(), std::iter::empty());
        assert!(matches!(&*zero.0, Node::Natural(_)));
    }
}
