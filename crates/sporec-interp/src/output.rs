//! Render an entry result using its static type. Type arguments can be
//! erased at every call along the way. Do not evaluate an argument, a field
//! initializer or a request again to recover the type of a constructor.
use super::*;
use sporec_exec::constructor;
use sporec_typeck::core::is_index;

enum Part<'a> {
    Value(&'a Value, Option<T>),
    Text(&'a str),
}

impl Value {
    pub(super) fn display(&self, image: &Image, expected: Option<&T>) -> Result<String> {
        let mut out = String::new();
        let mut todo = vec![Part::Value(self, expected.cloned())];
        while let Some(part) = todo.pop() {
            let (value, hint) = match part {
                Part::Text(s) => {
                    out.push_str(s);
                    continue;
                }
                Part::Value(v, ty) => (v, ty),
            };
            match &**value {
                Data::Atom(t) => out.push_str(&t.to_string()),
                Data::Natural(n) => spore_rt::render_nat(&mut out, n)?,
                Data::Record(ty, fields) => {
                    let hint = hint.map(|t| image.whnf(&t));
                    if ty.is("#tuple") {
                        out.push('(');
                        todo.push(Part::Text(if fields.len() == 1 { ",)" } else { ")" }));
                        for (i, (_, v)) in fields.iter().enumerate().rev() {
                            let field = match hint.as_deref() {
                                Some(Sigma(ps)) => ps.get(i).map(|p| p.ty.clone()),
                                _ => None,
                            };
                            todo.push(Part::Value(v, field));
                            if i != 0 {
                                todo.push(Part::Text(", "));
                            }
                        }
                        continue;
                    }
                    let (name, sub) = constructor(image, ty, hint.as_ref());
                    out.push_str(&name);
                    out.push_str(" {");
                    let types = ty.head().and_then(|q| image.field_types.get(q));
                    let mut visible = fields.iter().rev().filter(|(k, _)| !is_index(k)).peekable();
                    todo.push(Part::Text(if visible.peek().is_some() {
                        " }"
                    } else {
                        "}"
                    }));
                    while let Some((k, v)) = visible.next() {
                        let field = types.and_then(|fs| fs.get(k)).map(|t| t.sub(&sub));
                        todo.push(Part::Value(v, field));
                        todo.push(Part::Text(": "));
                        todo.push(Part::Text(k));
                        todo.push(Part::Text(if visible.peek().is_some() {
                            ", "
                        } else {
                            " "
                        }));
                    }
                }
                Data::Bytes(bytes, first) => {
                    let list = native::byte_list(&bytes[*first..]);
                    out.push_str(&list.display(image, hint.as_ref())?);
                }
                Data::Reference(_) => out.push_str("<ref>"),
                Data::ByteArray(_) => out.push_str("<byte array>"),
                Data::Ticket { .. } => out.push_str("<ticket>"),
                Data::Handle(_) => out.push_str("<host handle>"),
                _ => out.push_str("<function>"),
            }
        }
        Ok(out)
    }
}
