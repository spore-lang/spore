use super::buffer::{ByteArray, ByteList};
use super::machine_int::MachineInt;
use super::{Node, Result, Runtime, Value};
use std::{cell::OnceCell, rc::Rc};

impl Value {
    pub fn list(
        empty: impl Into<std::borrow::Cow<'static, str>>,
        item: impl Into<std::borrow::Cow<'static, str>> + Clone,
        values: impl DoubleEndedIterator<Item = Self>,
    ) -> Self {
        values.rev().fold(
            Self::record("builtin.List.Empty", empty, vec![]),
            |tail, value| {
                Self::record(
                    "builtin.List.Item",
                    item.clone(),
                    vec![("value", value), ("rest", tail)],
                )
            },
        )
    }
    pub fn array(label: impl Into<super::Label>, items: Vec<Self>) -> Self {
        Self::record(
            "builtin.Array",
            label,
            vec![
                ("length", Self::int(items.len())),
                ("get_or", Self::index(items)),
            ],
        )
    }
    pub(super) fn array_index(&self) -> Result<Self> {
        let mut items = Vec::new();
        let (_, tail) = self.clone().fold_prefix((), |(), value| {
            items.push(value);
            Ok(())
        })?;
        let Some(tail) = tail else {
            return Ok(Self::index(items));
        };
        // A long-lived index can pin a large allocation through a short view.
        // All other immutable views can share storage until an actual write.
        items.push(match &*tail.0 {
            Node::Bytes(bytes) if bytes.is_short_window() => {
                Self::byte_list(bytes.clone().compact()?)
            }
            _ => tail,
        });
        // Only this getter has a trailing capture. Ordinary arrays can
        // themselves contain byte lists, even as their last element.
        Ok(Self::closure(
            |_, env, args| {
                let (tail, items) = env.split_last().unwrap();
                let value = usize::try_from(args[0].integer()?).ok().and_then(|i| {
                    items.get(i).cloned().or_else(|| {
                        tail.compact()?
                            .as_slice()
                            .get(i - items.len())
                            .copied()
                            .map(Self::byte)
                    })
                });
                Ok(super::Next::Done(value.unwrap_or_else(|| args[1].clone())))
            },
            items,
        ))
    }

    // Neither indexing nor a left fold exposes intermediate tails. Leave
    // compact bytes to the consumer, which may never need to expand them.
    fn fold_prefix<A>(
        mut self,
        mut acc: A,
        mut step: impl FnMut(A, Self) -> Result<A>,
    ) -> Result<(A, Option<Self>)> {
        while let Node::Record {
            tag: "builtin.List.Item",
            ..
        } = &*self.0
        {
            acc = step(acc, self.required("value")?)?;
            self = self.required("rest")?;
        }
        match &*self.0 {
            Node::Bytes(bytes) if !bytes.is_empty() => return Ok((acc, Some(self))),
            Node::Scalars(text, start) => {
                for c in text.as_str()?[*start..].chars() {
                    acc = step(acc, Self::scalar(c))?;
                }
            }
            _ if self.tag() == Some("builtin.List.Empty") => {}
            _ => return Err("not a list".into()),
        }
        Ok((acc, None))
    }
    fn index(items: Vec<Self>) -> Self {
        Self::closure(
            |_, items, args| {
                let index = usize::try_from(args[0].integer()?).ok();
                let value = index.and_then(|i| items.get(i)).unwrap_or(&args[1]);
                Ok(super::Next::Done(value.clone()))
            },
            items,
        )
    }
    pub fn scalars(&self) -> Result<Self> {
        self.as_str()?;
        Ok(Self(Rc::new(Node::Scalars(self.clone(), 0))))
    }
    pub fn from_scalars(&self) -> Result<Self> {
        let mut out = String::new();
        let mut cur = self.clone();
        loop {
            if let Node::Scalars(source, start) = &*cur.0 {
                out.push_str(&source.as_str()?[*start..]);
                return Ok(Self::text(out));
            }
            match cur.tag() {
                Some("builtin.List.Empty") => return Ok(Self::text(out)),
                Some("builtin.List.Item") => {
                    out.push(cur.required("value")?.scalar_char()?);
                    cur = cur.required("rest")?;
                }
                _ => return Err("not a scalar list".into()),
            }
        }
    }
    pub fn scalar(c: char) -> Self {
        thread_local! {
            static ASCII: [OnceCell<Value>; 128] = const { [const { OnceCell::new() }; 128] };
        }
        if c.is_ascii() {
            ASCII.with(|values| {
                values[c as usize]
                    .get_or_init(|| Self(Rc::new(Node::Scalar(c))))
                    .clone()
            })
        } else {
            Self(Rc::new(Node::Scalar(c)))
        }
    }
    pub fn bytes(bytes: Vec<u8>) -> Self {
        Self::byte_list(bytes.into())
    }
    pub fn byte(n: u8) -> Self {
        thread_local! {
            static BYTES: [OnceCell<Value>; 256] = const { [const { OnceCell::new() }; 256] };
        }
        BYTES.with(|bytes| {
            bytes[usize::from(n)]
                .get_or_init(|| Self::machine_int_val(MachineInt::U8(n)))
                .clone()
        })
    }
    // A size check before a bulk write needs no per-element projection,
    // callback, or intermediate Int. Only a linked prefix needs traversal.
    pub(super) fn list_length(&self) -> Result<usize> {
        let mut xs = self;
        let mut count = 0;
        loop {
            match &*xs.0 {
                Node::Bytes(bytes) => return Ok(count + bytes.len()),
                Node::Scalars(text, start) => {
                    return Ok(count + text.as_str()?[*start..].chars().count());
                }
                Node::Record {
                    tag: "builtin.List.Empty",
                    ..
                } => return Ok(count),
                Node::Record {
                    tag: "builtin.List.Item",
                    fields,
                    ..
                } => {
                    xs = &fields
                        .iter()
                        .find(|(key, _)| *key == "rest")
                        .ok_or("missing list tail")?
                        .1;
                    count += 1;
                }
                _ => return Err("not a list".into()),
            }
        }
    }
    fn byte_value(&self) -> Result<u8> {
        match self.machine_int()? {
            MachineInt::U8(byte) => Ok(byte),
            _ => Err("not a byte".into()),
        }
    }

    pub fn raw_bytes(&self) -> Result<Vec<u8>> {
        self.collect_bytes()
    }
}

impl ByteList for Value {
    fn compact(&self) -> Option<&ByteArray> {
        match &*self.0 {
            Node::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    fn uncons(&self) -> Result<Option<(u8, Self)>> {
        // The normal constructor order lets us inspect the byte in place
        // and retain only the tail. Keep named lookup for other layouts.
        if let Node::Record {
            tag: "builtin.List.Item",
            fields,
            ..
        } = &*self.0
            && let [("value", value), ("rest", tail)] = fields.as_slice()
        {
            return Ok(Some((value.byte_value()?, tail.clone())));
        }
        match self.tag() {
            Some("builtin.List.Empty") => Ok(None),
            Some("builtin.List.Item") => Ok(Some((
                self.required("value")?.byte_value()?,
                self.required("rest")?,
            ))),
            _ => Err("not a byte list".into()),
        }
    }
}

impl Runtime {
    pub(super) fn fold_left(&mut self, step: &Value, acc: Value, list: Value) -> Result<Value> {
        let mut apply = |acc, item| self.call(step.clone(), vec![acc, item]);
        let (mut acc, tail) = list.fold_prefix(acc, &mut apply)?;
        if let Some(bytes) = tail.as_ref().and_then(Value::compact) {
            for &byte in bytes.as_slice() {
                acc = apply(acc, Value::byte(byte))?;
            }
        }
        Ok(acc)
    }

    pub fn fold(&mut self, mut acc: Value, step: Value, mut list: Value) -> Result<Value> {
        // Retain each original tail: an induction step can inspect it as well
        // as the folded result. Byte slices share the host allocation.
        let mut work = vec![];
        while list.tag() == Some("builtin.List.Item") {
            let value = list.required("value")?;
            list = list.required("rest")?;
            work.push((value, list.clone()));
        }
        if list.tag() != Some("builtin.List.Empty") {
            return Err("not a list".into());
        }
        for (value, tail) in work.into_iter().rev() {
            acc = self.call(step.clone(), vec![value, tail, acc])?;
        }
        Ok(acc)
    }
}

#[test]
fn both_record_layouts_require_u8_before_a_compact_tail() -> Result<()> {
    for reversed in [false, true] {
        let prepend = |head| {
            let mut fields = vec![("value", head), ("rest", Value::bytes(vec![0, 255]))];
            if reversed {
                fields.reverse();
            }
            Value::record("builtin.List.Item", "", fields)
        };
        assert_eq!(prepend(Value::byte(128)).raw_bytes()?, [128, 0, 255]);
        assert!(prepend(Value::int(128)).raw_bytes().is_err());
        assert!(
            prepend(Value::machine_int_val(MachineInt::U16(128)))
                .raw_bytes()
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn array_index_keeps_compact_storage_but_not_the_list_spine() -> Result<()> {
    let bytes = Rc::new(vec![1, 2, 3, 4]);
    let snapshot = Rc::downgrade(&bytes);
    let list = Value::record(
        "builtin.List.Item",
        "",
        vec![
            (
                "rest",
                Value::byte_list(ByteArray::from(bytes).tail().unwrap()),
            ),
            ("value", Value::byte(9)),
        ],
    );
    let spine = Rc::downgrade(&list.0);
    let get = list.array_index()?;
    drop(list);
    assert!(spine.upgrade().is_none());
    assert!(snapshot.upgrade().is_some());
    let mut vm = Runtime::default();
    for (i, expected) in [(-1, 7), (0, 9), (1, 2), (3, 4), (4, 7)] {
        let value = vm.call(get.clone(), vec![Value::int(i), Value::byte(7)])?;
        assert_eq!(value.machine_int()?, MachineInt::U8(expected));
    }
    drop(get);
    assert!(snapshot.upgrade().is_none());
    Ok(())
}

#[test]
fn a_byte_index_shares_the_full_array_until_a_write_changes_its_contents() -> Result<()> {
    let array = ByteArray::new(&8.into())?.unwrap();
    let storage = array.as_slice().as_ptr();
    let list = Value::byte_list(array.clone());
    let source = Rc::downgrade(&list.0);
    let get = list.array_index()?;
    drop(list);
    assert!(source.upgrade().is_some());
    let unchanged = array.set(&0.into(), 0)?.unwrap();
    assert_eq!(unchanged.as_slice().as_ptr(), storage);
    let updated = unchanged
        .write_bytes(&0.into(), &1u32.to_le_bytes())?
        .unwrap();
    assert_ne!(updated.as_slice().as_ptr(), storage);
    assert_eq!(updated.as_slice()[0], 1);
    let old = Runtime::default().call(get, vec![Value::int(0), Value::byte(7)])?;
    assert_eq!(old.machine_int()?, MachineInt::U8(0));
    assert!(source.upgrade().is_none());
    Ok(())
}

#[test]
fn short_byte_indices_release_the_backing_store_and_nested_lists_stay_elements() -> Result<()> {
    let bytes = Rc::new(vec![1, 2, 3, 4]);
    let backing = Rc::downgrade(&bytes);
    let tail = Value::byte_list(ByteArray::from(bytes).slice(&3.into(), &1.into()).unwrap());
    let get = tail.array_index()?;
    let nested = Value::list("", "", [tail].into_iter()).array_index()?;
    let mut vm = Runtime::default();
    let first = vec![Value::int(0), Value::unit()];
    assert_eq!(vm.call(nested, first.clone())?.raw_bytes()?, [4]);
    assert!(backing.upgrade().is_none());
    assert_eq!(vm.call(get, first)?.machine_int()?, MachineInt::U8(4));
    Ok(())
}

#[test]
fn scalar_tails_share_text_at_character_boundaries() {
    assert!(Value::unit().scalars().is_err());
    let input = Value::text(format!("字{}", "a".repeat(4 * 1024 * 1024)));
    let list = input.scalars().unwrap();
    let tail = list.required("rest").unwrap();
    drop(list);
    let Node::Scalars(text, start) = &*tail.0 else {
        panic!("the suffix must not materialize the remaining list");
    };
    assert!(Rc::ptr_eq(&input.0, &text.0));
    assert_eq!(*start, '字'.len_utf8());
    drop(input);
    assert_eq!(tail.required("value").unwrap().scalar_char().unwrap(), 'a');
    let empty = Value::text("🤖")
        .scalars()
        .unwrap()
        .required("rest")
        .unwrap();
    assert_eq!(empty.tag(), Some("builtin.List.Empty"));
    assert!(empty.field("value").is_none() && empty.field("rest").is_none());
}

#[test]
fn a_constructed_prefix_can_be_folded_and_rendered_with_a_scalar_tail() -> Result<()> {
    let tail = Value::text("跳A🤖").scalars()?.required("rest")?;
    assert_eq!(tail.tag(), Some("builtin.List.Item"));
    assert!(tail.field("length").is_none());
    let list = Value::record(
        "builtin.List.Item",
        "List[Scalar].Item",
        vec![("value", Value::scalar('\u{7}')), ("rest", tail)],
    );
    let ordinary = Value::list(
        "List[Scalar].Empty",
        "List[Scalar].Item",
        ['\u{7}', 'A', '🤖'].into_iter().map(Value::scalar),
    );
    assert_eq!(list.render()?, ordinary.render()?);
    assert_eq!(ordinary.from_scalars()?.as_str()?, "\u{7}A🤖");

    let append = Value::closure(
        |_, _, args| {
            Ok(super::Next::Done(Value::text(format!(
                "{}:{}",
                args[0].as_str()?,
                u32::from(args[1].scalar_char()?)
            ))))
        },
        vec![],
    );
    let result = Runtime::default().fold_left(&append, Value::text(""), list)?;
    assert_eq!(result.as_str()?, ":7:65:129302");
    Ok(())
}

#[test]
fn length_counts_linked_prefixes_and_compact_suffixes_without_expanding_them() -> Result<()> {
    let bytes = Value::bytes(vec![0, 1, 2, 3]).required("rest")?;
    let text = Value::text("a葉😀").scalars()?.required("rest")?;
    for (tail, len) in [(bytes, 3), (text, 2), (Value::bytes(vec![]), 0)] {
        let xs = Value::record(
            "builtin.List.Item",
            "",
            vec![("rest", tail), ("value", Value::unit())],
        );
        assert_eq!(xs.list_length()?, len + 1);
    }
    assert_eq!(
        Value::list("", "", [Value::int(42)].into_iter()).list_length()?,
        1
    );
    Ok(())
}

#[test]
fn projecting_a_dead_field_can_transfer_a_unique_array_but_never_mutates_an_alias() -> Result<()> {
    let bytes = ByteArray::from(vec![1, 2, 3, 4]);
    let address = bytes.as_slice().as_ptr();
    let mut state = Value::record(
        "State",
        "State",
        vec![
            ("data", Value::byte_array_val(bytes)),
            ("count", Value::int(42)),
        ],
    );
    let alias = state.clone();
    let shared = state.take_field("data").unwrap().into_byte_array()?;
    let updated = shared.set(&0.into(), 9)?.unwrap();
    assert_ne!(updated.as_slice().as_ptr(), address);
    assert_eq!(
        alias.required("data")?.byte_array()?.as_slice(),
        [1, 2, 3, 4]
    );
    drop(alias);
    assert!(state.take_field("missing").is_none());
    let unique = state.take_field("data").unwrap().into_byte_array()?;
    let updated = unique.write_bytes(&0.into(), &5u32.to_le_bytes())?.unwrap();
    assert_eq!(updated.as_slice().as_ptr(), address);
    assert_eq!(updated.as_slice(), [5, 0, 0, 0]);
    assert_eq!(state.required("count")?.integer()?, &42.into());
    Ok(())
}
