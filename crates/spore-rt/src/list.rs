use super::{Node, Result, Runtime, Value};
use std::rc::Rc;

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
        Self::record("builtin.Refined", "Refined", vec![("value", Self::int(n))])
    }
    pub fn raw_bytes(&self) -> Result<Vec<u8>> {
        let mut cursor = self.clone();
        let mut out = Vec::new();
        loop {
            if let Node::Bytes(bytes, i) = &*cursor.0 {
                out.extend_from_slice(&bytes[*i..]);
                return Ok(out);
            }
            match cursor.tag() {
                Some("builtin.List.Empty") => return Ok(out),
                Some("builtin.List.Item") => {
                    out.push(
                        u8::try_from(cursor.required("value")?.integer()?)
                            .map_err(|_| "not a byte")?,
                    );
                    cursor = cursor.required("rest")?;
                }
                _ => return Err("not a byte list".into()),
            }
        }
    }
    pub fn items(&self) -> Result<Vec<Self>> {
        let mut cursor = self.clone();
        let mut out = vec![];
        while cursor.tag() == Some("builtin.List.Item") {
            out.push(cursor.required("value")?);
            cursor = cursor.required("rest")?;
        }
        if cursor.tag() != Some("builtin.List.Empty") {
            return Err("not a list".into());
        }
        Ok(out)
    }
}

impl Runtime {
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
