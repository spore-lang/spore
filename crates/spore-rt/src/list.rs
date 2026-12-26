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
        Ok(Self::list(
            "List[Int].Empty",
            "List[Int].Item",
            self.as_str()?.chars().map(|c| Self::int(u32::from(c))),
        ))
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
