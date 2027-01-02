//! One ownership check for both copy-on-write and destructive reuse.
//! A shared value stays observable until a replacement is complete.
use std::rc::Rc;

pub(super) enum Shared<T> {
    Keep,
    Replace(T),
    Reject,
}

pub(super) fn update<T, Change>(
    owner: &mut Rc<T>,
    change: Change,
    apply: impl FnOnce(&mut T, Change),
    detach: impl FnOnce(&T, Change) -> Shared<T>,
) -> bool {
    if let Some(value) = Rc::get_mut(owner) {
        apply(value, change);
    } else {
        match detach(owner, change) {
            Shared::Keep => {}
            Shared::Replace(value) => *owner = Rc::new(value),
            Shared::Reject => return false,
        }
    }
    true
}

/// A dead value need never be copied. Consume its last owner and keep the
/// empty allocation private until another constructor consumes this token.
pub(super) struct Reset<T>(Rc<T>);

impl<T> Reset<T> {
    pub(super) fn new(mut owner: Rc<T>, clear: impl FnOnce(&mut T)) -> Option<Self> {
        update(
            &mut owner,
            clear,
            |value, clear| clear(value),
            |_, _| Shared::Reject,
        )
        .then_some(Self(owner))
    }

    pub(super) fn reuse(mut self, fill: impl FnOnce(&mut T)) -> Rc<T> {
        fill(Rc::get_mut(&mut self.0).expect("exclusive reset allocation"));
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_detach_keeps_the_original_and_reset_requires_exclusivity() {
        let mut owner = Rc::new(vec![1]);
        let snapshot = owner.clone();
        assert!(!update(&mut owner, 2, Vec::push, |_, _| Shared::Reject));
        assert!(Rc::ptr_eq(&owner, &snapshot));
        assert!(Reset::new(snapshot, Vec::clear).is_none());
        let observer = Rc::downgrade(&owner);
        assert_eq!(owner.as_slice(), [1]);
        assert!(Reset::new(owner, Vec::clear).is_none());
        assert!(observer.upgrade().is_none());
    }
}
