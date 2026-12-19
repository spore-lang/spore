//! Lift closures to native functions and emit straight-line Rust for each
//! block. Source identifiers never become Rust identifiers or paths.
use super::Result;
use crate::{
    Convention, native,
    output::constructor,
    product::{self, Shape},
};
use sporec_typeck::{
    Layout,
    core::{Alternatives, Form::*, Image, Pat, T},
    platform::{Abi, CONNECTION, CheckedImage, Signature},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

mod labels;

type Scope = BTreeMap<String, usize>;

// The native call stack can run the ordinary lazy subtree hypothesis in
// builtin.sp. Only the interpreter needs a special W induction frame.
fn accelerated(name: &str) -> bool {
    name != "builtin.W.inductor" && native::accelerated(name)
}

struct Lower<'a> {
    image: &'a Image,
    layout: Layout,
    imports: BTreeMap<String, String>,
    globals: Scope,
    records: BTreeSet<T>,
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
    if !def.levels.is_empty() {
        return Err("entry needs level arguments".into());
    }
    let result = match &*def.ty {
        Pi(ps, _, ty) if invoke && ps.is_empty() => ty,
        _ if invoke => return Err("expected a standalone entry without arguments".into()),
        _ => &def.ty,
    };
    let mut lower = Lower::new(image, entry)?;
    let root = lower.global(entry, "")?;
    let entry = if invoke {
        format!("{{let f = {root}; vm.call(f, vec![])}}")
    } else {
        format!("Ok({root})")
    };
    lower.definitions()?;
    let labels = labels::compile(&lower, result);
    writeln!(
        lower.source,
        "fn main() -> std::process::ExitCode {{ spore_rt::standalone(|vm| {entry}, {labels}) }}"
    )
    .unwrap();
    Ok(lower.source)
}

pub fn basic_cli(
    checked: CheckedImage,
    read: bool,
    terminal: bool,
    exec: Option<(usize, String)>,
) -> Result<String> {
    if checked.host() != "basic-cli::native"
        || checked.exports().get("run") != Some(&Signature::runtime([], Abi::Int))
    {
        return Err("expected a basic-cli run export".into());
    }
    let mut imports = BTreeMap::new();
    for (name, signature) in checked.operations() {
        let args = signature.inputs.iter().enumerate().map(|(i,ty)| {
            Ok(match ty {
                Abi::Str => format!("Data::Str(a[{i}].as_str()?.to_owned())"),
                Abi::Int => format!("Data::Int(a[{i}].integer()?.to_string().parse().map_err(|_|\"invalid host integer\")?)"),
                Abi::Bool => format!("Data::Bool(a[{i}].as_bool()?)"),
                Abi::Bytes => format!("Data::Bytes(a[{i}].raw_bytes()?)"),
                Abi::Strings => format!("Data::Strings(a[{i}].items()?.iter().map(|s|s.as_str().map(str::to_owned)).collect::<Result<_>>()?)"),
                Abi::Handle => format!("Data::Handle(a[{i}].as_handle::<Handle>()?.clone())"),
                _ => return Err(format!("unsupported basic-cli parameter: {ty:?}")),
            })
        }).collect::<Result<Vec<_>>>()?.join(",");
        imports.insert(
            format!("{}.{name}", checked.host()),
            format!("V::closure(|vm,_,a|request(vm,{name:?},vec![{args}]),vec![])"),
        );
    }
    let image = checked.into_image();
    let mut lower = Lower::new(&image, CONNECTION)?;
    lower.imports = imports;
    lower.source.push_str(include_str!("basic_cli.rs"));
    let root = lower.global(CONNECTION, "")?;
    writeln!(
        lower.source,
        "fn start() -> Result<u8> {{launch(|vm| Ok({root}), {read}, {terminal}, {exec:?})}}"
    )
    .unwrap();
    lower.definitions()?;
    Ok(lower.source)
}

impl<'a> Lower<'a> {
    fn new(image: &'a Image, entry: &str) -> Result<Self> {
        let layout = image.layout(entry, accelerated);
        if !layout.assumptions.is_empty() {
            return Err(format!("'{entry}' depends on a runtime axiom"));
        }
        Ok(Self {
            image,
            layout,
            imports: BTreeMap::new(),
            globals: Scope::new(),
            records: BTreeSet::new(),
            pending: vec![],
            next: 0,
            source: concat!(
                "#![forbid(unsafe_code)]\n#![allow(unused_variables, unused_imports)]\n",
                "use spore_rt::{Runtime, Result, Value as V, Next};\n"
            )
            .into(),
        })
    }
    fn fresh(&mut self) -> usize {
        let n = self.next;
        self.next += 1;
        n
    }

    fn definitions(&mut self) -> Result<()> {
        while let Some(name) = self.pending.pop() {
            let mut out = String::new();
            let def = &self.image.definitions[&name];
            let mut scope = Scope::new();
            let mut keys = BTreeSet::new();
            level_keys(&def.body, &mut keys);
            for key in keys {
                let reg = self.fresh();
                let var = format!("V::parameter({key:?})");
                let value = match def.levels.iter().position(|k| k == &key) {
                    Some(i) => format!("ls.get({i}).cloned().unwrap_or_else(||{var})"),
                    None => var,
                };
                writeln!(out, "let v{reg} = {value};").unwrap();
                scope.insert(key, reg);
            }
            let expr = self
                .term(&def.body, &mut scope, &mut out, false)
                .map_err(|e| format!("in '{name}': {e}"))?;
            writeln!(
                self.source,
                "fn g{}(vm: &mut Runtime,ls:&[V]) -> Result<V> {{\n{out}Ok({expr})\n}}",
                self.globals[&name]
            )
            .unwrap();
        }
        Ok(())
    }

    fn global(&mut self, name: &str, levels: &str) -> Result<String> {
        if let Some(import) = self.imports.get(name) {
            return Ok(import.clone());
        }
        if accelerated(name) || !self.image.definitions.contains_key(name) {
            let op =
                primitive(name).ok_or_else(|| format!("unsupported native primitive '{name}'"))?;
            return Ok(format!("V::primitive(|vm,_,a| Ok(Next::Done({op})))"));
        }
        let next = self.globals.len();
        let id = self.globals.entry(name.into()).or_insert_with(|| {
            self.pending.push(name.into());
            next
        });
        Ok(format!("g{id}(vm,&[{levels}])?"))
    }

    fn lambda<'s>(
        &mut self,
        slots: impl IntoIterator<Item = Option<&'s str>>,
        recur: Option<&str>,
        body: &T,
        outer: &Scope,
    ) -> Result<String> {
        let id = self.fresh();
        let mut scope = Scope::new();
        let mut captures = vec![];
        let mut out = String::new();
        for (key, reg) in outer {
            if body.contains(key)
                || body.any(&|t| matches!(t, Universe(h) if h.1.contains_key(key)))
            {
                writeln!(out, "let v{reg} = env[{}].clone();", captures.len()).unwrap();
                scope.insert(key.clone(), *reg);
                captures.push(format!("v{reg}.clone()"));
            }
        }
        if let Some(key) = recur.filter(|k| body.contains(k)) {
            // A recursive view can escape through a nested field. Recreate its
            // closure from the outer captures instead of capturing itself.
            scope.insert(key.into(), id);
            writeln!(out, "let v{id} = V::closure(f{id}, env.to_vec());").unwrap();
        }
        // Dynamic projections pass a receiver even if no direct call names
        // this method. Only callers may elide computation of a pure input.
        for (i, slot) in slots.into_iter().enumerate() {
            if let Some(key) = slot.filter(|k| body.contains(k)) {
                let reg = self.fresh();
                scope.insert(key.into(), reg);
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
            Natural(n) => format!("V::natural(\"{n}\".parse().map_err(|_| \"invalid natural\")?)"),
            Impossible(_) => "Err::<V,_>(\"reached an eliminated empty case\")?".into(),
            Text(s) => format!("V::text({s:?})"),
            Universe(..) | Nominal(..) | Pi(..) | Sigma(..) | Forall(..) | Cube(..)
            | Predicate(_) => {
                let (ty, levels) = labels::specialize(t, scope);
                format!("V::ty({})", labels::name(&ty.to_string(), &levels))
            }
            Bool(b) => format!("V::boolean({b})"),
            Local(_) => format!("v{}.clone()", self.value(t, scope, out)?),
            Global(name, levels) => {
                let mut values = String::new();
                for arg in levels {
                    let Universe(h) = &**arg else {
                        return Err("expected a universe level".into());
                    };
                    write!(values, "{},", labels::level(h, scope)).unwrap();
                }
                self.global(name, &values)?
            }
            AtLevels(body, levels) => {
                let reg = self.value(body, scope, out)?;
                let mut values = String::new();
                for (key, arg) in levels {
                    let Universe(h) = &**arg else {
                        return Err("expected a universe level".into());
                    };
                    write!(values, "({key:?},{}),", labels::level(h, scope)).unwrap();
                }
                format!("v{reg}.at_levels(&[{values}])")
            }
            Block(body) | Argument { value: body, .. } => {
                return self.term(body, scope, out, tail);
            }
            Lambda(slots, body) => {
                let keys = slots.iter().map(|p| (!p.erased).then_some(p.key.as_str()));
                self.lambda(keys, None, body, scope)?
            }
            Rebuild {
                recur,
                input,
                body,
                value,
            } => {
                let arg = self.value(value, scope, out)?;
                let mapper = self.lambda([Some(input.as_str())], Some(recur), body, scope)?;
                format!("vm.call({mapper},vec![v{arg}.clone()])?")
            }
            Let(k, value, body) => {
                if self.layout.variables.contains(k) || strict(value) {
                    let reg = self.value(value, scope, out)?;
                    scope.insert(k.clone(), reg);
                }
                return self.term(body, scope, out, tail);
            }
            At(path, coords, _) => {
                return self.term(&path.call(crate::coordinates(coords)), scope, out, tail);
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
                if mode.implicit {
                    format!("vm.instantiate(v{callee}.clone(),vec![{args}])?")
                } else if tail {
                    return Ok(format!("Next::Tail(v{callee}.clone(),vec![{args}])"));
                } else {
                    format!("vm.call(v{callee}.clone(),vec![{args}])?")
                }
            }
            Record(tag, fields) => self.record(tag, fields, scope, out)?,
            Select(x, key) => {
                let receiver = self.value(x, scope, out)?;
                self.select(receiver, key)?
            }
            Match(_, arms) if arms.is_empty() => "Err::<V,_>(\"no arm covers this value\")?".into(),
            Match(x, arms) => return self.branches(x, arms, scope, out, tail),
            Meta(n) => return Err(format!("unsolved runtime variable '{n}'")),
        };
        Ok(if tail {
            format!("Next::Done({expr})")
        } else {
            expr
        })
    }

    fn select(&mut self, receiver: usize, key: &str) -> Result<String> {
        let mut methods = String::new();
        let image = self.image;
        for tag in image.types.keys() {
            if let Some(method) = image.method(tag, key) {
                let function = self.global(method, "")?;
                writeln!(methods, "Some({tag:?}) => {{let f = {function}; vm.call(f, vec![v{receiver}.clone()])?}},").unwrap();
            }
        }
        let field = format!("v{receiver}.required({key:?})?");
        if methods.is_empty() {
            return Ok(field);
        }
        Ok(format!(
            "match v{receiver}.field({key:?}) {{ Some(x) => x, None => match v{receiver}.tag() {{ {methods} _ => {field} }} }}"
        ))
    }

    fn record(
        &mut self,
        tag: &T,
        fields: &[(String, T)],
        scope: &mut Scope,
        out: &mut String,
    ) -> Result<String> {
        let name = tag.head().ok_or("expected a concrete record type")?;
        let (ty, levels) = labels::specialize(tag, scope);
        let label = labels::name(&constructor(self.image, &ty, None).0, &levels);
        self.records.insert(ty);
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
            "V::record({name:?},{label},vec![{}])",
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
        let block = self.fresh();
        let shape;
        let subject = if product::direct(subject).is_some() {
            let mut inputs = std::collections::VecDeque::new();
            shape = Shape::collect(subject, &mut inputs, &self.layout);
            // A skipped component must stay unevaluated. A later arm that
            // reaches the same component must see the original result.
            for (i, input) in inputs.iter().enumerate() {
                writeln!(out, "let c{block}_{i} = std::cell::OnceCell::new();").unwrap();
                writeln!(out, "let p{block}_{i} = |vm: &mut Runtime| c{block}_{i}.get_or_init(|| -> Result<V> {{").unwrap();
                let value = self.term(input, &mut scope.clone(), out, false)?;
                writeln!(out, "Ok({value}) }}).clone();").unwrap();
            }
            Subject::Direct(block, &shape)
        } else {
            Subject::Stored(self.value(subject, scope, out)?)
        };
        writeln!(out, "let v{block} = 'm{block}: {{").unwrap();
        for (pattern, body) in arms {
            let mut inner = scope.clone();
            let guards = if matches!(pattern, Pat::Any) {
                0
            } else {
                self.guard(subject, pattern, &mut inner, out)
            };
            let expr = self.term(body, &mut inner, out, tail)?;
            writeln!(out, "break 'm{block} {expr};").unwrap();
            if guards == 0 {
                writeln!(out, "}};").unwrap();
                return Ok(format!("v{block}"));
            }
            out.push_str(&"}\n".repeat(guards));
        }
        writeln!(out, "return Err(\"no arm covers this value\".into()); }};").unwrap();
        Ok(format!("v{block}"))
    }

    fn guard(
        &mut self,
        subject: Subject<'_>,
        pat: &Pat,
        scope: &mut Scope,
        out: &mut String,
    ) -> usize {
        if let (Subject::Direct(block, Shape::Product(parts)), Pat::Record(_, fields)) =
            (subject, pat)
        {
            return parts
                .iter()
                .zip(fields)
                .map(|(part, (_, p))| self.guard(Subject::Direct(block, part), p, scope, out))
                .sum();
        }
        let reg = match subject {
            Subject::Stored(reg) => reg,
            Subject::Direct(block, part) => {
                let reg = self.fresh();
                writeln!(out, "let v{reg} = {};", force(block, part)).unwrap();
                reg
            }
        };
        let mut tests = vec![];
        self.pattern(reg, pat, scope, &mut tests);
        if tests.is_empty() {
            return 0;
        }
        writeln!(out, "if {} {{", tests.join(" && ")).unwrap();
        1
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

#[derive(Clone, Copy)]
enum Subject<'a> {
    Stored(usize),
    Direct(usize, &'a Shape),
}

fn force(block: usize, shape: &Shape) -> String {
    match shape {
        Shape::Leaf(i) => format!("p{block}_{i}(vm)?"),
        Shape::Product(parts) => {
            let fields = parts
                .iter()
                .enumerate()
                .map(|(i, part)| format!("(\"{i}\",{})", force(block, part)))
                .collect::<Vec<_>>()
                .join(",");
            format!("V::record(\"#tuple\",\"#tuple\",vec![{fields}])")
        }
    }
}

fn level_keys(t: &T, keys: &mut BTreeSet<String>) {
    if let Universe(h) = &**t {
        keys.extend(h.1.keys().cloned());
    }
    t.map(&mut |x| {
        level_keys(x, keys);
        x.clone()
    });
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
        "builtin.Ref.new" => "vm.allocate(a[0].clone())",
        "builtin.Ref.get" => "vm.cell(&a[0])?.clone()",
        "builtin.Ref.set" => "{ *vm.cell(&a[0])? = a[1].clone(); V::unit() }",
        "task.run" => "vm.run_task(a[0].clone(), a[1].clone())?",
        "builtin.Str.same" => "V::boolean(a[0].as_str()? == a[1].as_str()?)",
        "builtin.Str.scalars" => "a[0].scalars()?",
        "builtin.List.inductor" => "vm.fold(a[1].clone(), a[2].clone(), a[3].clone())?",
        "builtin.Id.refl" => "V::unit()",
        "builtin.Id.inductor" | "builtin.Path.inductor" => "a[1].clone()",
        "builtin.path_transport" => "a[2].clone()",
        "builtin.path_transport_refl" | "builtin.Path.inductor_refl" => {
            "V::closure(|_,env,_| Ok(Next::Done(env[0].clone())),vec![a[1].clone()])"
        }
        "builtin.Nat.inductor" => "vm.fold_nat(a[1].clone(), &a[2], a[3].nat()?)?",
        "builtin.Nat.plus" => "V::natural(a[0].nat()? + a[1].nat()?)",
        "builtin.Nat.multiply" => "V::natural(a[0].nat()? * a[1].nat()?)",
        "builtin.Nat.same" => "V::boolean(a[0].nat()? == a[1].nat()?)",
        "builtin.Nat.le" => "V::boolean(a[0].nat()? <= a[1].nat()?)",
        "builtin.Nat.ge" => "V::boolean(a[0].nat()? >= a[1].nat()?)",
        "builtin.Nat.lt" => "V::boolean(a[0].nat()? < a[1].nat()?)",
        "builtin.Nat.gt" => "V::boolean(a[0].nat()? > a[1].nat()?)",
        "builtin.Int.of_nat" => "V::int(a[0].nat()?.clone())",
        "builtin.Int.neg_succ" => "V::int(-a[0].nat()? - 1)",
        "builtin.Int.inductor" => "vm.split_int(&a[1], &a[2], a[3].integer()?)?",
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
