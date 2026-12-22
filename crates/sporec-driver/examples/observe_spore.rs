//! Compile the Spore interpreter with a checked binding as data, not as code.
mod native;
mod observation;

use spore_rt::aot::Script;
use sporec_driver::{CheckedFiles, Host, source_file};
use sporec_exec::{entry_name, platform::BigInt, script_entry};
use sporec_typeck::core::{Form::*, Image, Pat, T};
use std::collections::BTreeMap;

// Only numeric addresses, binder ids, integer and Boolean literals and fixed
// constructors cross into the generated module. Never interpolate user names.
#[derive(Default)]
struct Graph {
    terms: Vec<T>,
    globals: BTreeMap<String, usize>,
    locals: BTreeMap<String, usize>,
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

    fn global(&mut self, image: &Image, name: &str) -> Option<String> {
        let op = match name {
            "builtin.Int.add" => "Add",
            "builtin.Int.subtract" => "Sub",
            "builtin.Int.multiply" => "Mul",
            "builtin.Int.negate" => "Neg",
            "builtin.Int.is_nonzero" => "Nonzero",
            "builtin.Int.same" => "Eq",
            "builtin.Int.lt" => "Lt",
            "builtin.Int.le" => "Le",
            "builtin.Int.gt" => "Gt",
            "builtin.Int.ge" => "Ge",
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
                return Some(format!("Global {{ body: {body} }}"));
            }
        };
        Some(format!("Builtin {{ op: core.Op.{op} {{}} }}"))
    }

    fn term(&mut self, image: &Image, mut t: &T) -> Option<String> {
        while let Block(x)
        | Argument {
            value: x,
            erased: false,
            execute: false,
        } = &**t
        {
            t = x;
        }
        Some(match &**t {
            Integer(n) => format!("Num {{ n: {n} }}"),
            Bool(b) => format!("Flag {{ b: {b} }}"),
            Local(name) => format!("Local {{ key: {} }}", self.key(name)),
            Global(name, levels) if levels.is_empty() => self.global(image, name)?,
            Let(key, value, body) => format!(
                "Bind {{ key: {}, value: {}, body: {} }}",
                self.key(key),
                self.push(value),
                self.push(body)
            ),
            Lambda(params, body) if params.iter().all(|p| !p.erased) => {
                let ids: Vec<_> = params.iter().map(|p| self.key(&p.key)).collect();
                format!("Lambda {{ params: {ids:?}, body: {} }}", self.push(body))
            }
            Call(f, args) => {
                let callee = self.push(f);
                let ids: Vec<_> = args.iter().map(|x| self.push(x)).collect();
                format!("Call {{ callee: {callee}, args: {ids:?} }}")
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
                format!(
                    "Branch {{ test: {}, yes: {}, no: {} }}",
                    self.push(test),
                    self.push(yes),
                    self.push(no)
                )
            }
            _ => return None,
        })
    }
}

fn evaluate(image: &Image, name: &str, fuel: u32) -> Result<Option<String>, String> {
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
        code.push(format!("core.Term.{node}"));
    }
    let main = format!(
        "import core; import eval; fn main() -> (: Str, : Int) {{
            eval.observe([{}], Int.induct(_ => Nat, n => n, _ => Nat.Zero {{}}, {fuel}))
        }}",
        code.join(",")
    );
    let interpreter = CheckedFiles::from_sources(vec![
        source_file("main.sp", main),
        source_file(
            "core.sp",
            include_str!("../../../bootstrap/interp/src/core.sp"),
        ),
        source_file(
            "eval.sp",
            include_str!("../../../bootstrap/interp/src/eval.sp"),
        ),
    ])
    .map_err(|e| e.to_string())?;
    let reply = native::execute(interpreter.native(Host::Pure)?).map_err(|e| e.to_string())?;
    match reply.as_str() {
        "(\"bool\", 1)" => Ok(Some("true".into())),
        "(\"bool\", 0)" => Ok(Some("false".into())),
        "(\"function\", 0)" => Ok(Some("<function>".into())),
        "(\"limit\", 0)" => Err("bootstrap step limit exhausted".into()),
        "(\"invalid\", 0)" => Err("invalid bootstrap machine state".into()),
        _ => reply
            .strip_prefix("(\"int\", ")
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.parse::<BigInt>().ok())
            .map(|n| Some(n.to_string()))
            .ok_or_else(|| format!("invalid interpreter response: {reply}")),
    }
}

fn main() -> std::io::Result<()> {
    observation::run(|image, name| evaluate(image, name, 4096))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn three_backends_agree_on_captures_operand_order_and_wide_integers() {
        let module = sporec_parser::parse(
            r#"
            fn offset(x: Int) -> (Int -> Int) { y => x - y }
            fn apply(x: Int, f: Int -> Int) -> Int { f(x) }
            fn captured() -> Int { let f = offset(50); let x = 8; apply(x, f) }
            static selected = if false { 0 > 2 } else { captured() == 42 };
            static wide = -1000000000000000000000000 * 3;
        "#,
        )
        .unwrap();
        let image = sporec_typeck::check(&[module]).unwrap().image;
        for (name, expected) in [
            ("captured", "42"),
            ("selected", "true"),
            ("wide", "-3000000000000000000000000"),
        ] {
            let native = sporec_codegen::aot::standalone(&image, name, Host::Pure).unwrap();
            assert_eq!(native::execute(native).unwrap(), expected, "native: {name}");
            assert_eq!(
                sporec_interp::run(&image, name).unwrap(),
                expected,
                "interp-rust: {name}"
            );
            assert_eq!(
                evaluate(&image, name, 4096).unwrap().as_deref(),
                Some(expected),
                "interp-spore: {name}"
            );
        }
    }

    #[test]
    fn unsupported_and_exhausted_bindings_never_fall_back() {
        let request = json!({
            "stage":"dynamic", "bindings":["limit", "text", "effect"],
            "source":r#"static limit = 1 + 2; static text = "ok"; fn effect() ~> Int { Ref.get(Ref.new(7)) }"#,
        });
        let reply = observation::observe(&request, |image, name| evaluate(image, name, 1));
        assert_eq!(reply["values"], json!({}));
        assert_eq!(reply["unsupported"], json!(["text", "effect"]));
        assert_eq!(
            reply["errors"],
            json!({"limit":"bootstrap step limit exhausted"})
        );
    }
}
