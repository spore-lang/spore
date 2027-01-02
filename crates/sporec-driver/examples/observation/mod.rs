//! Standalone line-delimited observations for a source-level test harness.
//! The observer sees source and the requested binding names only.
use serde_json::{Value, json};
use sporec_parser::parse;
use sporec_typeck::{StandardModule, check_package, check_standard, core::Image};
use std::io::{self, BufRead};

// None means the checked binding is outside a partial backend's subset.
type Evaluate = fn(&Image, &str) -> Result<Option<String>, String>;

pub(super) fn observe(request: &Value, evaluate: Evaluate) -> Value {
    let Some(source) = request["source"].as_str() else {
        return json!({"error":"missing source"});
    };
    let module = match parse(source) {
        Ok(m) => m,
        Err(e) => return json!({"parse":false,"error":format!("{e:?}")}),
    };
    if let Some(other) = request["other"].as_str() {
        return match parse(other) {
            Ok(second) if module.conflict.is_none() && second.conflict.is_none() => {
                json!({"parse":true,"same":second==module})
            }
            Ok(_) => json!({"parse":true,"error":"operators have no unique grouping"}),
            Err(e) => json!({"parse":false,"error":format!("{e:?}")}),
        };
    }
    if request["stage"] == "syntax" {
        return json!({"parse":true});
    }
    if let Some(name) = request["standard_module"].as_str() {
        let origin = match name {
            "builtin" => StandardModule::Builtin,
            "os" => StandardModule::Os,
            "task" => StandardModule::Task,
            "numeric" => StandardModule::Numeric,
            "bytes" => StandardModule::Bytes,
            _ => return json!({"parse":true,"error":"unknown standard module"}),
        };
        return match check_standard(origin, &module) {
            Ok(()) => json!({"parse":true,"ok":true}),
            Err(p) => {
                json!({"parse":true,"ok":false,"code":p.code,"start":p.span.start,"end":p.span.end,"error":p.message})
            }
        };
    }
    let name = request["user_module"].as_str().unwrap_or("input");
    let report = match check_package(&[name.to_owned()], &[module]) {
        Ok(r) => r,
        Err(p) => {
            return json!({"parse":true,"ok":false,"code":p.code,"start":p.span.start,"end":p.span.end,"error":p.message});
        }
    };
    let mut types = json!({});
    let mut values = json!({});
    let mut errors = json!({});
    let mut unsupported = Vec::new();
    for (n, t) in &report.signatures {
        types[n] = json!(t.to_string());
    }
    if request["stage"] == "dynamic"
        && let Some(names) = request["bindings"].as_array()
    {
        for n in names.iter().filter_map(Value::as_str) {
            match evaluate(&report.image, n) {
                Ok(Some(value)) => values[n] = json!(value),
                Ok(None) => unsupported.push(n),
                Err(e) => errors[n] = json!(e),
            }
        }
    }
    let warnings: Vec<_> = report
        .warnings
        .iter()
        .map(|w| json!({"code":w.code,"start":w.span.start,"end":w.span.end,"message":w.message}))
        .collect();
    let mut reply = json!({"parse":true,"ok":true,"types":types,"values":values,"errors":errors,"warnings":warnings});
    if !unsupported.is_empty() {
        reply["unsupported"] = json!(unsupported);
    }
    reply
}

pub fn run(evaluate: Evaluate) -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        let response = match serde_json::from_str(&line?) {
            Ok(input) => observe(&input, evaluate),
            Err(e) => json!({"error":e.to_string()}),
        };
        println!("{response}");
    }
    Ok(())
}
