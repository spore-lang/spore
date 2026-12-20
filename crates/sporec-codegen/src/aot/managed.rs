//! Lift closures to native functions and emit straight-line Rust for each
//! block. Source identifiers never become Rust identifiers or paths.
use super::Result;
use crate::{Convention, native::accelerated, output::constructor};
use sporec_typeck::{
    Layout,
    core::{Alternatives, Form::*, Image, Pat, Slot, T},
};
use std::{collections::BTreeMap, fmt::Write};

type Scope = BTreeMap<String, usize>;

struct Lower<'a> {
    image: &'a Image,
    layout: Layout,
    globals: Scope,
    pending: Vec<String>,
    next: usize,
    source: String,
}

pub fn standalone(image: &Image, entry: &str) -> Result<String> {
    let entry = crate::entry_name(image, entry);
    let def = image
        .definitions
        .get(entry)
        .ok_or_else(|| format!("missing executable entry '{entry}'"))?;
    let invoke = image.functions.contains(entry);
    if !def.levels.is_empty()
        || (invoke && !matches!(&*def.ty, Pi(ps, purity, _) if ps.is_empty() && purity.is_pure()))
    {
        return Err("expected a pure standalone entry without arguments".into());
    }
    let mut lower = Lower::new(image, entry)?;
    let root = lower.global(entry)?;
    let entry = if invoke {
        format!("{{let f = {root}; vm.call(f, vec![])}}")
    } else {
        format!("Ok({root})")
    };
    writeln!(
        lower.source,
        "fn main() -> std::process::ExitCode {{ spore_rt::standalone(|vm| {entry}) }}"
    )
    .unwrap();
    lower.finish()
}

impl<'a> Lower<'a> {
    fn new(image: &'a Image, entry: &str) -> Result<Self> {
        let layout = image.layout(entry, accelerated);
        if !layout.assumptions.is_empty() {
            return Err(format!("'{entry}' depends on a runtime axiom"));
        }
        Ok(Self {
            image, layout, globals: Scope::new(), pending: vec![], next: 0,
            source: "#![forbid(unsafe_code)]\n#![allow(unused_variables, unused_imports)]\nuse spore_rt::{Runtime, Result, Value as V, Next};\n".into(),
        })
    }
    fn fresh(&mut self) -> usize {
        let n = self.next;
        self.next += 1;
        n
    }

    fn finish(mut self) -> Result<String> {
        while let Some(name) = self.pending.pop() {
            let mut out = String::new();
            let expr = self
                .term(
                    &self.image.definitions[&name].body,
                    &mut Scope::new(),
                    &mut out,
                    false,
                )
                .map_err(|e| format!("in '{name}': {e}"))?;
            writeln!(
                self.source,
                "fn g{}(vm: &mut Runtime) -> Result<V> {{\n{out}Ok({expr})\n}}",
                self.globals[&name]
            )
            .unwrap();
        }
        Ok(self.source)
    }

    fn global(&mut self, name: &str) -> Result<String> {
        if accelerated(name) || !self.image.definitions.contains_key(name) {
            let op =
                primitive(name).ok_or_else(|| format!("unsupported native primitive '{name}'"))?;
            return Ok(format!("V::closure(|_,_,a| Ok(Next::Done({op})), vec![])"));
        }
        let next = self.globals.len();
        let id = self.globals.entry(name.into()).or_insert_with(|| {
            self.pending.push(name.into());
            next
        });
        Ok(format!("g{id}(vm)?"))
    }

    fn lambda(&mut self, slots: &[Slot], body: &T, outer: &Scope) -> Result<String> {
        let id = self.fresh();
        let mut scope = Scope::new();
        let mut captures = vec![];
        let mut out = String::new();
        for (key, reg) in outer {
            if self.layout.variables.contains(key) && body.contains(key) {
                writeln!(out, "let v{reg} = env[{}].clone();", captures.len()).unwrap();
                scope.insert(key.clone(), *reg);
                captures.push(format!("v{reg}.clone()"));
            }
        }
        // A placeholder preserves each erased position for indirect calls.
        for (i, slot) in slots.iter().enumerate() {
            if !slot.erased && self.layout.variables.contains(&slot.key) {
                let reg = self.fresh();
                scope.insert(slot.key.clone(), reg);
                writeln!(out, "let v{reg} = args[{i}].clone();").unwrap();
            }
        }
        let expr = self.term(body, &mut scope, &mut out, true)?;
        writeln!(self.source, "fn f{id}(vm:&mut Runtime, env:&[V], args:Vec<V>) -> Result<Next> {{\n{out}Ok({expr})\n}}").unwrap();
        Ok(format!("V::closure(f{id}, vec![{}])", captures.join(",")))
    }

    fn value(&mut self, t: &T, scope: &mut Scope, out: &mut String) -> Result<usize> {
        if let Local(k) = &**t {
            return scope
                .get(k)
                .copied()
                .ok_or_else(|| format!("unbound native local '{k}'"));
        }
        let expr = self.term(t, scope, out, false)?;
        let reg = self.fresh();
        writeln!(out, "let v{reg} = {expr};").unwrap();
        Ok(reg)
    }

    fn term(&mut self, t: &T, scope: &mut Scope, out: &mut String, tail: bool) -> Result<String> {
        let expr = match &**t {
            Unit
            | Witness(_)
            | Argument {
                erased: true,
                execute: false,
                ..
            } => "V::unit()".into(),
            Integer(n) => integer(n),
            Bool(b) => format!("V::boolean({b})"),
            Local(_) => format!("v{}.clone()", self.value(t, scope, out)?),
            Global(name, _) => self.global(name)?,
            Block(body) | Argument { value: body, .. } | AtLevels(body, _) => {
                return self.term(body, scope, out, tail);
            }
            Lambda(slots, body) => self.lambda(slots, body, scope)?,
            Let(k, value, body) => {
                if self.layout.variables.contains(k) || strict(value) {
                    let reg = self.value(value, scope, out)?;
                    scope.insert(k.clone(), reg);
                }
                return self.term(body, scope, out, tail);
            }
            Call(f, args) | Instantiate(f, args) => {
                let callee = self.value(f, scope, out)?;
                let slots = self.image.direct_parameters(f, accelerated);
                let mode = Convention {
                    direct: true,
                    implicit: matches!(&**t, Instantiate(..)),
                };
                let mut inputs = Vec::new();
                for (i, arg) in args.iter().enumerate() {
                    let keep = slots
                        .and_then(|ps| ps.get(i))
                        .is_none_or(|p| mode.sends(&self.layout, p));
                    if keep || strict(arg) {
                        let reg = self.value(arg, scope, out)?;
                        inputs.push(format!("v{reg}.clone()"));
                    } else {
                        inputs.push("V::unit()".into());
                    }
                }
                let args = inputs.join(",");
                return Ok(if tail {
                    format!("Next::Tail(v{callee}.clone(),vec![{args}])")
                } else {
                    format!("vm.call(v{callee}.clone(),vec![{args}])?")
                });
            }
            Record(tag, fields) => self.record(tag, fields, scope, out)?,
            Select(x, key) => format!("v{}.required({key:?})?", self.value(x, scope, out)?),
            Match(x, arms) => return self.branches(x, arms, scope, out, tail),
            _ => return Err(format!("unsupported native expression: {t}")),
        };
        Ok(if tail {
            format!("Next::Done({expr})")
        } else {
            expr
        })
    }

    fn record(
        &mut self,
        tag: &T,
        fields: &[(String, T)],
        scope: &mut Scope,
        out: &mut String,
    ) -> Result<String> {
        let name = tag.head().ok_or("expected a concrete record type")?;
        let label = constructor(self.image, tag, None).0;
        let mut parts = vec![];
        for (key, x) in fields.iter().chain(&self.image.case_arguments(tag)) {
            let keep =
                self.layout.keeps(tag, key) && !matches!(&**x, Argument { erased: true, .. });
            if keep || strict(x) {
                let r = self.value(x, scope, out)?;
                if keep {
                    parts.push(format!("({key:?},v{r}.clone())"));
                }
            }
        }
        Ok(format!(
            "V::record({name:?},{label:?},vec![{}])",
            parts.join(",")
        ))
    }

    fn branches(
        &mut self,
        subject: &T,
        arms: &Alternatives,
        scope: &mut Scope,
        out: &mut String,
        tail: bool,
    ) -> Result<String> {
        let r = self.value(subject, scope, out)?;
        let block = self.fresh();
        writeln!(out, "let v{block} = 'm{block}: {{").unwrap();
        for (pattern, body) in arms {
            let mut inner = scope.clone();
            let mut tests = vec![];
            self.pattern(r, pattern, &mut inner, &mut tests);
            if !tests.is_empty() {
                writeln!(out, "if {} {{", tests.join(" && ")).unwrap();
            }
            let expr = self.term(body, &mut inner, out, tail)?;
            writeln!(out, "break 'm{block} {expr};").unwrap();
            if tests.is_empty() {
                writeln!(out, "}};").unwrap();
                return Ok(format!("v{block}"));
            }
            writeln!(out, "}}").unwrap();
        }
        writeln!(out, "return Err(\"no arm covers this value\".into()); }};").unwrap();
        Ok(format!("v{block}"))
    }

    fn pattern(&mut self, reg: usize, p: &Pat, scope: &mut Scope, tests: &mut Vec<String>) {
        match p {
            Pat::Never => tests.push("false".into()),
            Pat::Any => {}
            Pat::Bind(k) => {
                scope.insert(k.clone(), reg);
            }
            Pat::Bool(b) => tests.push(format!("v{reg}.is_bool({b})")),
            Pat::Integer(n) => {
                tests.push(format!("v{reg}.integer()? == {}.integer()?", integer(n)))
            }
            Pat::Record(name, fields) => {
                let mut tags = vec![format!("{name:?}")];
                for (tag, parents) in &self.image.parents {
                    if parents.contains(name) {
                        tags.push(format!("{tag:?}"));
                    }
                }
                tests.push(format!("matches!(v{reg}.tag(), Some({}))", tags.join("|")));
                for (key, part) in fields {
                    if matches!(part, Pat::Any)
                        || matches!(part,Pat::Bind(k) if !self.layout.variables.contains(k))
                    {
                        continue;
                    }
                    let field = self.fresh();
                    tests.push(format!("let Some(v{field}) = v{reg}.field({key:?})"));
                    self.pattern(field, part, scope, tests);
                }
            }
        }
    }
}

fn strict(t: &T) -> bool {
    matches!(&**t, Argument { execute: true, .. })
}
fn integer(n: &num_bigint::BigInt) -> String {
    i64::try_from(n).map_or_else(
        |_| format!("V::decimal(\"{n}\")?"),
        |v| format!("V::int({v}i64)"),
    )
}

fn primitive(name: &str) -> Option<&'static str> {
    Some(match name {
        "builtin.Int.add" => "V::int(a[0].integer()? + a[1].integer()?)",
        "builtin.Int.subtract" => "V::int(a[0].integer()? - a[1].integer()?)",
        "builtin.Int.multiply" => "V::int(a[0].integer()? * a[1].integer()?)",
        "builtin.Int.negate" => "V::int(-a[0].integer()?)",
        "builtin.Int.divide" => "V::int(spore_rt::divide(a[0].integer()?, a[1].integer()?)?.0)",
        "builtin.Int.remainder" => "V::int(spore_rt::divide(a[0].integer()?, a[1].integer()?)?.1)",
        "builtin.Int.is_nonzero" => "V::boolean(a[0].integer()?.bits() != 0)",
        "builtin.Int.same" => "V::boolean(a[0].integer()? == a[1].integer()?)",
        "builtin.Int.le" => "V::boolean(a[0].integer()? <= a[1].integer()?)",
        "builtin.Int.ge" => "V::boolean(a[0].integer()? >= a[1].integer()?)",
        "builtin.Int.lt" => "V::boolean(a[0].integer()? < a[1].integer()?)",
        "builtin.Int.gt" => "V::boolean(a[0].integer()? > a[1].integer()?)",
        _ => return None,
    })
}
