use super::buffer::ByteList;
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
        let mut xs = self.clone();
        while xs.tag() == Some("builtin.List.Item") {
            items.push(xs.required("value")?);
            xs = xs.required("rest")?;
        }
        if xs.tag() != Some("builtin.List.Empty") {
            return Err("not a list".into());
        }
        Ok(Self::index(items))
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
    pub(super) fn scalar(c: char) -> Self {
        // Common delimiters and keywords can share immutable integers.
        thread_local! {
            static ASCII: [OnceCell<Value>; 128] = const { [const { OnceCell::new() }; 128] };
        }
        if c.is_ascii() {
            ASCII.with(|values| {
                values[c as usize]
                    .get_or_init(|| Self::int(u32::from(c)))
                    .clone()
            })
        } else {
            Self::int(u32::from(c))
        }
    }
    pub fn bytes(bytes: Vec<u8>) -> Self {
        Self(Rc::new(Node::Bytes(bytes.into(), 0)))
    }
    pub(super) fn byte(n: u8) -> Self {
        // Host bytes are immutable refinements. Share the record and its
        // arbitrary-precision integer across projections on the same thread.
        thread_local! {
            static BYTES: [OnceCell<Value>; 256] = const { [const { OnceCell::new() }; 256] };
        }
        BYTES.with(|bytes| {
            bytes[usize::from(n)]
                .get_or_init(|| {
                    Self::record("builtin.Refined", "Refined", vec![("value", Self::int(n))])
                })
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
                Node::Bytes(bytes, start) => return Ok(count + (bytes.len() - start)),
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
    pub fn raw_bytes(&self) -> Result<Vec<u8>> {
        self.collect_bytes(usize::MAX)?
            .ok_or_else(|| "cannot allocate byte list".into())
    }
}

impl ByteList for Value {
    fn compact(&self) -> Option<&[u8]> {
        match &*self.0 {
            Node::Bytes(bytes, start) => Some(&bytes[*start..]),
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
            let byte = u8::try_from(value.integer()?).map_err(|_| "not a byte")?;
            return Ok(Some((byte, tail.clone())));
        }
        match self.tag() {
            Some("builtin.List.Empty") => Ok(None),
            Some("builtin.List.Item") => {
                let byte =
                    u8::try_from(self.required("value")?.integer()?).map_err(|_| "not a byte")?;
                Ok(Some((byte, self.required("rest")?)))
            }
            _ => Err("not a byte list".into()),
        }
    }
}

impl Runtime {
    pub(super) fn fold_left(
        &mut self,
        step: &Value,
        mut acc: Value,
        mut list: Value,
    ) -> Result<Value> {
        loop {
            // A constructed prefix can end in a compact host buffer. Unlike
            // induction, the step cannot observe the individual list tails.
            if let Node::Scalars(source, start) = &*list.0 {
                for c in source.as_str()?[*start..].chars() {
                    acc = self.call(step.clone(), vec![acc, Value::scalar(c)])?;
                }
                return Ok(acc);
            }
            if let Node::Bytes(bytes, start) = &*list.0 {
                for &byte in &bytes[*start..] {
                    acc = self.call(step.clone(), vec![acc, Value::byte(byte)])?;
                }
                return Ok(acc);
            }
            match list.tag() {
                Some("builtin.List.Empty") => return Ok(acc),
                Some("builtin.List.Item") => {
                    acc = self.call(step.clone(), vec![acc, list.required("value")?])?;
                    list = list.required("rest")?;
                }
                _ => return Err("not a list".into()),
            }
        }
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
    assert_eq!(
        tail.required("value").unwrap().integer().unwrap(),
        &97.into()
    );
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
        "List[Int].Item",
        vec![("value", Value::int(7)), ("rest", tail)],
    );
    let ordinary = Value::list(
        "List[Int].Empty",
        "List[Int].Item",
        [7, 65, 0x1f916].into_iter().map(Value::int),
    );
    assert_eq!(list.render()?, ordinary.render()?);

    let append = Value::closure(
        |_, _, args| {
            Ok(super::Next::Done(Value::text(format!(
                "{}:{}",
                args[0].as_str()?,
                args[1].integer()?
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
