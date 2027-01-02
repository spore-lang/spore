//! Shared checked-Core contracts. Neither backend depends on the other.
pub mod platform;

use spore_rt::{Result, aot::Script};
use sporec_typeck::{
    Layout,
    core::{Form::*, Image, Slot, Subst, T, bind},
};

#[derive(Clone, Copy, Default)]
pub struct Convention {
    pub direct: bool,
    pub implicit: bool,
}

impl Convention {
    pub fn sends(self, layout: &Layout, p: &Slot) -> bool {
        !p.erased && (!self.direct || layout.variables.contains(&p.key))
    }
}

/// The host supplies only explicitly selected capabilities.
#[derive(Default, Clone, Copy, serde::Serialize)]
pub enum Host {
    #[default]
    Pure,
    FileRead,
}

pub fn coordinates(coords: &[String]) -> Vec<T> {
    coords
        .iter()
        .map(|n| match n.as_str() {
            "0" | "1" => T::named(n),
            _ => T::local(n),
        })
        .collect()
}

pub fn entry_name<'a>(image: &'a Image, entry: &'a str) -> &'a str {
    image
        .definitions
        .get_key_value(&format!("#root.{entry}"))
        .map_or(entry, |(name, _)| name)
}

pub fn script_entry<'a>(image: &'a Image, entry: &str, host: Host) -> Result<(Script, &'a T)> {
    let def = image
        .definitions
        .get(entry)
        .ok_or_else(|| format!("missing executable entry '{entry}'"))?;
    if !def.levels.is_empty() {
        return Err("entry needs level arguments".into());
    }
    if !image.functions.contains(entry) {
        return Ok((Script::Value, &def.ty));
    }
    let Pi(ps, _, result) = &*def.ty else {
        return Err("entry needs implicit arguments".into());
    };
    let script = match ps.as_slice() {
        [] => Script::Function,
        [p] if !p.erased && p.ty.is("os.FileRead") => {
            if !matches!(host, Host::FileRead) {
                return Err("os.FileRead requires --allow-file-read".into());
            }
            #[cfg(not(unix))]
            return Err("os.FileRead requires a Unix host".into());
            #[cfg(unix)]
            Script::FileRead
        }
        _ => return Err("entry must take no arguments or one os.FileRead".into()),
    };
    Ok((script, result))
}

pub fn test_entry(image: &Image, entry: &str) -> Result<()> {
    let definition = image
        .definitions
        .get(entry)
        .ok_or_else(|| format!("missing test '{entry}'"))?;
    if !matches!(&*definition.ty, Pi(params, purity, ty) if params.is_empty() && purity.is_pure() && ty.is("builtin.Bool"))
    {
        return Err("a test must have type () -> Bool".into());
    }
    script_entry(image, entry, Host::Pure)?;
    Ok(())
}

pub fn executable_layout(
    image: &Image,
    entry: &str,
    accelerated: fn(&str) -> bool,
) -> Result<Layout> {
    executable_layout_for(image, &[entry], accelerated)
}

pub fn executable_layout_for(
    image: &Image,
    entries: &[&str],
    accelerated: fn(&str) -> bool,
) -> Result<Layout> {
    let layout = image.layout_for(entries, accelerated);
    if let Some(name) = layout.assumptions.first() {
        return Err(match entries {
            [entry] => format!("'{entry}' depends on a runtime axiom"),
            _ => format!("test suite depends on runtime axiom '{name}'"),
        });
    }
    Ok(layout)
}

// Demand analysis must know which definitions the backend replaces with
// primitives before it decides which arguments to keep.
pub fn accelerated(name: &str) -> bool {
    matches!(
        name,
        "builtin.ByteArray.compact"
            | "builtin.Nat.induct"
            | "builtin.List.induct"
            | "builtin.WellFoundedTree.induct"
            | "builtin.Int.add"
            | "builtin.Int.negate"
            | "builtin.Int.is_nonzero"
            | "builtin.Int.subtract"
            | "builtin.Int.multiply"
            | "builtin.Int.le"
            | "builtin.Int.lt"
            | "builtin.Int.ge"
            | "builtin.Int.gt"
            | "builtin.Int.same"
            | "builtin.Nat.plus"
            | "builtin.Nat.multiply"
            | "builtin.Nat.le"
            | "builtin.Nat.lt"
            | "builtin.Nat.ge"
            | "builtin.Nat.gt"
            | "builtin.Nat.same"
    ) || spore_rt::buffer::wire::resolve(name).is_some()
}

pub fn constructor(image: &Image, tag: &T, hint: Option<&T>) -> (String, Subst) {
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
