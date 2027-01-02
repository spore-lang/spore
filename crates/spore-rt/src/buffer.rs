//! Adapters for the two runtimes' linked byte prefixes and compact tails.
pub mod wire;

use super::{Node, Result, Value};
pub use spore_numeric::bytes::ByteArray;
use std::rc::Rc;

pub trait ByteList: Clone {
    fn compact(&self) -> Option<&ByteArray>;
    fn uncons(&self) -> Result<Option<(u8, Self)>>;

    fn to_byte_array(&self) -> Result<ByteArray> {
        match self.compact() {
            Some(bytes) => Ok(bytes.clone()),
            None => Ok(self.collect_bytes()?.into()),
        }
    }

    fn into_raw_bytes(self) -> Result<Vec<u8>> {
        let Some(bytes) = self.compact().cloned() else {
            return self.collect_bytes();
        };
        drop(self);
        bytes.into_vec()
    }

    fn collect_bytes(&self) -> Result<Vec<u8>> {
        let mut list = self.clone();
        let mut bytes = Vec::new();
        loop {
            if let Some(tail) = list.compact() {
                bytes
                    .try_reserve(tail.len())
                    .map_err(|_| "cannot allocate byte list")?;
                bytes.extend_from_slice(tail.as_slice());
                break;
            }
            let Some((byte, next)) = list.uncons()? else {
                break;
            };
            bytes
                .try_reserve(1)
                .map_err(|_| "cannot allocate byte list")?;
            bytes.push(byte);
            list = next;
        }
        Ok(bytes)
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
            return Ok(std::mem::take(b));
        }
        self.byte_array().cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compact_tail_shares_exactly_its_window_and_a_mixed_list_keeps_its_prefix() -> Result<()> {
        let source = ByteArray::from(vec![9, 1, 2, 3, 8]);
        let window = source.slice(&1.into(), &3.into()).unwrap();
        let list = Value::byte_list(window);
        let rest = list.required("rest")?;
        let array = rest.to_byte_array()?;
        assert!(std::ptr::eq(array.as_slice(), &source.as_slice()[2..4]));
        assert_eq!(rest.raw_bytes()?, [2, 3]);
        let mixed = Value::record(
            "builtin.List.Item",
            "",
            vec![("value", Value::byte(7)), ("rest", rest)],
        );
        assert_eq!(mixed.to_byte_array()?.as_slice(), [7, 2, 3]);
        assert_eq!(array.set(&0.into(), 5)?.unwrap().as_slice(), [5, 3]);
        assert_eq!(list.raw_bytes()?, [1, 2, 3]);
        Ok(())
    }

    #[test]
    fn platform_output_can_take_the_vector_but_never_a_shared_or_hidden_range() -> Result<()> {
        let array = ByteArray::from(vec![0, 1, 128, 255]);
        let address = array.as_slice().as_ptr();
        let list = Value::byte_list(array);
        let mut shared = list.clone().into_raw_bytes()?;
        assert_ne!(shared.as_ptr(), address);
        shared[1] = 42;
        let owned = list.into_raw_bytes()?;
        assert_eq!(owned.as_ptr(), address);
        assert_eq!(owned, [0, 1, 128, 255]);

        let view = ByteArray::from(owned).slice(&1.into(), &2.into()).unwrap();
        let payload = Value::byte_list(view).into_raw_bytes()?;
        assert_eq!(payload, [1, 128]);
        Ok(())
    }

    #[test]
    fn storage_is_freed_with_the_last_value_even_while_the_runtime_is_alive() {
        let mut runtime = crate::Runtime::default();
        let bytes = Rc::new(vec![0; 128]);
        let storage = Rc::downgrade(&bytes);
        let value = Value::byte_array_val(bytes.into());
        let convert = Value::primitive(crate::aot::primitive("builtin.ByteArray.to_list").unwrap());
        let list = runtime.call(convert, vec![value.clone()]).unwrap();
        drop(value);
        assert!(storage.upgrade().is_some());
        drop(list);
        assert!(storage.upgrade().is_none());
        drop(runtime);
    }
}
