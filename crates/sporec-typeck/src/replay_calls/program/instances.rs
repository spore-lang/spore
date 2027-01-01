//! Project each generic helper once. Its links (including recursive
//! ones) remain indexed by declaration and type arguments in Agda.
use super::super::source::{plain, small_universe};
use super::{Checker, fin, project, recursion, seq, types::Types};
use crate::core::{Definition, Form, Slot, T};
use sporec_parser::{Item, Term};
use std::collections::BTreeSet;
use std::fmt::Write;

#[derive(Clone)]
pub(super) struct Instance {
    pub(super) source: usize,
    pub(super) name: String,
    arguments: Vec<T>,
}

pub(super) fn index(instances: &[Instance], name: &str, args: &[T]) -> Option<usize> {
    instances
        .iter()
        .position(|i| i.name == name && i.arguments == args)
}

impl Instance {
    fn types(&self, schema: &Types) -> Option<String> {
        seq(self.arguments.iter().map(|a| schema.carrier(a)))
    }

    fn apply(&self, slots: &[Slot], args: &[T]) -> Option<Self> {
        let subst = recursion::specialize(slots, args)?;
        Some(Self {
            source: self.source,
            name: self.name.clone(),
            arguments: self.arguments.iter().map(|a| a.sub(&subst)).collect(),
        })
    }
}

// An abstract body refers to a link in its telescope. A concrete
// expression supplies the same two checks immediately.
pub(super) fn reference(
    schema: &Types,
    names: &[Instance],
    name: &str,
    args: &[T],
) -> Option<String> {
    let i = index(names, name, args)?;
    if schema.generic() {
        return Some(format!("(Targets.target ref{i})"));
    }
    if args.is_empty() {
        return Some(fin(i));
    }
    let use_site = &names[i];
    Some(format!(
        "(Targets.call-at {} {} (Targets.link {} refl refl))",
        fin(use_site.source),
        use_site.types(schema)?,
        fin(i)
    ))
}

struct Declaration<'a> {
    slots: &'a [Slot],
    uses: Vec<Instance>,
}

fn references(checker: &Checker, names: &[String], t: &T) -> Vec<Instance> {
    let mut uses = vec![];
    t.for_each(|node| {
        let (name, args) = match node {
            Form::Instantiate(head, args) => {
                let Form::Global(n, _) = &**head else { return };
                (n, args.clone())
            }
            Form::Global(n, _)
                if checker
                    .headers
                    .get(n)
                    .is_some_and(|h| h.generics.is_empty()) =>
            {
                (n, vec![])
            }
            _ => return,
        };
        if let Some(source) = names.iter().position(|q| q == name)
            && index(&uses, name, &args).is_none()
        {
            uses.push(Instance {
                source,
                name: name.clone(),
                arguments: args,
            });
        }
    });
    uses
}

struct Discovery<'a> {
    declarations: &'a [Declaration<'a>],
    schema: &'a Types,
    active: BTreeSet<usize>,
    instances: Vec<Instance>,
}

impl Discovery<'_> {
    fn enter(&mut self, f: Instance) -> Option<()> {
        if index(&self.instances, &f.name, &f.arguments).is_some() {
            return Some(());
        }
        // Back-edges must revisit a known instance. Never follow a
        // potentially infinite chain of ever larger type arguments.
        let i = f.source;
        self.active.insert(i).then_some(())?;
        let decl = &self.declarations[i];
        (decl.slots.len() == f.arguments.len()).then_some(())?;
        f.types(self.schema)?;
        let calls = decl
            .uses
            .iter()
            .map(|u| u.apply(decl.slots, &f.arguments))
            .collect::<Option<Vec<_>>>()?;
        self.instances.push(f);
        for call in calls {
            crate::descend(|| self.enter(call))?;
        }
        self.active.remove(&i);
        Some(())
    }
}

impl Declaration<'_> {
    fn template(
        &self,
        out: &mut String,
        id: usize,
        schema: &Types,
        item: &Item,
        owner: &str,
        def: &Definition,
    ) -> Option<()> {
        let (Form::Forall(xs, ty), Form::Lambda(ys, body)) = (&*def.ty, &*def.body) else {
            return None;
        };
        (def.levels.is_empty() && xs == self.slots && xs == ys && xs.len() == item.generics.len())
            .then_some(())?;
        let types = schema.bind(xs)?;
        write!(out, "  template{id} : ").ok()?;
        for (j, (p, x)) in item.generics.iter().zip(xs).enumerate() {
            let Term::Name(n, levels) = &plain(p)?.node else {
                return None;
            };
            (small_universe(n, levels)
                && x.ty == T::universe(0)
                && !x.erased
                && !x.upper
                && x.key.split_once('#')?.1 == p.name.node)
                .then_some(())?;
            write!(out, "(param{j} : Ty) → ").ok()?;
        }
        for u in &self.uses {
            write!(
                out,
                "Targets.Link {} {} → ",
                fin(u.source),
                u.types(&types)?
            )
            .ok()?;
        }
        let args = seq((0..xs.len()).map(|j| Some(format!("param{j}"))))?;
        let key = format!("{} {args}", fin(id));
        writeln!(out, "Targets.Body {key}").ok()?;
        write!(out, "  template{id}").ok()?;
        for j in 0..xs.len() {
            write!(out, " param{j}").ok()?;
        }
        for j in 0..self.uses.len() {
            write!(out, " ref{j}").ok()?;
        }
        let plain = Definition {
            ty: ty.clone(),
            body: body.clone(),
            levels: vec![],
        };
        let code = project::definition(&types, &self.uses, item, owner, &plain)?;
        writeln!(out, " = Targets.source {key} {code}").ok()
    }

    fn instantiate(&self, schema: &Types, group: &[Instance], f: &Instance) -> Option<String> {
        let mut code = format!("(template{}", f.source);
        for a in &f.arguments {
            write!(code, " {}", schema.carrier(a)?).ok()?;
        }
        for u in &self.uses {
            let target = u.apply(self.slots, &f.arguments)?;
            let j = index(group, &target.name, &target.arguments)?;
            write!(code, " (Targets.link {} refl refl)", fin(j)).ok()?;
        }
        code.push(')');
        Some(code)
    }
}

pub(super) fn emit<'a>(
    out: &mut String,
    checker: &Checker,
    names: &[String],
    items: &[&Item],
    schema: &Types,
    roots: impl IntoIterator<Item = &'a T>,
) -> Option<Vec<Instance>> {
    let mut declarations = vec![];
    let definitions = &checker.report.image.definitions;
    for (q, item) in names.iter().zip(items) {
        let decl = checker.world.defs.get(q)?;
        (decl.item.open == item.open && decl.item.name == item.name).then_some(())?;
        let slots = &checker.headers.get(q)?.generics;
        (slots.len() == item.generics.len()).then_some(())?;
        declarations.push(Declaration {
            slots,
            uses: references(checker, names, &definitions.get(q)?.body),
        });
    }
    let mut seen = Discovery {
        declarations: &declarations,
        schema,
        active: BTreeSet::new(),
        instances: vec![],
    };
    for (i, decl) in declarations.iter().enumerate() {
        if decl.slots.is_empty() {
            seen.enter(Instance {
                source: i,
                name: names[i].clone(),
                arguments: vec![],
            })?;
        }
    }
    for t in roots {
        for u in references(checker, names, t) {
            seen.enter(u)?;
        }
    }

    // Preserve declaration slots for the closure certificates. Never
    // guess a specialization for an unused generic declaration.
    let mut present = BTreeSet::new();
    let (mut group, others): (Vec<_>, Vec<_>) = seen
        .instances
        .into_iter()
        .partition(|f| present.insert(f.source));
    (group.len() == names.len()).then_some(())?;
    group.sort_by_key(|f| f.source);
    group.extend(others);

    let n = group.len();
    writeln!(out, "\nprivate module Example where\n  open Program {n}\n").ok()?;
    let generic = declarations.iter().any(|d| !d.slots.is_empty());
    if generic {
        writeln!(out, "  instanceOf : Fin {n} → Fin {}", names.len()).ok()?;
        for (i, f) in group.iter().enumerate() {
            writeln!(out, "  instanceOf {} = {}", fin(i), fin(f.source)).ok()?;
        }
        writeln!(out, "  typeArguments : Fin {n} → List Ty").ok()?;
        for (i, f) in group.iter().enumerate() {
            writeln!(out, "  typeArguments {} = {}", fin(i), f.types(schema)?).ok()?;
        }
        writeln!(out, "  module Targets = Instances instanceOf typeArguments").ok()?;
        for (i, decl) in declarations.iter().enumerate() {
            if !decl.slots.is_empty() {
                let name = &names[i];
                decl.template(
                    out,
                    i,
                    schema,
                    items[i],
                    crate::world::outer(name),
                    definitions.get(name)?,
                )?;
            }
        }
    }
    let section = if generic {
        writeln!(
            out,
            "  instances : ∀ i → Targets.Body (instanceOf i) (typeArguments i)"
        )
        .ok()?;
        "instances"
    } else {
        writeln!(out, "  bodies : Program").ok()?;
        "bodies"
    };
    if group.is_empty() {
        out.push_str("  bodies ()\n");
    }
    for (i, f) in group.iter().enumerate() {
        let body = if f.arguments.is_empty() {
            let code = project::definition(
                schema,
                &group,
                items[f.source],
                crate::world::outer(&f.name),
                definitions.get(&f.name)?,
            )?;
            if generic {
                format!("Targets.source {} [] {code}", fin(f.source))
            } else {
                code
            }
        } else {
            declarations[f.source].instantiate(schema, &group, f)?
        };
        writeln!(out, "  {section} {} = {body}", fin(i)).ok()?;
    }
    if generic {
        out.push_str("  bodies = Targets.install instances\n");
    }
    Some(group)
}
