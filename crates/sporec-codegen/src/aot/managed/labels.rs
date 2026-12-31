//! Compile one display rule per type head, not per instantiation.
use super::{Api, BTreeMap, BTreeSet, Function, Image, Lower, Scope, T, constructor};
use num_bigint::BigUint;
use spore_rt::display::{Rule, Template, View};
use sporec_typeck::core::{
    Form::{Nominal, Sigma, Universe},
    Height,
};

pub(super) enum Origin {
    Source,
    Runtime,
}

impl Lower<'_> {
    // Records constructed inside the runtime have no source Record node.
    // Include their tags so inferred display types can supply aliases, too.
    pub(super) fn primitive_records(&mut self, name: &str) {
        let opt_inner = match name {
            "builtin.ByteBuffer.new" => T::builtin("ByteBuffer"),
            "builtin.ByteBuffer.snapshot" => {
                let byte = T::global("builtin.Byte");
                for tag in ["builtin.List.Empty", "builtin.List.Item"] {
                    self.records.insert(
                        Nominal(tag.into(), vec![byte.clone()]).into(),
                        Origin::Runtime,
                    );
                }
                Nominal("builtin.List".into(), vec![byte]).into()
            }
            "builtin.ByteBuffer.read_u8" => T::global("builtin.Byte"),
            "builtin.ByteBuffer.read_u16_le" | "builtin.ByteBuffer.read_u16_be" => {
                T::named("numeric.U16")
            }
            "builtin.ByteBuffer.read_u32_le" | "builtin.ByteBuffer.read_u32_be" => {
                T::named("numeric.U32")
            }
            "builtin.ByteBuffer.read_u64_le" | "builtin.ByteBuffer.read_u64_be" => {
                T::named("numeric.U64")
            }
            "builtin.ByteBuffer.read_f32_le" | "builtin.ByteBuffer.read_f32_be" => {
                T::named("numeric.F32")
            }
            "builtin.ByteBuffer.read_f64_le" | "builtin.ByteBuffer.read_f64_be" => {
                T::named("numeric.F64")
            }
            "builtin.Scalar.try_from_int" | "builtin.Scalar.try_from_u32" => T::builtin("Scalar"),
            "numeric.F32.to_rat" | "numeric.F64.to_rat" => T::builtin("Rat"),
            "numeric.F32.to_int_trunc" | "numeric.F64.to_int_trunc" => T::builtin("Int"),
            "builtin.Str.scalars" => {
                let scalar = T::builtin("Scalar");
                for tag in ["builtin.List.Empty", "builtin.List.Item"] {
                    self.records.insert(
                        Nominal(tag.into(), vec![scalar.clone()]).into(),
                        Origin::Runtime,
                    );
                }
                return;
            }
            _ => {
                if let Some((ty_name, method)) = name.rsplit_once('.')
                    && sporec_typeck::numeric::Width::from_type_name(ty_name).is_some()
                {
                    if matches!(method, "to_le_bytes" | "to_be_bytes") {
                        let byte = T::named("numeric.U8");
                        for tag in ["builtin.List.Empty", "builtin.List.Item"] {
                            self.records.insert(
                                Nominal(tag.into(), vec![byte.clone()]).into(),
                                Origin::Runtime,
                            );
                        }
                        return;
                    }
                    if matches!(
                        method,
                        "try_from_int"
                            | "add_checked"
                            | "subtract_checked"
                            | "multiply_checked"
                            | "negate_checked"
                            | "divide_checked"
                            | "from_le_bytes"
                            | "from_be_bytes"
                    ) {
                        T::named(ty_name)
                    } else {
                        return;
                    }
                } else {
                    return;
                }
            }
        };
        for tag in ["builtin.Option.None", "builtin.Option.Some"] {
            self.records.insert(
                Nominal(tag.into(), vec![opt_inner.clone()]).into(),
                Origin::Runtime,
            );
        }
    }

    pub(super) fn level(&mut self, h: &Height, scope: &Scope, out: &mut Function) -> u32 {
        // A bare parameter already holds the caller's level, which can
        // itself be a shift or a join.
        if h.0 == BigUint::ZERO
            && h.1.len() == 1
            && let Some((key, offset)) = h.1.first_key_value()
            && *offset == BigUint::ZERO
        {
            return scope[key];
        }
        let mut offsets = vec![];
        for (key, n) in &h.1 {
            offsets.push(self.string(&n.to_string()));
            out.inputs(&[scope[key]]);
        }
        let reg = out.slot();
        out.call(
            Api::Level,
            reg,
            self.string(&h.0.to_string()),
            self.keys(offsets),
        );
        reg
    }

    // A level slot is distinct from an erased type argument. Local level
    // instantiation specializes already computed values, not their initializers.
    pub(super) fn specialize(&mut self, t: &T, scope: &Scope, out: &mut Function) -> (T, Vec<u32>) {
        fn slots(
            lower: &mut Lower<'_>,
            t: &T,
            scope: &Scope,
            out: &mut Function,
            values: &mut Vec<u32>,
        ) -> T {
            if let Universe(h) = &**t
                && !h.1.is_empty()
            {
                let key = format!("\0L{}\0", values.len());
                values.push(lower.level(h, scope, out));
                return Universe(Height::variable(&key)).into();
            }
            t.map(&mut |x| slots(lower, x, scope, out, values))
        }
        let mut values = vec![];
        (slots(self, t, scope, out, &mut values), values)
    }
}

#[derive(Default)]
struct Rules {
    ids: BTreeMap<T, usize>,
    pending: Vec<T>,
}

impl Rules {
    fn hint(&mut self, image: &Image, ty: &T) -> Template {
        let mut args = vec![];
        let head = match &*image.whnf(ty) {
            Nominal(q, _) if q.starts_with('\0') => {
                let slot = q.trim_matches('\0').parse().unwrap();
                return Template {
                    slot: Some(slot),
                    ..Template::default()
                };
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
        Template {
            id,
            args,
            text: ty.to_string(),
            slot: None,
        }
    }
}

pub(super) fn compile(lower: &Lower<'_>, result: &T) -> View {
    let image = lower.image;
    let mut rules = Rules::default();
    let mut view = View {
        root: rules.hint(image, result),
        ..View::default()
    };
    while let Some(hint) = rules.pending.pop() {
        let id = rules.ids[&hint];
        let mut emitted = BTreeSet::new();
        for (tag, origin) in &lower.records {
            let Some(q) = tag.head() else { continue };
            if !hint.is(q) && !image.case_families.get(q).is_some_and(|p| hint.is(p)) {
                continue;
            }
            let original = constructor(image, tag, None).0;
            if !emitted.insert((q, original.clone())) {
                continue;
            }
            let (name, sub) = constructor(image, tag, Some(&hint));
            let fields = image
                .field_types
                .get(q)
                .into_iter()
                .flatten()
                .filter(|(key, _)| {
                    matches!(origin, Origin::Runtime) || lower.layout.keeps(tag, key)
                })
                .map(|(key, ty)| (key.clone(), rules.hint(image, &ty.sub(&sub))))
                .collect();
            view.rules.entry(id).or_default().push(Rule {
                tag: q.into(),
                original,
                name,
                fields,
            });
        }
    }
    view
}
