//! Project checked Core into data for the statically linked Spore interpreter.
#[path = "../../../crates/spore-batch/src/app/linked.rs"]
mod linked;

use spore_rt::{
    Result, Runtime, Value,
    aot::{Program, Script},
};
use sporec_exec::{Host, entry_name, script_entry};
use sporec_typeck::core::{Form::*, Image, Pat, T};
use std::{collections::BTreeMap, sync::LazyLock};

include!(concat!(env!("OUT_DIR"), "/interpreter.rs"));

static INTERPRETER: LazyLock<Result<Program>> = LazyLock::new(|| {
    linked::load(|_, name, _| Err(format!("unavailable bootstrap operation '{name}'")))
});

#[derive(Default)]
struct Graph {
    terms: Vec<T>,
    globals: BTreeMap<String, usize>,
    locals: BTreeMap<String, usize>,
}

fn record(tag: &'static str, fields: Vec<(&'static str, Value)>) -> Value {
    Value::record(tag, tag, fields)
}

fn addresses(ids: impl DoubleEndedIterator<Item = usize>) -> Value {
    Value::list("List[Int].Empty", "List[Int].Item", ids.map(Value::int))
}

impl Graph {
    fn push(&mut self, t: &T) -> usize {
        let pc = self.terms.len();
        self.terms.push(t.clone());
        pc
    }

    fn key(&mut self, name: &str) -> usize {
        let id = self.locals.len();
        *self.locals.entry(name.to_owned()).or_insert(id)
    }

    fn global(&mut self, image: &Image, name: &str) -> Option<Value> {
        let op = match name {
            "builtin.Int.add" => "core.Op.Add",
            "builtin.Int.subtract" => "core.Op.Sub",
            "builtin.Int.multiply" => "core.Op.Mul",
            "builtin.Int.negate" => "core.Op.Neg",
            "builtin.Int.is_nonzero" => "core.Op.Nonzero",
            "builtin.Int.same" => "core.Op.Eq",
            "builtin.Int.lt" => "core.Op.Lt",
            "builtin.Int.le" => "core.Op.Le",
            "builtin.Int.gt" => "core.Op.Gt",
            "builtin.Int.ge" => "core.Op.Ge",
            _ => {
                let def = image.definitions.get(name)?;
                if !def.levels.is_empty() || matches!(&*def.ty, Pi(_, p, _) if !p.is_pure()) {
                    return None;
                }
                let body = if let Some(&pc) = self.globals.get(name) {
                    pc
                } else {
                    let pc = self.push(&def.body);
                    self.globals.insert(name.into(), pc);
                    pc
                };
                return Some(record("core.Term.Global", vec![("body", Value::int(body))]));
            }
        };
        Some(record(
            "core.Term.Builtin",
            vec![("op", record(op, vec![]))],
        ))
    }

    fn term(&mut self, image: &Image, mut t: &T) -> Option<Value> {
        while let Block(x)
        | Specialized(_, _, x)
        | Argument {
            value: x,
            erased: false,
            execute: false,
        } = &**t
        {
            t = x;
        }
        Some(match &**t {
            Integer(n) => record("core.Term.Num", vec![("n", Value::int(n.clone()))]),
            Bool(b) => record("core.Term.Flag", vec![("b", Value::boolean(*b))]),
            Local(name) => record("core.Term.Local", vec![("key", Value::int(self.key(name)))]),
            Global(name, levels) if levels.is_empty() => self.global(image, name)?,
            Let(key, value, body) => record(
                "core.Term.Bind",
                vec![
                    ("key", Value::int(self.key(key))),
                    ("value", Value::int(self.push(value))),
                    ("body", Value::int(self.push(body))),
                ],
            ),
            Lambda(params, body) if params.iter().all(|p| !p.erased) => {
                let keys: Vec<_> = params.iter().map(|p| self.key(&p.key)).collect();
                record(
                    "core.Term.Lambda",
                    vec![
                        ("params", addresses(keys.into_iter())),
                        ("body", Value::int(self.push(body))),
                    ],
                )
            }
            Call(f, args) => {
                let callee = self.push(f);
                let start = self.terms.len();
                self.terms.extend_from_slice(args);
                record(
                    "core.Term.Call",
                    vec![
                        ("callee", Value::int(callee)),
                        ("args", addresses(start..self.terms.len())),
                    ],
                )
            }
            Match(test, arms) => {
                let [(a, x), (b, y)] = arms.as_slice() else {
                    return None;
                };
                let Pat::Bool(first) = a.pattern else {
                    return None;
                };
                if !a.guards.is_empty()
                    || !b.guards.is_empty()
                    || !(b.pattern == Pat::Any || b.pattern == Pat::Bool(!first))
                {
                    return None;
                }
                let (yes, no) = if first { (x, y) } else { (y, x) };
                record(
                    "core.Term.Branch",
                    vec![
                        ("test", Value::int(self.push(test))),
                        ("yes", Value::int(self.push(yes))),
                        ("no", Value::int(self.push(no))),
                    ],
                )
            }
            _ => return None,
        })
    }
}

/// `None` denotes unsupported Core, never a request to run the Rust interpreter.
pub fn evaluate(image: &Image, name: &str, fuel: u32) -> Result<Option<String>> {
    let name = entry_name(image, name);
    let root = match script_entry(image, name, Host::Pure)?.0 {
        Script::Value => T::global(name),
        Script::Function => T::global(name).call(vec![]),
        #[cfg(unix)]
        Script::FileRead => return Ok(None),
    };
    let mut graph = Graph::default();
    graph.push(&root);
    let mut code = vec![];
    while let Some(t) = graph.terms.get(code.len()).cloned() {
        if graph.terms.len() > 128 {
            return Err("bootstrap graph exceeds 128 terms".into());
        }
        let Some(node) = graph.term(image, &t) else {
            return Ok(None);
        };
        code.push(node);
    }
    run(Value::array("Array[core.Term]", code), fuel).map(Some)
}

fn run(code: Value, fuel: u32) -> Result<String> {
    let mut vm = Runtime::default();
    let observe = INTERPRETER.as_ref().map_err(Clone::clone)?.start(&mut vm)?;
    let reply = vm.call(observe, vec![code, Value::natural(fuel.into())])?;
    let payload = reply.required("1")?;
    let n = payload.integer()?;
    match reply.required("0")?.as_str()? {
        "int" => Ok(n.to_string()),
        "bool" if n == &1.into() => Ok("true".into()),
        "bool" if n == &0.into() => Ok("false".into()),
        "function" if n == &0.into() => Ok("<function>".into()),
        "limit" => Err("bootstrap step limit exhausted".into()),
        "invalid" => Err("invalid bootstrap machine state".into()),
        _ => Err("invalid interpreter response".into()),
    }
}
