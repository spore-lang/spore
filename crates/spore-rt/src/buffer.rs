//! Pure value-semantic contiguous byte sequence with RC == 1 copy-on-write
//! mutation and O(1) whole-buffer sharing with compact `List[Byte]` tails.
use super::{Node, Result, Value};
use num_bigint::BigInt;
use std::{borrow::Cow, rc::Rc};

thread_local! {
    static EMPTY: Rc<Vec<u8>> = Rc::new(Vec::new());
}

fn empty_array() -> ByteArray {
    ByteArray(EMPTY.with(Rc::clone))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ByteArray(Rc<Vec<u8>>);

fn copy(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(bytes.len()).ok()?;
    out.extend_from_slice(bytes);
    Some(out)
}

impl ByteArray {
    pub fn new(length: &BigInt) -> Option<Self> {
        let length = usize::try_from(length).ok()?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length).ok()?;
        bytes.resize(length, 0);
        Some(Self(Rc::new(bytes)))
    }

    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self(Rc::new(bytes))
    }

    pub fn from_rc(bytes: Rc<Vec<u8>>) -> Self {
        Self(bytes)
    }

    pub fn as_rc(&self) -> Rc<Vec<u8>> {
        Rc::clone(&self.0)
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    pub fn from_list(source: &impl ByteList) -> Result<Self> {
        if let Some(whole) = source.compact_whole() {
            return Ok(Self(whole));
        }
        if let Some(bytes) = source.compact() {
            return Ok(Self(Rc::new(
                copy(bytes).ok_or("cannot allocate byte array")?,
            )));
        }
        let bytes = source
            .collect_bytes(usize::MAX)?
            .ok_or("cannot allocate byte array")?;
        Ok(Self(Rc::new(bytes)))
    }

    pub fn length(&self) -> usize {
        self.0.len()
    }

    pub fn get(&self, offset: &BigInt) -> Option<u8> {
        let i = usize::try_from(offset).ok()?;
        self.0.get(i).copied()
    }

    pub fn set(mut self, offset: &BigInt, value: u8) -> Option<Self> {
        let i = usize::try_from(offset).ok()?;
        if i >= self.0.len() {
            return None;
        }
        if let Some(unique) = Rc::get_mut(&mut self.0) {
            unique[i] = value;
            return Some(self);
        }
        if self.0[i] == value {
            return Some(self);
        }
        let mut bytes = copy(&self.0)?;
        bytes[i] = value;
        Some(Self(Rc::new(bytes)))
    }

    pub fn write(self, offset: &BigInt, source: &impl ByteList) -> Result<Option<Self>> {
        let Ok(start) = usize::try_from(offset) else {
            return Ok(None);
        };
        if let Some(bytes) = source.compact() {
            return Ok(self.write_range(start, Cow::Borrowed(bytes)));
        }
        let Some(limit) = self.length().checked_sub(start) else {
            return Ok(None);
        };
        Ok(source
            .collect_bytes(limit)?
            .and_then(|bytes| self.write_range(start, Cow::Owned(bytes))))
    }

    fn write_range(mut self, start: usize, source: Cow<'_, [u8]>) -> Option<Self> {
        if start > self.0.len() || source.len() > self.0.len() - start {
            return None;
        }
        if source.is_empty() {
            return Some(self);
        }
        let range = start..start + source.len();
        if let Some(unique) = Rc::get_mut(&mut self.0) {
            unique[range].copy_from_slice(&source);
            return Some(self);
        }
        let old = &self.0[range.clone()];
        if std::ptr::eq(source.as_ref(), old) || source == old {
            return Some(self);
        }
        // A live alias or snapshot retains the old bytes. Reuse an already
        // staged full replacement, or copy untouched prefixes/suffixes.
        if source.len() == self.0.len()
            && let Cow::Owned(bytes) = source
        {
            return Some(Self(Rc::new(bytes)));
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(self.0.len()).ok()?;
        bytes.extend_from_slice(&self.0[..start]);
        bytes.extend_from_slice(&source);
        bytes.extend_from_slice(&self.0[range.end..]);
        Some(Self(Rc::new(bytes)))
    }

    pub fn slice(&self, offset: &BigInt, length: &BigInt) -> Option<Rc<Vec<u8>>> {
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(length).ok()?)?;
        let slice = self.0.get(start..end)?;
        if !slice.is_empty() && slice.len() == self.0.len() {
            Some(Rc::clone(&self.0))
        } else {
            // A short (including empty) slice never pins unrelated backing bytes.
            Some(Rc::new(copy(slice)?))
        }
    }

    pub fn to_list(&self) -> Rc<Vec<u8>> {
        if self.0.is_empty() {
            Rc::new(Vec::new())
        } else {
            Rc::clone(&self.0)
        }
    }

    pub fn push(mut self, value: u8) -> Result<Self> {
        if let Some(unique) = Rc::get_mut(&mut self.0) {
            unique
                .try_reserve(1)
                .map_err(|_| "cannot grow byte array")?;
            unique.push(value);
            return Ok(self);
        }
        let total = self
            .0
            .len()
            .checked_add(1)
            .ok_or("byte array size overflow")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(total)
            .map_err(|_| "cannot grow byte array")?;
        bytes.extend_from_slice(&self.0);
        bytes.push(value);
        Ok(Self(Rc::new(bytes)))
    }

    pub fn append(mut self, other: Self) -> Result<Self> {
        if other.0.is_empty() {
            return Ok(self);
        }
        if self.0.is_empty() {
            return Ok(other);
        }
        if let Some(unique) = Rc::get_mut(&mut self.0) {
            unique
                .try_reserve(other.0.len())
                .map_err(|_| "cannot grow byte array")?;
            unique.extend_from_slice(&other.0);
            return Ok(self);
        }
        let total = self
            .0
            .len()
            .checked_add(other.0.len())
            .ok_or("byte array size overflow")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(total)
            .map_err(|_| "cannot grow byte array")?;
        bytes.extend_from_slice(&self.0);
        bytes.extend_from_slice(&other.0);
        Ok(Self(Rc::new(bytes)))
    }

    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

/// Both runtimes can put a linked prefix in front of a compact byte tail.
pub trait ByteList: Clone {
    fn compact(&self) -> Option<&[u8]>;
    fn compact_whole(&self) -> Option<Rc<Vec<u8>>> {
        None
    }
    fn uncons(&self) -> Result<Option<(u8, Self)>>;

    /// Stage the complete source before a write. Stop at the first byte
    /// beyond the destination or on allocation failure.
    fn collect_bytes(&self, limit: usize) -> Result<Option<Vec<u8>>> {
        let mut list = self.clone();
        let mut bytes = Vec::new();
        loop {
            if let Some(tail) = list.compact() {
                if tail.len() > limit - bytes.len() || bytes.try_reserve(tail.len()).is_err() {
                    return Ok(None);
                }
                bytes.extend_from_slice(tail);
                break;
            }
            let Some((byte, next)) = list.uncons()? else {
                break;
            };
            if bytes.len() == limit || bytes.try_reserve(1).is_err() {
                return Ok(None);
            }
            bytes.push(byte);
            list = next;
        }
        Ok(Some(bytes))
    }
}

impl Value {
    pub fn byte_array(&self) -> Result<&ByteArray> {
        match &*self.0 {
            Node::ByteArray(b) => Ok(b),
            _ => Err("not a byte array".into()),
        }
    }

    pub fn byte_array_val(b: ByteArray) -> Self {
        Self(Rc::new(Node::ByteArray(b)))
    }

    pub(super) fn into_byte_array(mut self) -> Result<ByteArray> {
        if let Some(Node::ByteArray(b)) = Rc::get_mut(&mut self.0) {
            return Ok(std::mem::replace(b, empty_array()));
        }
        match &*self.0 {
            Node::ByteArray(b) => Ok(b.clone()),
            _ => Err("not a byte array".into()),
        }
    }

    pub(super) fn new_byte_array(length: &BigInt) -> Self {
        let value = ByteArray::new(length).map(Self::byte_array_val);
        Self::option(value, "ByteArray")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_updates_mutate_in_place_without_copying() {
        let a = ByteArray::new(&4.into()).unwrap();
        let orig_ptr = Rc::as_ptr(&a.0);

        let a = a.set(&1.into(), 0x2a).unwrap();
        assert_eq!(Rc::as_ptr(&a.0), orig_ptr);
        assert_eq!(a.as_slice(), [0, 0x2a, 0, 0]);

        let a = a
            .write(&2.into(), &Value::bytes(vec![0xab, 0xcd]))
            .unwrap()
            .unwrap();
        assert_eq!(Rc::as_ptr(&a.0), orig_ptr);
        assert_eq!(a.as_slice(), [0, 0x2a, 0xab, 0xcd]);

        let mut a = a.push(0xef).unwrap();
        assert_eq!(a.as_slice(), [0, 0x2a, 0xab, 0xcd, 0xef]);

        let other = ByteArray::from_vec(vec![0x11, 0x22]);
        let before_append = Rc::as_ptr(&a.0);
        let cap = a.0.capacity();
        if cap >= a.length() + other.length() {
            a = a.append(other).unwrap();
            assert_eq!(Rc::as_ptr(&a.0), before_append);
        } else {
            a = a.append(other).unwrap();
        }
        assert_eq!(a.as_slice(), [0, 0x2a, 0xab, 0xcd, 0xef, 0x11, 0x22]);
    }

    #[test]
    fn shared_arrays_and_slices_detach_before_mutation_without_mutating_aliases() {
        let base = ByteArray::new(&4.into()).unwrap();
        let base = base
            .write(&0.into(), &Value::bytes(vec![1, 2, 3, 4]))
            .unwrap()
            .unwrap();
        let alias = base.clone();
        let whole_slice = base.slice(&0.into(), &4.into()).unwrap();
        let part_slice = base.slice(&1.into(), &2.into()).unwrap();
        let empty_slice = base.slice(&4.into(), &0.into()).unwrap();

        assert!(Rc::ptr_eq(&whole_slice, &base.0));
        assert!(!Rc::ptr_eq(&part_slice, &base.0));
        assert!(empty_slice.is_empty());

        let detached = base.set(&0.into(), 99).unwrap();
        assert!(!Rc::ptr_eq(&detached.0, &alias.0));
        assert_eq!(alias.as_slice(), [1, 2, 3, 4]);
        assert_eq!(whole_slice.as_slice(), [1, 2, 3, 4]);
        assert_eq!(detached.as_slice(), [99, 2, 3, 4]);

        let self_appended = alias.clone().append(alias.clone()).unwrap();
        assert_eq!(self_appended.as_slice(), [1, 2, 3, 4, 1, 2, 3, 4]);
        assert_eq!(alias.as_slice(), [1, 2, 3, 4]);

        let pushed_shared = alias.clone().push(5).unwrap();
        assert_eq!(pushed_shared.as_slice(), [1, 2, 3, 4, 5]);
        assert_eq!(alias.as_slice(), [1, 2, 3, 4]);
    }

    #[test]
    fn from_list_and_to_list_preserve_compact_sharing_and_full_staged_writes_reuse() {
        let list = Value::bytes(vec![9, 8, 7, 6]);
        let arr = ByteArray::from_list(&list).unwrap();
        assert!(Rc::ptr_eq(&arr.to_list(), &list.compact_whole().unwrap()));

        let arr_alias = arr.clone();
        let staged = vec![1, 2, 3, 4];
        let ptr = staged.as_ptr();
        let replaced = arr.write_range(0, Cow::Owned(staged)).unwrap();
        assert_eq!(ptr, replaced.0.as_ptr());
        assert_eq!(arr_alias.as_slice(), [9, 8, 7, 6]);

        let mixed = Value::record(
            "builtin.List.Item",
            "",
            vec![
                ("value", Value::byte(5)),
                ("rest", Value::bytes(vec![6, 7, 8])),
            ],
        );
        assert!(replaced.clone().write(&1.into(), &mixed).unwrap().is_none());
        let updated = replaced.write(&0.into(), &mixed).unwrap().unwrap();
        assert_eq!(updated.as_slice(), [5, 6, 7, 8]);
    }

    #[test]
    fn unrepresentable_capacities_and_wrapping_ranges_fail_cleanly() {
        let max = BigInt::from(usize::MAX);
        let len = BigInt::from(4);
        assert!(ByteArray::new(&(-1).into()).is_none());
        assert!(ByteArray::new(&max).is_none());
        let arr = ByteArray::new(&len).unwrap();
        assert!(arr.slice(&len, &max).is_none());
        assert!(arr.slice(&max, &len).is_none());
        assert!(arr.clone().set(&(-1).into(), 1).is_none());
        assert!(arr.set(&max, 1).is_none());
    }

    #[test]
    fn storage_is_freed_with_the_last_value_even_while_the_runtime_is_alive() {
        let mut runtime = crate::Runtime::default();
        let new = Value::primitive(crate::aot::primitive("builtin.ByteArray.new").unwrap());
        let value = runtime
            .call(new, vec![Value::int(128)])
            .unwrap()
            .required("value")
            .unwrap();
        let alias = value.clone();
        let storage = Rc::downgrade(&value.byte_array().unwrap().0);
        drop(value);
        assert!(storage.upgrade().is_some());
        drop(alias);
        assert!(storage.upgrade().is_none());
        drop(runtime);
    }
}
