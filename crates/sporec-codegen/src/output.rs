//! Render an entry result using its static type. Type arguments can be
//! erased at every call along the way. Do not evaluate an argument, a field
//! initializer or a request again to recover the type of a constructor.
use super::*;
use sporec_typeck::core::{bind, is_index};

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
                Data::Natural(n) => {
                    let count = usize::try_from(n)
                        .map_err(|_| "natural number too large to print in unary")?;
                    out.try_reserve(
                        count
                            .checked_mul(25)
                            .ok_or("natural number too large to print in unary")?,
                    )
                    .map_err(|_| "insufficient space for unary natural")?;
                    for _ in 0..count {
                        out.push_str("Nat.Succ { previous: ");
                    }
                    out.push_str("Nat.Zero {}");
                    for _ in 0..count {
                        out.push_str(" }");
                    }
                }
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
                Data::Ticket { .. } => out.push_str("<ticket>"),
                Data::Handle(_) => out.push_str("<host handle>"),
                _ => out.push_str("<function>"),
            }
        }
        Ok(out)
    }
}

pub(super) fn constructor(image: &Image, tag: &T, hint: Option<&T>) -> (String, Subst) {
    let Nominal(q, _) = &**tag else {
        return (tag.to_string(), Subst::new());
    };
    let mut args = image.constructor_arguments(tag, hint);
    // Logical indices may have no runtime slot. Do not print a
    // callee's open binder (or a synthetic pattern variable) as a
    // closed entry result. Substitution keeps locally bound names.
    let mut unknown = Subst::new();
    for arg in &args {
        collect_indices(arg, &mut unknown);
    }
    for arg in &mut args {
        *arg = arg.sub(&unknown);
    }
    let sub = image
        .types
        .get(q)
        .map_or_else(Subst::new, |ps| bind(ps, &args));
    let name = if let Some(owner) = image.case_families.get(q)
        && let Some((_, branch)) = q.rsplit_once('.')
    {
        let count = image.types[owner].len().min(args.len());
        let own = args.split_off(count);
        let family = T::from(Nominal(owner.clone(), args));
        let case = T::from(Nominal(branch.into(), own));
        format!("{family}.{case}")
    } else {
        T::from(Nominal(q.clone(), args)).to_string()
    };
    (name, sub)
}

fn collect_indices(t: &T, names: &mut Subst) {
    if let Local(k) = &**t {
        names.insert(k.clone(), T::local("_"));
    }
    t.map(&mut |v| {
        collect_indices(v, names);
        v.clone()
    });
}
