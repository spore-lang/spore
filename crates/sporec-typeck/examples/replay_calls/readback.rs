//! Independent readback of the checked tree. The local identities here
//! are fresh keys from the image, never the spellings in the source.
use super::{Site, builtin, key, seq};
use sporec_parser::{Item, Kind, Module};
use sporec_typeck::{
    Report,
    core::{Face, Form, Image, Slot, Subst, T},
};

fn position(vars: &[String], k: &str) -> Option<usize> {
    vars.iter().position(|v| v == k)
}

fn clause(vars: &[String], f: &Face, out: &mut Vec<(usize, bool)>) -> Option<()> {
    match f {
        Face::End(k, b) => out.push((position(vars, k)?, *b)),
        Face::And(l, r) => {
            clause(vars, l, out)?;
            clause(vars, r, out)?;
        }
        Face::One => (),
        _ => return None,
    }
    Some(())
}

struct Context<'a> {
    module: &'a Module,
    image: &'a Image,
    slots: &'a [Slot],
}

impl Context<'_> {
    fn code(&self, t: &T) -> Option<String> {
        match &**t {
            Form::Local(k) => {
                let i = self.slots.iter().position(|s| s.key == *k)?;
                Some(format!("(local {i})"))
            }
            Form::Nominal(n, args) => {
                let name = builtin(n.strip_prefix("builtin.")?)?;
                args.iter().try_fold(name.to_string(), |f, x| {
                    Some(format!("({f} ∙ {})", self.code(x)?))
                })
            }
            Form::Universe(h) if h.small() => Some("type".into()),
            _ => None,
        }
    }

    // Read a single head reduction from the production normalizer.
    // In particular the element type is recovered from the constructor,
    // never from the declared result or the expected type.
    fn value(&self, t: &T) -> Option<String> {
        let reduced = self.image.whnf(t);
        match &*reduced {
            Form::Record(tag, fields) if fields.is_empty() && tag.is("builtin.List.Empty") => {
                let [a] = tag.args() else { return None };
                Some(format!("(hit (nil {}))", self.code(a)?))
            }
            _ => Some(format!("(hit (named {}))", self.code(&reduced)?)),
        }
    }

    fn call(&self, t: &T) -> Option<String> {
        let Form::Call(head, actuals) = &**t else {
            return None;
        };
        let Form::Instantiate(target, inputs) = &**head else {
            return None;
        };
        let Form::Global(name, levels) = &**target else {
            return None;
        };
        if !levels
            .iter()
            .all(|u| matches!(&**u, Form::Universe(h) if h.small()))
        {
            return None;
        }
        let pos = key(self.module, name.strip_prefix("#root.")?)?;
        let implicit = seq(inputs.iter().map(|t| self.code(t)))?;
        let args = seq(actuals.iter().map(|t| self.code(t)))?;
        // A wall carries the call but no separate result annotation.
        // Specialize the checked signature with the actual core keys.
        let def = self.image.definitions.get(name)?;
        if def.levels.len() != levels.len() {
            return None;
        }
        let mut sub: Subst = def
            .levels
            .iter()
            .cloned()
            .zip(levels.iter().cloned())
            .collect();
        let Form::Forall(gs, body) = &*def.ty else {
            return None;
        };
        let Form::Pi(xs, effect, ret) = &**body else {
            return None;
        };
        if !effect.is_pure() || gs.len() != inputs.len() || xs.len() != actuals.len() {
            return None;
        }
        let domains = seq(gs
            .iter()
            .chain(xs)
            .zip(inputs.iter().chain(actuals))
            .map(|(p, v)| {
                if p.upper || p.erased || p.key == "_" {
                    return None;
                }
                let ty = self.code(&p.ty.sub(&sub))?;
                sub.insert(p.key.clone(), v.clone());
                Some(ty)
            }))?;
        let result = self.code(&ret.sub(&sub))?;
        let normal = self.value(t)?;
        Some(format!(
            "(invoke {pos} {implicit} {args} {domains} {result} {normal})"
        ))
    }

    fn assertion(&self, term: &T, result: &T) -> Option<String> {
        let Form::Call(head, args) = &**term else {
            return None;
        };
        let Form::Instantiate(target, inputs) = &**head else {
            return None;
        };
        let Form::Global(n, _) = &**target else {
            return None;
        };
        let [ty, lhs, rhs] = result.args() else {
            return None;
        };
        if !result.is("builtin.Id")
            || n != "builtin.refl"
            || inputs.as_slice() != std::slice::from_ref(ty)
            || args.as_slice() != std::slice::from_ref(rhs)
        {
            return None;
        }
        Some(format!(
            "assertion {} {} {}",
            self.call(lhs)?,
            self.code(ty)?,
            self.code(rhs)?
        ))
    }

    fn cube(&self, dims: &[String], output: &T, walls: &[(Face, T)]) -> Option<String> {
        let Form::At(p, projected, original) = &**output else {
            return None;
        };
        let [axis] = projected.as_slice() else {
            return None;
        };
        let i = position(dims, axis)?;
        if !matches!(&**p, Form::Local(k) if k == &self.slots.last()?.key) {
            return None;
        }
        let Form::Cube(vars, u, ends) = &**original else {
            return None;
        };
        let [v] = vars.as_slice() else { return None };
        let [(Face::End(a, false), l), (Face::End(b, true), r)] = ends.as_slice() else {
            return None;
        };
        let path = &self.slots.last()?.ty;
        if a != v
            || b != v
            || self.code(u)? != "type"
            || !path.is("builtin.Path")
            || !matches!(path.args(), [ty, x, y] if ty == u && x == l && y == r)
        {
            return None;
        }
        let rows = seq(walls.iter().map(|(f, term)| {
            let mut tests = vec![];
            clause(dims, f, &mut tests)?;
            // A checked clause is a map keyed by fresh names. Compare
            // binder positions, not the lexical order of those names.
            tests.sort_unstable();
            let guard = seq(tests.into_iter().map(|(i, b)| Some(format!("({i} , {b})"))))?;
            Some(format!("({guard} , {})", self.call(term)?))
        }))?;
        Some(format!(
            "boundary {i} {} {} {rows}",
            self.code(l)?,
            self.code(r)?
        ))
    }
}

pub fn project(module: &Module, caller: &Item, site: Site, report: &Report) -> Option<String> {
    let def = report
        .image
        .definitions
        .get(&format!("#root.{}", caller.name.node))?;
    let (slots, term, result) = match (&*def.body, &*def.ty) {
        (Form::Lambda(xs, body), Form::Pi(ys, effect, ret)) if xs == ys && effect.is_pure() => {
            if let Site::Parameter(i) = site {
                (xs.get(..i)?, &xs.get(i)?.ty, ret)
            } else {
                let Form::Block(t) = &**body else { return None };
                (xs.as_slice(), t, ret)
            }
        }
        _ if caller.kind == Kind::Static
            && matches!(site, Site::Body)
            && caller.params.is_empty() =>
        {
            (&[][..], &def.body, &def.ty)
        }
        _ => return None,
    };
    let ctx = Context {
        module,
        image: &report.image,
        slots,
    };
    let (locals, observed) = match (site, &**term) {
        (Site::Refl, _) => (slots, ctx.assertion(term, result)?),
        (_, Form::Cube(vars, output, walls)) => {
            (slots.split_last()?.1, ctx.cube(vars, output, walls)?)
        }
        (Site::Body, _) => (
            slots,
            format!("returned {} {}", ctx.call(term)?, ctx.code(result)?),
        ),
        _ => return None,
    };
    if slots.iter().any(|s| s.upper || s.erased) {
        return None;
    }
    let context = seq(locals.iter().map(|s| ctx.code(&s.ty)))?;
    Some(format!("{context} , {observed}"))
}
