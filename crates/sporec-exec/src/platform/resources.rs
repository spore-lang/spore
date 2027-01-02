//! Host-side resources for one platform instance. The provider serializes
//! admissions and close transitions through `&mut Resources`. An admitted
//! operation can hold its lease across a suspended host call.
use std::{fmt, ops::Deref, sync::Arc, task::Poll};

/// An opaque name, never an address, OS descriptor or permission to use it.
#[derive(Clone)]
pub struct Handle {
    owner: Arc<()>,
    slot: usize,
    generation: u64,
}

impl fmt::Debug for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<host handle>")
    }
}

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.slot == other.slot
            && self.generation == other.generation
    }
}
impl Eq for Handle {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaleHandle;

/// A single operation's pin. Cloning the original Handle cannot duplicate it.
pub struct Lease<T>(Arc<T>);
impl<T> Deref for Lease<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// The unique receiver of a pending close. Keep it until `finish_close`
/// succeeds, including while previously admitted operations are draining.
#[must_use]
pub struct Closing(Handle);

struct Slot<T> {
    generation: u64,
    state: State<T>,
}

enum State<T> {
    Vacant,
    Live(Arc<T>),
    Closing(Arc<T>),
}

/// Keep a fresh table in each instance's private host state. Use distinct
/// tables for services that must not accept each other's tokens.
pub struct Resources<T> {
    owner: Arc<()>,
    slots: Vec<Slot<T>>,
    vacant: Vec<usize>,
    active: usize,
}

impl<T> Default for Resources<T> {
    fn default() -> Self {
        Self {
            owner: Arc::new(()),
            slots: vec![],
            vacant: vec![],
            active: 0,
        }
    }
}

impl<T> Resources<T> {
    pub fn len(&self) -> usize {
        self.active
    }

    pub fn is_empty(&self) -> bool {
        self.active == 0
    }

    pub fn insert(&mut self, value: T) -> Handle {
        let slot = self.vacant.pop().unwrap_or_else(|| {
            self.slots.push(Slot {
                generation: 0,
                state: State::Vacant,
            });
            self.slots.len() - 1
        });
        let entry = &mut self.slots[slot];
        entry.state = State::Live(Arc::new(value));
        self.active += 1;
        Handle {
            owner: self.owner.clone(),
            slot,
            generation: entry.generation,
        }
    }

    fn lookup(&mut self, handle: &Handle) -> Result<&mut Slot<T>, StaleHandle> {
        if !Arc::ptr_eq(&self.owner, &handle.owner) {
            return Err(StaleHandle);
        }
        self.slots
            .get_mut(handle.slot)
            .filter(|s| s.generation == handle.generation)
            .ok_or(StaleHandle)
    }

    /// Validate and pin under the same exclusive borrow. A successful
    /// earlier check is never evidence for a later operation.
    pub fn acquire(&mut self, handle: &Handle) -> Result<Lease<T>, StaleHandle> {
        match &self.lookup(handle)?.state {
            State::Live(value) => Ok(Lease(value.clone())),
            _ => Err(StaleHandle),
        }
    }

    pub fn begin_close(&mut self, handle: &Handle) -> Result<Closing, StaleHandle> {
        let slot = self.lookup(handle)?;
        let State::Live(value) = &slot.state else {
            return Err(StaleHandle);
        };
        slot.state = State::Closing(value.clone());
        Ok(Closing(handle.clone()))
    }

    /// Retry when an outstanding operation drops its lease. Only the
    /// initiating closer can release the resource. Its destructor runs
    /// before this slot becomes available to the next generation.
    pub fn finish_close(&mut self, closing: &Closing) -> Result<Poll<()>, StaleHandle> {
        self.retire_slot(&closing.0, true)
    }

    /// Close a live handle immediately when no active leases exist. Unlike
    /// `begin_close`, returning `Poll::Pending` leaves the handle live.
    pub fn try_close(&mut self, handle: &Handle) -> Result<Poll<()>, StaleHandle> {
        self.retire_slot(handle, false)
    }

    fn retire_slot(
        &mut self,
        handle: &Handle,
        expect_closing: bool,
    ) -> Result<Poll<()>, StaleHandle> {
        let slot = self.lookup(handle)?;
        let value = match (&mut slot.state, expect_closing) {
            (State::Closing(value), true) | (State::Live(value), false) => value,
            _ => return Err(StaleHandle),
        };
        // Leases are the only other references. Once the last one has
        // gone, the closed slot cannot admit a new operation.
        if Arc::get_mut(value).is_none() {
            return Ok(Poll::Pending);
        }
        slot.state = State::Vacant;
        // Retire an exhausted slot permanently instead of wrapping.
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.vacant.push(handle.slot);
        }
        self.active -= 1;
        Ok(Poll::Ready(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_revokes_first_and_waits_for_every_admitted_use() {
        let mut table = Resources::default();
        let mut other = Resources::default();
        let h = table.insert(10);
        let foreign = other.insert(99);
        assert!(table.acquire(&foreign).is_err());
        let a = table.acquire(&h).unwrap();
        let b = table.acquire(&h).unwrap();
        let close = table.begin_close(&h).unwrap();
        assert!(table.acquire(&h).is_err());
        assert!(table.begin_close(&h).is_err());
        assert_eq!(other.finish_close(&close), Err(StaleHandle));
        assert_eq!(table.finish_close(&close), Ok(Poll::Pending));
        assert_ne!(table.insert(30).slot, h.slot);
        drop(a);
        assert_eq!(table.finish_close(&close), Ok(Poll::Pending));
        assert_eq!(*b, 10);
        drop(b);
        assert_eq!(table.finish_close(&close), Ok(Poll::Ready(())));
        assert!(table.acquire(&h).is_err());
        let new = table.insert(20);
        assert_eq!(new.slot, h.slot);
        assert_ne!(h, new);
        assert!(table.acquire(&h).is_err());
        assert!(table.begin_close(&h).is_err());
        assert_eq!(table.finish_close(&close), Err(StaleHandle));
        assert_eq!(*table.acquire(&new).unwrap(), 20);
        assert_eq!(*other.acquire(&foreign).unwrap(), 99);
    }

    #[test]
    fn the_resource_is_disposed_once_before_reuse_even_with_saved_handles() {
        use std::{cell::Cell, rc::Rc};
        struct Tracked(Rc<Cell<usize>>);
        impl Drop for Tracked {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }

        let drops = Rc::new(Cell::new(0));
        let mut table = Resources::default();
        let saved = table.insert(Tracked(drops.clone()));
        let lease = table.acquire(&saved).unwrap();
        let closing = table.begin_close(&saved).unwrap();
        assert_eq!(table.finish_close(&closing), Ok(Poll::Pending));
        assert_eq!(drops.get(), 0);
        drop(lease);
        assert_eq!(table.finish_close(&closing), Ok(Poll::Ready(())));
        assert_eq!(drops.get(), 1);
        let next = table.insert(Tracked(drops.clone()));
        assert_eq!(saved.slot, next.slot);
        assert_eq!(table.finish_close(&closing), Err(StaleHandle));
        assert_eq!(drops.get(), 1);
        drop(table);
        assert_eq!(drops.get(), 2);
    }

    #[test]
    fn an_exhausted_generation_never_wraps() {
        let mut table = Resources::default();
        let mut h = table.insert(());
        table.slots[h.slot].generation = u64::MAX;
        h.generation = u64::MAX;
        let close = table.begin_close(&h).unwrap();
        assert_eq!(table.finish_close(&close), Ok(Poll::Ready(())));
        assert_eq!(table.finish_close(&close), Err(StaleHandle));
        assert_ne!(table.insert(()).slot, h.slot);
        assert!(table.acquire(&h).is_err());
    }

    #[test]
    fn len_and_try_close_track_live_slots_without_stranding_leases() {
        let mut table = Resources::default();
        assert!(table.is_empty());
        assert_eq!(table.len(), 0);

        let a = table.insert(1);
        let b = table.insert(2);
        assert!(!table.is_empty());
        assert_eq!(table.len(), 2);

        let lease = table.acquire(&a).unwrap();
        assert_eq!(table.try_close(&a), Ok(Poll::Pending));
        assert_eq!(table.len(), 2);
        assert!(table.acquire(&a).is_ok());

        drop(lease);
        assert_eq!(table.try_close(&a), Ok(Poll::Ready(())));
        assert_eq!(table.len(), 1);
        assert_eq!(table.acquire(&a).err(), Some(StaleHandle));
        assert_eq!(table.try_close(&a), Err(StaleHandle));

        let c = table.insert(3);
        assert_eq!(c.slot, a.slot);
        assert_ne!(c, a);
        assert_eq!(table.len(), 2);
        assert_eq!(*table.acquire(&b).unwrap(), 2);
        assert_eq!(*table.acquire(&c).unwrap(), 3);
    }
}
