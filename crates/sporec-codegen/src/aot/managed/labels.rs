//! Compile a display rule per result type head, not per instantiation. A
//! recursive field can change the arguments at every step (Nest[List[A]]).
use super::{BTreeMap, BTreeSet, Image, Lower, Scope, T, constructor};
use sporec_typeck::core::{
    Form::{Nominal, Sigma, Universe},
    Height,
};
use std::fmt::Write;

#[derive(Default)]
struct Rules {
    ids: BTreeMap<T, usize>,
    pending: Vec<T>,
}

// Only these synthetic names contain NUL: identifiers cannot, and the core
// printer escapes string literals. Quote every literal before emitting Rust.
fn label(name: &str) -> String {
    if !name.contains('\0') {
        return format!("{name:?}.into()");
    }
    let mut parts = String::new();
    for (i, part) in name.split('\0').enumerate() {
        if i % 2 == 0 {
            write!(parts, "{part:?},").unwrap();
        } else if let Some(index) = part.strip_prefix('L') {
            let slot: usize = index.parse().unwrap();
            write!(parts, "&label.level({slot}),").unwrap();
        } else {
            let slot: usize = part.parse().unwrap();
            write!(parts, "&*h.args[{slot}].text,").unwrap();
        }
    }
    format!("[{parts}].concat().into()")
}

pub(super) fn level(h: &Height, scope: &Scope) -> String {
    let mut offsets = String::new();
    for (key, n) in &h.1 {
        let reg = scope[key];
        write!(offsets, "(&v{reg},\"{n}\"),").unwrap();
    }
    format!("V::level(\"{}\",&[{offsets}])", h.0)
}

// Mark level slots separately: a constructor can also contain erased type
// parameters, which are filled by the result view rather than by the callee.
pub(super) fn specialize(t: &T, scope: &Scope) -> (T, Vec<String>) {
    fn slots(t: &T, scope: &Scope, values: &mut Vec<String>) -> T {
        if let Universe(h) = &**t
            && !h.1.is_empty()
        {
            let key = format!("\0L{}\0", values.len());
            values.push(level(h, scope));
            return Universe(Height::variable(&key)).into();
        }
        t.map(&mut |x| slots(x, scope, values))
    }
    let mut values = vec![];
    (slots(t, scope, &mut values), values)
}

pub(super) fn name(text: &str, levels: &[String]) -> String {
    if levels.is_empty() {
        return format!("{text:?}");
    }
    let show = label(text);
    format!(
        "spore_rt::Label::new({text:?},vec![{}],|label| {show})",
        levels.join(",")
    )
}

impl Rules {
    fn hint(&mut self, image: &Image, ty: &T) -> String {
        let mut args = vec![];
        let head = match &*image.whnf(ty) {
            Nominal(q, _) if q.starts_with('\0') => {
                let slot: usize = q.trim_matches('\0').parse().unwrap();
                return format!("h.args[{slot}].clone()");
            }
            Nominal(q, xs) => {
                let mut slots = vec![];
                for x in xs {
                    if !x.is("#levels") {
                        slots.push(T::named(&format!("\0{}\0", args.len())));
                        args.push(self.hint(image, x));
                    }
                }
                Some(T::from(Nominal(q.clone(), slots)))
            }
            Sigma(ps) => {
                args.extend(ps.iter().map(|p| self.hint(image, &p.ty)));
                None
            }
            _ => None,
        };
        let id = head.map_or(0, |head| {
            let next = self.ids.len() + 1;
            *self.ids.entry(head.clone()).or_insert_with(|| {
                self.pending.push(head);
                next
            })
        });
        let text = label(&ty.to_string());
        let args = args.join(",");
        format!("spore_rt::Hint{{id:{id},text:{text},args:[{args}].into()}}")
    }
}

pub(super) fn compile(lower: &Lower<'_>, result: &T) -> String {
    let image = lower.image;
    let mut rules = Rules::default();
    let root = rules.hint(image, result);
    let mut out = format!("{root}, |h,tag,label| match (h.id,tag,label.text.as_ref()) {{\n");
    while let Some(hint) = rules.pending.pop() {
        let id = rules.ids[&hint];
        let mut emitted = BTreeSet::new();
        for tag in &lower.records {
            let Some(q) = tag.head() else { continue };
            if !hint.is(q) && !image.case_families.get(q).is_some_and(|p| hint.is(p)) {
                continue;
            }
            let original = constructor(image, tag, None).0;
            if !emitted.insert((q, original.clone())) {
                continue;
            }
            let (name, sub) = constructor(image, tag, Some(&hint));
            let fields: String = image
                .field_types
                .get(q)
                .into_iter()
                .flatten()
                .filter(|(key, _)| lower.layout.keeps(tag, key))
                .map(|(key, ty)| {
                    let child = rules.hint(image, &ty.sub(&sub));
                    format!("({key:?},{child}),")
                })
                .collect();
            let name = label(&name);
            writeln!(
                out,
                "({id},{q:?},{original:?}) => Some(({name},vec![{fields}])),"
            )
            .unwrap();
        }
    }
    out.push_str("_ => None }");
    out
}
