//! Display metadata is finite even when a recursive field changes its type
//! arguments. Instantiate a child view only along the actual returned value.
use crate::{Hint, Label};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
pub struct View {
    pub root: Template,
    pub rules: BTreeMap<usize, Vec<Rule>>,
}

#[derive(Serialize, Deserialize)]
pub struct Rule {
    pub tag: String,
    pub original: String,
    pub name: String,
    pub fields: Vec<(String, Template)>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Template {
    pub slot: Option<usize>,
    pub id: usize,
    pub text: String,
    pub args: Vec<Self>,
}

// Only compiler-generated placeholders contain NUL. Source literals are
// escaped by the core printer before they enter a template.
pub(super) fn fill(text: &str, parent: &Hint, label: &Label) -> String {
    let mut parts = text.split('\0');
    let mut result = parts.next().unwrap().to_owned();
    while let Some(key) = parts.next() {
        if let Some(level) = key.strip_prefix('L') {
            result.push_str(&label.level(level.parse().unwrap()));
        } else {
            result.push_str(&parent.args[key.parse::<usize>().unwrap()].text);
        }
        result.push_str(parts.next().unwrap());
    }
    result
}

impl Template {
    pub(super) fn instantiate(&self, parent: &Hint, label: &Label) -> Hint {
        if let Some(slot) = self.slot {
            return parent.args[slot].clone();
        }
        Hint {
            id: self.id,
            text: fill(&self.text, parent, label).into(),
            args: self
                .args
                .iter()
                .map(|a| a.instantiate(parent, label))
                .collect(),
        }
    }
}

impl View {
    pub(super) fn rule(&self, hint: &Hint, tag: &str, label: &Label) -> Option<&Rule> {
        self.rules
            .get(&hint.id)?
            .iter()
            .find(|r| r.tag == tag && r.original == label.text)
    }
}
