//! Render an entry result using its static type. Type arguments can be
//! erased at every call along the way. Do not evaluate an argument, a field
//! initializer or a request again to recover the type of a constructor.
use super::*;
use sporec_exec::constructor;
use sporec_typeck::core::is_index;
use std::{borrow::Cow, collections::BTreeSet};

enum Part {
    Value(Value, Option<T>),
    Text(Cow<'static, str>),
    Leave((usize, usize)),
}

impl Value {
    pub(super) fn display(&self, image: &Image, expected: Option<&T>) -> Result<String> {
        let mut out = String::new();
        let mut todo = vec![Part::Value(self.clone(), expected.cloned())];
        let mut active: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
        while let Some(part) = todo.pop() {
            let (value, hint) = match part {
                Part::Text(s) => {
                    out.push_str(&s);
                    continue;
                }
                Part::Leave(key) => {
                    active.remove(&key);
                    continue;
                }
                Part::Value(v, ty) => (v, ty),
            };
            match &*value {
                Data::Atom(t) => out.push_str(&t.to_string()),
                Data::Natural(n) => spore_rt::render_nat(&mut out, n)?,
                Data::Record(ty, fields) => {
                    let hint = hint.map(|t| image.whnf(&t));
                    if ty.is("#tuple") {
                        out.push('(');
                        todo.push(Part::Text(
                            if fields.len() == 1 { ",)" } else { ")" }.into(),
                        ));
                        for (i, (_, v)) in fields.iter().enumerate().rev() {
                            let field = match hint.as_deref() {
                                Some(Sigma(ps)) => ps.get(i).map(|p| p.ty.clone()),
                                _ => None,
                            };
                            todo.push(Part::Value(v.clone(), field));
                            if i != 0 {
                                todo.push(Part::Text(", ".into()));
                            }
                        }
                        continue;
                    }
                    let (name, sub) = constructor(image, ty, hint.as_ref());
                    out.push_str(&name);
                    out.push_str(" {");
                    let types = ty.head().and_then(|q| image.field_types.get(q));
                    let mut visible = fields.iter().rev().filter(|(k, _)| !is_index(k)).peekable();
                    todo.push(Part::Text(
                        if visible.peek().is_some() { " }" } else { "}" }.into(),
                    ));
                    while let Some((k, v)) = visible.next() {
                        let field = types.and_then(|fs| fs.get(k)).map(|t| t.sub(&sub));
                        todo.push(Part::Value(v.clone(), field));
                        todo.push(Part::Text(": ".into()));
                        todo.push(Part::Text(k.clone().into()));
                        todo.push(Part::Text(
                            if visible.peek().is_some() { ", " } else { " " }.into(),
                        ));
                    }
                }
                Data::SccNode { group, index } => match &group.members[*index] {
                    scc::SccMember::Record(ty, fields) => {
                        let key = (Rc::as_ptr(group) as usize, *index);
                        if active.contains(&key) {
                            out.push_str("<cycle>");
                            continue;
                        }
                        if seen.contains(&key) {
                            out.push_str("<shared>");
                            continue;
                        }
                        active.insert(key);
                        seen.insert(key);
                        todo.push(Part::Leave(key));
                        let hint = hint.map(|t| image.whnf(&t));
                        if ty.is("#tuple") {
                            out.push('(');
                            todo.push(Part::Text(
                                if fields.len() == 1 { ",)" } else { ")" }.into(),
                            ));
                            for (i, (_, edge)) in fields.iter().enumerate().rev() {
                                let field = match hint.as_deref() {
                                    Some(Sigma(ps)) => ps.get(i).map(|p| p.ty.clone()),
                                    _ => None,
                                };
                                todo.push(Part::Value(edge.to_value(group), field));
                                if i != 0 {
                                    todo.push(Part::Text(", ".into()));
                                }
                            }
                            continue;
                        }
                        let (name, sub) = constructor(image, ty, hint.as_ref());
                        out.push_str(&name);
                        out.push_str(" {");
                        let types = ty.head().and_then(|q| image.field_types.get(q));
                        let mut visible =
                            fields.iter().rev().filter(|(k, _)| !is_index(k)).peekable();
                        todo.push(Part::Text(
                            if visible.peek().is_some() { " }" } else { "}" }.into(),
                        ));
                        while let Some((k, edge)) = visible.next() {
                            let field = types.and_then(|fs| fs.get(k)).map(|t| t.sub(&sub));
                            todo.push(Part::Value(edge.to_value(group), field));
                            todo.push(Part::Text(": ".into()));
                            todo.push(Part::Text(k.clone().into()));
                            todo.push(Part::Text(
                                if visible.peek().is_some() { ", " } else { " " }.into(),
                            ));
                        }
                    }
                    scc::SccMember::Ticket { .. } => out.push_str("<ticket>"),
                    scc::SccMember::Closure(..)
                    | scc::SccMember::ArrayIndex { .. }
                    | scc::SccMember::Mapper { .. }
                    | scc::SccMember::Line(..)
                    | scc::SccMember::Induction { .. } => out.push_str("<function>"),
                },
                Data::Bytes(bytes, first) => {
                    let list = native::byte_list(&bytes[*first..]);
                    out.push_str(&list.display(image, hint.as_ref())?);
                }
                Data::Reference(_) => out.push_str("<ref>"),
                Data::Buffer(_) => out.push_str("<byte buffer>"),
                Data::Ticket { .. } => out.push_str("<ticket>"),
                Data::Handle(_) => out.push_str("<host handle>"),
                Data::RecSlot(..) => out.push_str("<rec-slot>"),
                _ => out.push_str("<function>"),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interp_scc_ring_reclaims_deterministically_on_external_drop() -> Result<()> {
        let slot_a: Value = Data::RecSlot(1, 0).into();
        let slot_b: Value = Data::RecSlot(1, 1).into();
        let ty = T::named("Node");
        let probe: Value = Data::Record(T::named("Tag"), vec![]).into();
        let weak_probe = Rc::downgrade(&probe.0);
        let a: Value = Data::Record(
            ty.clone(),
            vec![
                ("value".into(), Data::Atom(Integer(1.into()).into()).into()),
                ("probe".into(), probe),
                ("next".into(), slot_b),
            ],
        )
        .into();
        let b: Value = Data::Record(
            ty,
            vec![
                ("value".into(), Data::Atom(Integer(2.into()).into()).into()),
                ("next".into(), slot_a),
            ],
        )
        .into();
        let sealed = scc::seal(1, &[Some(a), Some(b)])?;
        let root = sealed[0].clone();
        drop(sealed);
        assert!(weak_probe.upgrade().is_some());
        let rendered = root.display(&Image::default(), None)?;
        assert_eq!(
            rendered,
            "Node { value: 1, probe: Tag {}, next: Node { value: 2, next: <cycle> } }"
        );
        drop(root);
        assert!(weak_probe.upgrade().is_none());
        Ok(())
    }
}
