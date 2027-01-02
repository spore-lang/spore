//! A local level abstraction may already have performed effects. Specialize
//! its labels and captured levels, not its initializer or a referenced cell.
use super::{Node, Value};
use num_bigint::BigUint;
use std::{borrow::Cow, collections::BTreeMap, fmt::Write, rc::Rc};

#[derive(Clone)]
pub struct Label {
    pub text: Cow<'static, str>,
    levels: Vec<Value>,
}

impl<T: Into<Cow<'static, str>>> From<T> for Label {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            levels: vec![],
        }
    }
}

impl Label {
    pub(super) fn literal(&self) -> Option<&'static str> {
        match self.text {
            Cow::Borrowed(text) if self.levels.is_empty() => Some(text),
            _ => None,
        }
    }

    pub fn new(text: &'static str, levels: Vec<Value>) -> Self {
        Self {
            text: text.into(),
            levels,
        }
    }
    pub(super) fn at_levels(&self, subst: &[(&str, Value)]) -> Self {
        Self {
            text: self.text.clone(),
            levels: self.levels.iter().map(|v| v.at_levels(subst)).collect(),
        }
    }
    pub(super) fn render(&self) -> Cow<'_, str> {
        if self.levels.is_empty() {
            Cow::Borrowed(&self.text)
        } else {
            Cow::Owned(super::display::fill(
                &self.text,
                &super::Hint::default(),
                self,
            ))
        }
    }
    pub fn level(&self, slot: usize) -> String {
        let h = self.levels[slot].height();
        if h.offsets.is_empty() {
            return h.floor.to_string();
        }
        // A cell can retain the open level of its allocation site.
        let mut parts = vec![];
        if h.offsets.values().all(|n| n < &h.floor) {
            parts.push(h.floor.to_string());
        }
        for (key, n) in &h.offsets {
            let mut name = key.rsplit('#').next().unwrap().to_string();
            if *n != BigUint::ZERO {
                write!(name, " + {n}").unwrap();
            }
            parts.push(name);
        }
        parts.join(" \\/ ")
    }
}

#[derive(Clone, Default)]
pub(super) struct Level {
    floor: BigUint,
    offsets: BTreeMap<&'static str, BigUint>,
}

impl Level {
    fn join(&mut self, value: &Self, by: &BigUint) {
        self.floor = std::mem::take(&mut self.floor).max(&value.floor + by);
        for (key, n) in &value.offsets {
            let offset = self.offsets.entry(key).or_default();
            *offset = std::mem::take(offset).max(n + by);
        }
    }
}

impl Value {
    pub fn parameter(key: &'static str) -> Self {
        Self(Rc::new(Node::Level(Level {
            floor: BigUint::ZERO,
            offsets: BTreeMap::from([(key, BigUint::ZERO)]),
        })))
    }
    pub fn level(floor: &str, offsets: &[(&Self, &str)]) -> Self {
        let mut level = Level {
            floor: floor.parse().unwrap(),
            ..Level::default()
        };
        for (value, offset) in offsets {
            level.join(value.height(), &offset.parse().unwrap());
        }
        Self(Rc::new(Node::Level(level)))
    }
    fn height(&self) -> &Level {
        let Node::Level(h) = &*self.0 else {
            unreachable!()
        };
        h
    }
    pub fn at_levels(&self, subst: &[(&str, Self)]) -> Self {
        let apply =
            |x: &Value| stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, || x.at_levels(subst));
        let node = match &*self.0 {
            Node::Level(h) if !h.offsets.is_empty() => {
                let mut level = Level {
                    floor: h.floor.clone(),
                    ..Level::default()
                };
                for (key, n) in &h.offsets {
                    if let Some((_, v)) = subst.iter().find(|(k, _)| k == key) {
                        level.join(v.height(), n);
                    } else {
                        let offset = level.offsets.entry(key).or_default();
                        *offset = n.max(offset).clone();
                    }
                }
                Node::Level(level)
            }
            Node::Type(label) => Node::Type(label.at_levels(subst)),
            Node::Closure(code, env) => Node::Closure(*code, env.iter().map(apply).collect()),
            Node::Compiled(id, env) => Node::Compiled(*id, env.iter().map(apply).collect()),
            Node::Record { tag, label, fields } => Node::Record {
                tag,
                label: label.at_levels(subst),
                fields: fields.iter().map(|(k, v)| (*k, apply(v))).collect(),
            },
            Node::Scc { group, index } => Node::Scc {
                group: super::scc::at_levels_group(group, subst, &mut BTreeMap::new()),
                index: *index,
            },
            _ => return self.clone(),
        };
        Self(Rc::new(node))
    }
}
