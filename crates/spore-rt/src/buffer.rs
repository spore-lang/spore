//! Fixed-size storage shared by aliases of a runtime value. A whole-buffer
//! snapshot owns the current bytes, so the next writer must first detach.
use super::float::FloatBits;
use super::machine_int::MachineInt;
use super::reuse::{self, Shared};
use super::{Node, Result, Value};
use num_bigint::BigInt;
use std::{borrow::Cow, cell::RefCell, rc::Rc};

pub struct ByteBuffer(RefCell<Rc<Vec<u8>>>);

fn copy(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(bytes.len()).ok()?;
    out.extend_from_slice(bytes);
    Some(out)
}

impl ByteBuffer {
    pub fn new(length: &BigInt) -> Option<Self> {
        let length = usize::try_from(length).ok()?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length).ok()?;
        bytes.resize(length, 0);
        Some(Self(RefCell::new(Rc::new(bytes))))
    }

    pub fn length(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn snapshot(&self, offset: &BigInt, length: &BigInt) -> Option<Rc<Vec<u8>>> {
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(length).ok()?)?;
        let bytes = self.0.borrow();
        let slice = bytes.get(start..end)?;
        if !slice.is_empty() && slice.len() == bytes.len() {
            Some(Rc::clone(&bytes))
        } else {
            // A short (including empty) snapshot never retains unrelated bytes.
            Some(Rc::new(copy(slice)?))
        }
    }

    pub fn write(&self, offset: &BigInt, source: &impl ByteList) -> Result<bool> {
        let Ok(start) = usize::try_from(offset) else {
            return Ok(false);
        };
        if let Some(bytes) = source.compact() {
            return Ok(self.write_at(start, bytes));
        }
        let Some(limit) = self.length().checked_sub(start) else {
            return Ok(false);
        };
        Ok(source
            .collect_bytes(limit)?
            .is_some_and(|bytes| self.write_range(start, Cow::Owned(bytes))))
    }

    pub fn read_bytes<const N: usize>(&self, offset: &BigInt) -> Option<[u8; N]> {
        let start = usize::try_from(offset).ok()?;
        let bytes = self.0.borrow();
        let end = start.checked_add(N)?;
        let slice = bytes.get(start..end)?;
        let mut out = [0u8; N];
        out.copy_from_slice(slice);
        Some(out)
    }

    pub fn write_bytes(&self, offset: &BigInt, source: &[u8]) -> bool {
        let Ok(start) = usize::try_from(offset) else {
            return false;
        };
        self.write_at(start, source)
    }

    fn write_at(&self, start: usize, source: &[u8]) -> bool {
        self.write_range(start, Cow::Borrowed(source))
    }

    fn write_range(&self, start: usize, source: Cow<'_, [u8]>) -> bool {
        let mut storage = self.0.borrow_mut();
        if start > storage.len() || source.len() > storage.len() - start {
            return false;
        }
        if source.is_empty() {
            return true;
        }
        let end = start + source.len();
        reuse::update(
            &mut storage,
            source,
            |bytes, source| bytes[start..end].copy_from_slice(&source),
            |bytes, source| {
                let old = &bytes[start..end];
                if std::ptr::eq(source.as_ref(), old) || source == old {
                    return Shared::Keep;
                }
                // Take an already validated full replacement. For a partial
                // write, copy just the unchanged regions around the new data.
                if source.len() == bytes.len()
                    && let Cow::Owned(bytes) = source
                {
                    return Shared::Replace(bytes);
                }
                let mut next = Vec::new();
                if next.try_reserve_exact(bytes.len()).is_err() {
                    return Shared::Reject;
                }
                next.extend_from_slice(&bytes[..start]);
                next.extend_from_slice(&source);
                next.extend_from_slice(&bytes[end..]);
                Shared::Replace(next)
            },
        )
    }
}

/// Both runtimes can put a linked prefix in front of a compact byte tail.
pub trait ByteList: Clone {
    fn compact(&self) -> Option<&[u8]>;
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
    pub(super) fn buffer(&self) -> Result<&ByteBuffer> {
        match &*self.0 {
            Node::Buffer(b) => Ok(b),
            _ => Err("not a byte buffer".into()),
        }
    }

    pub(super) fn new_buffer(length: &BigInt) -> Self {
        let value = ByteBuffer::new(length).map(|b| Self(Rc::new(Node::Buffer(b))));
        Self::option(value, "ByteBuffer")
    }

    pub(super) fn snapshot(&self, offset: &BigInt, length: &BigInt) -> Result<Self> {
        let value = self
            .buffer()?
            .snapshot(offset, length)
            .map(|bytes| Self(Rc::new(Node::Bytes(bytes, 0))));
        Ok(Self::option(value, "List[Byte]"))
    }

    pub(super) fn buffer_read(&self, method: &str, offset: &BigInt) -> Result<Self> {
        let buf = self.buffer()?;
        Ok(match method {
            "read_u8" => Self::option(buf.read_bytes::<1>(offset).map(|[b]| Self::byte(b)), "Byte"),
            "read_u16_le" => Self::option(
                buf.read_bytes::<2>(offset)
                    .map(|b| Self::machine_int_val(MachineInt::U16(u16::from_le_bytes(b)))),
                "numeric.U16",
            ),
            "read_u16_be" => Self::option(
                buf.read_bytes::<2>(offset)
                    .map(|b| Self::machine_int_val(MachineInt::U16(u16::from_be_bytes(b)))),
                "numeric.U16",
            ),
            "read_u32_le" => Self::option(
                buf.read_bytes::<4>(offset)
                    .map(|b| Self::machine_int_val(MachineInt::U32(u32::from_le_bytes(b)))),
                "numeric.U32",
            ),
            "read_u32_be" => Self::option(
                buf.read_bytes::<4>(offset)
                    .map(|b| Self::machine_int_val(MachineInt::U32(u32::from_be_bytes(b)))),
                "numeric.U32",
            ),
            "read_u64_le" => Self::option(
                buf.read_bytes::<8>(offset)
                    .map(|b| Self::machine_int_val(MachineInt::U64(u64::from_le_bytes(b)))),
                "numeric.U64",
            ),
            "read_u64_be" => Self::option(
                buf.read_bytes::<8>(offset)
                    .map(|b| Self::machine_int_val(MachineInt::U64(u64::from_be_bytes(b)))),
                "numeric.U64",
            ),
            "read_f32_le" => Self::option(
                buf.read_bytes::<4>(offset)
                    .map(|b| Self::float_val(FloatBits::F32(u32::from_le_bytes(b)))),
                "numeric.F32",
            ),
            "read_f32_be" => Self::option(
                buf.read_bytes::<4>(offset)
                    .map(|b| Self::float_val(FloatBits::F32(u32::from_be_bytes(b)))),
                "numeric.F32",
            ),
            "read_f64_le" => Self::option(
                buf.read_bytes::<8>(offset)
                    .map(|b| Self::float_val(FloatBits::F64(u64::from_le_bytes(b)))),
                "numeric.F64",
            ),
            "read_f64_be" => Self::option(
                buf.read_bytes::<8>(offset)
                    .map(|b| Self::float_val(FloatBits::F64(u64::from_be_bytes(b)))),
                "numeric.F64",
            ),
            _ => return Err(format!("unknown ByteBuffer read '{method}'")),
        })
    }

    pub(super) fn buffer_write(&self, method: &str, offset: &BigInt, value: &Self) -> Result<Self> {
        let buf = self.buffer()?;
        let ok = match method {
            "write_u8" => {
                let MachineInt::U8(v) = value.machine_int()? else {
                    return Err("expected Byte".into());
                };
                buf.write_bytes(offset, &[v])
            }
            "write_u16_le" => {
                let MachineInt::U16(v) = value.machine_int()? else {
                    return Err("expected U16".into());
                };
                buf.write_bytes(offset, &v.to_le_bytes())
            }
            "write_u16_be" => {
                let MachineInt::U16(v) = value.machine_int()? else {
                    return Err("expected U16".into());
                };
                buf.write_bytes(offset, &v.to_be_bytes())
            }
            "write_u32_le" => {
                let MachineInt::U32(v) = value.machine_int()? else {
                    return Err("expected U32".into());
                };
                buf.write_bytes(offset, &v.to_le_bytes())
            }
            "write_u32_be" => {
                let MachineInt::U32(v) = value.machine_int()? else {
                    return Err("expected U32".into());
                };
                buf.write_bytes(offset, &v.to_be_bytes())
            }
            "write_u64_le" => {
                let MachineInt::U64(v) = value.machine_int()? else {
                    return Err("expected U64".into());
                };
                buf.write_bytes(offset, &v.to_le_bytes())
            }
            "write_u64_be" => {
                let MachineInt::U64(v) = value.machine_int()? else {
                    return Err("expected U64".into());
                };
                buf.write_bytes(offset, &v.to_be_bytes())
            }
            "write_f32_le" => {
                let FloatBits::F32(v) = value.float_bits()? else {
                    return Err("expected F32".into());
                };
                buf.write_bytes(offset, &v.to_le_bytes())
            }
            "write_f32_be" => {
                let FloatBits::F32(v) = value.float_bits()? else {
                    return Err("expected F32".into());
                };
                buf.write_bytes(offset, &v.to_be_bytes())
            }
            "write_f64_le" => {
                let FloatBits::F64(v) = value.float_bits()? else {
                    return Err("expected F64".into());
                };
                buf.write_bytes(offset, &v.to_le_bytes())
            }
            "write_f64_be" => {
                let FloatBits::F64(v) = value.float_bits()? else {
                    return Err("expected F64".into());
                };
                buf.write_bytes(offset, &v.to_be_bytes())
            }
            _ => return Err(format!("unknown ByteBuffer write '{method}'")),
        };
        Ok(Self::boolean(ok))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_nonempty_whole_snapshots_share_storage_until_the_first_write() {
        let start = BigInt::from(0);
        let len = BigInt::from(4);
        let buffer = ByteBuffer::new(&len).unwrap();
        let whole = buffer.snapshot(&start, &len).unwrap();
        let part = buffer.snapshot(&1.into(), &2.into()).unwrap();
        let empty = buffer.snapshot(&len, &start).unwrap();
        assert!(Rc::ptr_eq(&whole, &buffer.0.borrow()));
        assert!(!Rc::ptr_eq(&whole, &part));
        assert!(!Rc::ptr_eq(&whole, &empty));
        assert!(empty.is_empty());
        assert!(buffer.write_at(4, &[]));
        assert!(!buffer.write_at(3, &[8, 9]));
        assert!(Rc::ptr_eq(&whole, &buffer.0.borrow()));
        assert!(buffer.write_bytes(&start, &0x04030201u32.to_le_bytes()));
        assert!(!Rc::ptr_eq(&whole, &buffer.0.borrow()));
        assert_eq!(whole.as_slice(), [0; 4]);
        assert_eq!(part.as_slice(), [0; 2]);
        assert_eq!(buffer.0.borrow().as_slice(), [1, 2, 3, 4]);
    }

    #[test]
    fn writes_from_shared_snapshots_preserve_the_old_source_and_unaffected_bytes() {
        let buffer = ByteBuffer::new(&6.into()).unwrap();
        assert!(buffer.write_at(0, &[1, 2, 3, 4, 5, 6]));
        let original = buffer.snapshot(&0.into(), &6.into()).unwrap();
        assert!(buffer.write_at(0, &original));
        assert!(buffer.write_at(2, &[3, 4]));
        assert!(Rc::ptr_eq(&original, &buffer.0.borrow()));
        assert!(buffer.write_at(1, &original[2..5]));
        assert_eq!(original.as_slice(), [1, 2, 3, 4, 5, 6]);
        assert_eq!(buffer.0.borrow().as_slice(), [1, 3, 4, 5, 5, 6]);
    }

    #[test]
    fn full_staged_writes_reuse_the_allocation_after_validation() {
        let buffer = ByteBuffer::new(&4.into()).unwrap();
        let old = buffer.snapshot(&0.into(), &4.into()).unwrap();
        let staged = vec![9, 8, 7, 6];
        let ptr = staged.as_ptr();
        assert!(!buffer.write_at(1, &staged));
        assert!(Rc::ptr_eq(&old, &buffer.0.borrow()));
        assert!(buffer.write_range(0, Cow::Owned(staged)));
        assert_eq!(ptr, buffer.0.borrow().as_ptr());
        assert_eq!(old.as_slice(), [0; 4]);
        let mixed = Value::record(
            "builtin.List.Item",
            "",
            vec![
                ("value", Value::byte(1)),
                ("rest", Value::bytes(vec![2, 3, 4])),
            ],
        );
        assert!(!buffer.write(&1.into(), &mixed).unwrap());
        assert_eq!(buffer.0.borrow().as_slice(), [9, 8, 7, 6]);
        assert!(buffer.write(&0.into(), &mixed).unwrap());
        assert_eq!(buffer.0.borrow().as_slice(), [1, 2, 3, 4]);
    }

    #[test]
    fn unrepresentable_capacities_and_wrapping_ranges_fail_without_allocating() {
        let max = BigInt::from(usize::MAX);
        let len = BigInt::from(4);
        assert!(ByteBuffer::new(&max).is_none());
        let buffer = ByteBuffer::new(&len).unwrap();
        assert!(buffer.snapshot(&len, &max).is_none());
        assert!(buffer.snapshot(&max, &len).is_none());
        assert!(!buffer.write_bytes(&max, &0u32.to_le_bytes()));
        assert_eq!(buffer.0.borrow().as_slice(), [0; 4]);
    }

    #[test]
    fn storage_is_freed_with_the_last_alias_even_while_the_runtime_is_alive() {
        let mut runtime = crate::Runtime::default();
        let new = Value::primitive(crate::aot::primitive("builtin.ByteBuffer.new").unwrap());
        let value = runtime
            .call(new, vec![Value::int(128)])
            .unwrap()
            .required("value")
            .unwrap();
        let alias = value.clone();
        let storage = Rc::downgrade(&value.buffer().unwrap().0.borrow());
        drop(value);
        assert!(storage.upgrade().is_some());
        drop(alias);
        assert!(storage.upgrade().is_none());
        drop(runtime);
    }
}
