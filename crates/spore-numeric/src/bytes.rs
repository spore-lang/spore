//! Immutable byte sequences shared by reduction and both execution engines.
//! All offsets are relative to the visible range. Only this module can change it.
use crate::Result;
use num_bigint::BigInt;
use std::{cmp::Ordering, ops::Range, rc::Rc};

#[derive(Clone, Debug)]
pub struct ByteArray {
    storage: Rc<Vec<u8>>,
    range: Range<usize>,
}

impl Default for ByteArray {
    fn default() -> Self {
        // Moving an array out of a unique runtime node must not allocate a new vector.
        thread_local! { static EMPTY: Rc<Vec<u8>> = Rc::default(); }
        Self::from(EMPTY.with(Rc::clone))
    }
}

impl From<Rc<Vec<u8>>> for ByteArray {
    fn from(storage: Rc<Vec<u8>>) -> Self {
        Self {
            range: 0..storage.len(),
            storage,
        }
    }
}

impl From<Vec<u8>> for ByteArray {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from(Rc::new(bytes))
    }
}

impl PartialEq for ByteArray {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.as_slice(), other.as_slice()) || self.as_slice() == other.as_slice()
    }
}
impl Eq for ByteArray {}
impl PartialOrd for ByteArray {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ByteArray {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_slice().cmp(other.as_slice())
    }
}

fn reserve(bytes: &mut Vec<u8>, n: usize) -> Result<()> {
    bytes
        .try_reserve_exact(n)
        .map_err(|_| "cannot allocate byte array".into())
}

impl ByteArray {
    pub fn new(length: &BigInt) -> Result<Option<Self>> {
        let Some(n) = usize::try_from(length)
            .ok()
            .filter(|&n| n <= isize::MAX as usize)
        else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        reserve(&mut bytes, n)?;
        bytes.resize(n, 0);
        Ok(Some(bytes.into()))
    }

    pub fn len(&self) -> usize {
        self.range.len()
    }

    pub fn is_empty(&self) -> bool {
        self.range.is_empty()
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.storage[self.range.clone()]
    }

    pub fn get(&self, offset: &BigInt) -> Option<u8> {
        self.as_slice().get(usize::try_from(offset).ok()?).copied()
    }

    pub fn slice(&self, offset: &BigInt, length: &BigInt) -> Option<Self> {
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(length).ok()?)?;
        (end <= self.len()).then(|| self.window(start..end))
    }

    pub fn tail(&self) -> Option<Self> {
        (!self.is_empty()).then(|| self.window(1..self.len()))
    }

    fn window(&self, range: Range<usize>) -> Self {
        if range.is_empty() {
            return Self::default();
        }
        let base = self.range.start;
        Self {
            storage: self.storage.clone(),
            range: base + range.start..base + range.end,
        }
    }

    /// The backing array would keep more hidden bytes than visible ones alive.
    pub fn is_short_window(&self) -> bool {
        self.len() < self.storage.len() - self.len()
    }

    pub fn compact(self) -> Result<Self> {
        if self.len() == self.storage.capacity() {
            return Ok(self);
        }
        Ok(self.copy_visible()?.into())
    }

    /// The platform owns its payload. Transfer an entire unaliased vector
    /// directly, but never expose or retain bytes outside a slice.
    pub fn into_vec(mut self) -> Result<Vec<u8>> {
        if self.len() == self.storage.len()
            && let Some(storage) = Rc::get_mut(&mut self.storage)
        {
            return Ok(std::mem::take(storage));
        }
        self.copy_visible()
    }

    fn copy_visible(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        reserve(&mut bytes, self.len())?;
        bytes.extend_from_slice(self.as_slice());
        Ok(bytes)
    }

    pub fn set(self, offset: &BigInt, byte: u8) -> Result<Option<Self>> {
        self.write_bytes(offset, &[byte])
    }

    pub fn write(self, offset: &BigInt, source: Self) -> Result<Option<Self>> {
        if self.len() == source.len() && offset == &BigInt::ZERO {
            return Ok(Some(source));
        }
        self.write_bytes(offset, source.as_slice())
    }

    /// The source can be another window of this allocation, or a stack-encoded word.
    pub fn write_bytes(mut self, offset: &BigInt, source: &[u8]) -> Result<Option<Self>> {
        let Ok(start) = usize::try_from(offset) else {
            return Ok(None);
        };
        let Some(end) = start
            .checked_add(source.len())
            .filter(|&end| end <= self.len())
        else {
            return Ok(None);
        };
        if source.is_empty() {
            return Ok(Some(self));
        }
        if let Some(unique) = Rc::get_mut(&mut self.storage) {
            unique[self.range.start + start..self.range.start + end].copy_from_slice(source);
            return Ok(Some(self));
        }
        let old = self.as_slice();
        if old[start..end] == *source {
            return Ok(Some(self));
        }
        // Copy only the visible, untouched bytes. The source remains live throughout.
        let mut bytes = Vec::new();
        reserve(&mut bytes, old.len())?;
        bytes.extend_from_slice(&old[..start]);
        bytes.extend_from_slice(source);
        bytes.extend_from_slice(&old[end..]);
        Ok(Some(bytes.into()))
    }

    pub fn push(self, value: u8) -> Result<Self> {
        self.extend(&[value])
    }

    pub fn append(mut self, other: Self) -> Result<Self> {
        if self.is_empty() {
            return Ok(other);
        }
        if other.is_empty() {
            return Ok(self);
        }
        if Rc::ptr_eq(&self.storage, &other.storage) && self.range.end == other.range.start {
            self.range.end = other.range.end;
            return Ok(self);
        }
        self.extend(other.as_slice())
    }

    fn extend(mut self, extra: &[u8]) -> Result<Self> {
        let len = self.len();
        let total = len
            .checked_add(extra.len())
            .ok_or("byte array length overflow")?;
        if let Some(unique) = Rc::get_mut(&mut self.storage) {
            // Reclaim both hidden ends once, then retain amortized vector growth.
            if self.range.start != 0 {
                unique.copy_within(self.range, 0);
            }
            unique.truncate(len);
            unique
                .try_reserve(extra.len())
                .map_err(|_| "cannot grow byte array")?;
            unique.extend_from_slice(extra);
            self.range = 0..total;
            return Ok(self);
        }
        let mut bytes = Vec::new();
        reserve(&mut bytes, total)?;
        bytes.extend_from_slice(self.as_slice());
        bytes.extend_from_slice(extra);
        Ok(bytes.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_share_storage_and_compare_only_the_visible_bytes() -> Result<()> {
        let data = ByteArray::from(vec![9, 1, 2, 3, 4, 8]);
        let block = data.slice(&1.into(), &4.into()).unwrap();
        let part = block.slice(&1.into(), &2.into()).unwrap();
        let twin = ByteArray::from(vec![2, 3]);
        assert!(Rc::ptr_eq(&data.storage, &part.storage));
        assert_eq!(part, twin);
        assert_eq!(part.cmp(&twin), Ordering::Equal);
        assert_ne!(block, data);
        let empty = part.slice(&2.into(), &0.into()).unwrap();
        assert!(empty.is_empty());
        assert!(!Rc::ptr_eq(&part.storage, &empty.storage));
        let compact = part.clone().compact()?;
        assert_eq!(compact, part);
        assert!(!Rc::ptr_eq(&part.storage, &compact.storage));
        assert_eq!(compact.storage.len(), 2);
        let joined = block.slice(&0.into(), &1.into()).unwrap().append(part)?;
        assert!(Rc::ptr_eq(&block.storage, &joined.storage));
        assert_eq!(joined.as_slice(), [1, 2, 3]);
        Ok(())
    }

    #[test]
    fn updates_reuse_unique_windows_and_detach_only_the_visible_range() -> Result<()> {
        let data = ByteArray::from(vec![0; 4096]);
        let window = data.slice(&700.into(), &4.into()).unwrap();
        let old = Rc::as_ptr(&data.storage);
        let same = window.clone().set(&0.into(), 0)?.unwrap();
        assert_eq!(Rc::as_ptr(&same.storage), old);
        let changed = same.write_bytes(&1.into(), &[3, 4])?.unwrap();
        assert_ne!(Rc::as_ptr(&changed.storage), old);
        assert_eq!(changed.storage.len(), 4);
        assert_eq!(window.as_slice(), [0; 4]);
        drop(data);
        let one = window.set(&1.into(), 42)?.unwrap();
        let two = one.write_bytes(&2.into(), &[7, 8])?.unwrap();
        assert_eq!(Rc::as_ptr(&two.storage), old);
        let grown = two.push(9)?.append(ByteArray::from(vec![10, 11]))?;
        assert_eq!(Rc::as_ptr(&grown.storage), old);
        assert_eq!(grown.as_slice(), [0, 42, 7, 8, 9, 10, 11]);
        let src = ByteArray::from(vec![5, 4, 3, 2]);
        let replaced = changed.write(&0.into(), src.clone())?.unwrap();
        assert!(Rc::ptr_eq(&src.storage, &replaced.storage));
        Ok(())
    }

    #[test]
    fn every_overlapping_pair_reads_the_original_source() -> Result<()> {
        let data = ByteArray::from((0..8u8).collect::<Vec<_>>());
        for start in 0..=8 {
            for end in start..=8 {
                let dst = data.window(start..end);
                for from in 0..=8 {
                    for to in from..=8 {
                        let src = data.window(from..to);
                        for at in 0..=dst.len() + 1 {
                            let got = dst.clone().write(&at.into(), src.clone())?;
                            let mut expected = dst.as_slice().to_vec();
                            if let Some(range) = expected.get_mut(at..at + src.len()) {
                                range.copy_from_slice(src.as_slice());
                                assert_eq!(got.unwrap().as_slice(), expected);
                            } else {
                                assert_eq!(got, None);
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(data.as_slice(), [0, 1, 2, 3, 4, 5, 6, 7]);
        Ok(())
    }

    #[test]
    fn impossible_lengths_and_offsets_never_wrap() -> Result<()> {
        let data = ByteArray::new(&4.into())?.unwrap();
        for invalid in [BigInt::from(-1), usize::MAX.into(), BigInt::from(1) << 128] {
            assert!(ByteArray::new(&invalid)?.is_none());
            assert!(data.get(&invalid).is_none());
            assert!(data.slice(&invalid, &0.into()).is_none());
            assert!(data.slice(&1.into(), &invalid).is_none());
            assert!(data.clone().set(&invalid, 1)?.is_none());
            assert!(data.clone().write_bytes(&invalid, &[])?.is_none());
        }
        Ok(())
    }
}
