//! The leaves of a direct tuple are demanded in source order across arms.
use sporec_typeck::{
    Layout,
    core::{Form::*, T},
};
use std::collections::VecDeque;

pub fn direct(t: &T) -> Option<&[(String, T)]> {
    let value = match &**t {
        Argument {
            value,
            erased: false,
            ..
        } => value,
        _ => t,
    };
    match &**value {
        Record(tag, fields) if tag.is("#tuple") => Some(fields),
        _ => None,
    }
}

pub enum Shape {
    Leaf(usize),
    Product(Vec<Shape>),
}

impl Shape {
    pub fn collect(term: &T, inputs: &mut VecDeque<T>, layout: &Layout) -> Self {
        if let Some(fields) = direct(term) {
            let tag = T::named("#tuple");
            return Self::Product(
                fields
                    .iter()
                    .map(|(name, field)| {
                        if !layout.keeps(&tag, name)
                            && !matches!(&**field, Argument { execute: true, .. })
                        {
                            Self::collect(&Unit.into(), inputs, layout)
                        } else {
                            Self::collect(field, inputs, layout)
                        }
                    })
                    .collect(),
            );
        }
        let n = inputs.len();
        inputs.push_back(term.clone());
        Self::Leaf(n)
    }

    pub fn end(&self) -> usize {
        match self {
            Self::Leaf(i) => i + 1,
            Self::Product(parts) => parts.last().map_or(0, Self::end),
        }
    }
}
