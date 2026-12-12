//! Effect and termination checking for the next edition.
mod infer;
mod termination;
mod types;
use sporec_parser::{lexer::Span, next::*};
use std::collections::{BTreeMap, BTreeSet};
use types::{compatible, substitute};

#[derive(Debug)]
pub struct Problem {
    pub file: usize,
    pub span: Span,
    pub code: &'static str,
    pub message: String,
}
type Result<T> = std::result::Result<T, Problem>;
fn error(span: Span, code: &'static str, message: impl Into<String>) -> Problem {
    Problem {
        file: 0,
        span,
        code,
        message: message.into(),
    }
}
impl Problem {
    fn at(mut self, file: usize) -> Self {
        self.file = file;
        self
    }
}

#[derive(Default, Debug)]
pub struct Report {
    pub signatures: BTreeMap<String, Ty>,
    pub warnings: Vec<UnusedEffect>,
}

#[derive(Debug)]
pub struct UnusedEffect {
    pub file: usize,
    pub span: Span,
    pub definition: String,
    pub label: Label,
}
impl From<UnusedEffect> for Problem {
    fn from(w: UnusedEffect) -> Self {
        error(
            w.span,
            "unused_effect",
            format!("'{}' does not need {}", w.definition, w.label),
        )
        .at(w.file)
    }
}

#[derive(Default)]
struct Program<'a> {
    functions: BTreeMap<String, (usize, &'a Function)>,
    declarations: BTreeMap<String, &'a Function>,
    interfaces: BTreeMap<String, &'a Interface>,
    aliases: BTreeMap<String, &'a Ty>,
    types: BTreeMap<String, usize>,
    report: Report,
}
pub fn check(modules: &[Module]) -> Result<Report> {
    let mut program = Program::default();
    let mut names = BTreeSet::new();
    for (file, module) in modules.iter().enumerate() {
        let mut declare = |name: &str, span: Span| {
            if matches!(
                name,
                "Diverge" | "Int" | "Nat" | "Bool" | "Str" | "Unit" | "Empty" | "Effects"
            ) || !names.insert(name.to_owned())
            {
                Err(error(
                    span,
                    "duplicate_name",
                    format!("duplicate or reserved name '{name}'"),
                )
                .at(file))
            } else {
                Ok(())
            }
        };
        for (name, arity) in &module.types {
            declare(&name.node, name.span)?;
            program.types.insert(name.node.clone(), *arity);
        }
        for (name, ty) in &module.aliases {
            declare(&name.node, name.span)?;
            program.aliases.insert(name.node.clone(), ty);
        }
        for interface in &module.interfaces {
            declare(&interface.name, interface.span)?;
            program.interfaces.insert(interface.name.clone(), interface);
        }
        for f in &module.functions {
            if matches!(f.source, Source::Primitive) {
                return Err(error(
                    f.span,
                    "unknown_primitive",
                    "standalone programs cannot register primitives",
                )
                .at(file));
            }
            if f.is_declaration() {
                if program.declarations.insert(f.name.clone(), f).is_some() {
                    return Err(
                        error(f.span, "duplicate_name", "duplicate function signature").at(file),
                    );
                }
                continue;
            }
            declare(&f.name, f.span)?;
            program.functions.insert(f.name.clone(), (file, f));
        }
    }
    for (file, module) in modules.iter().enumerate() {
        program.signatures(module).map_err(|e| e.at(file))?;
    }
    let calls = termination::Calls::new(&program);
    for group in calls.groups(&program) {
        let total = calls.terminates(&program, &group)?;
        program.group(&group, total)?;
    }
    program
        .report
        .warnings
        .sort_by_key(|w| (w.file, w.span.start));
    // This fragment only admits small, non-universe-polymorphic aliases.
    for name in program.aliases.keys() {
        program
            .report
            .signatures
            .insert(name.clone(), Ty::named("Type@<0>"));
    }
    Ok(program.report)
}

impl Program<'_> {
    fn signatures(&mut self, module: &Module) -> Result<()> {
        for field in &module.fields {
            self.resolve(&field.node, &[], field.span)?;
        }
        for (name, alias) in &module.aliases {
            self.resolve(alias, &[], name.span)?;
        }
        for interface in &module.interfaces {
            let mut names = BTreeSet::new();
            for operation in &interface.operations {
                if !names.insert(&operation.name) {
                    return Err(error(
                        interface.span,
                        "duplicate_operation",
                        format!("repeated operation '{}'", operation.name),
                    ));
                }
                for ty in operation
                    .params
                    .iter()
                    .map(|(_, t)| t)
                    .chain([&operation.reply])
                {
                    self.operation_type(ty, &interface.parameters, interface.span)?;
                }
            }
        }
        for f in &module.functions {
            if f.is_declaration() {
                let Some(def) = module
                    .functions
                    .iter()
                    .find(|other| other.name == f.name && other.body.is_some() && !other.is_static)
                else {
                    return Err(error(
                        f.span,
                        "missing_definition",
                        format!("missing definition of '{}'", f.name),
                    ));
                };
                if def.params != f.params
                    || def.variables != f.variables
                    || def.public != f.public
                    || (def.result.is_some() && (def.result != f.result || def.row() != f.row()))
                {
                    return Err(error(
                        def.span,
                        "incompatible_signature",
                        format!("definition of '{}' disagrees with its signature", f.name),
                    ));
                }
            }
            if f.variables
                .iter()
                .any(|n| self.interfaces.contains_key(n) || n == "Diverge")
            {
                return Err(error(
                    f.span,
                    "ambiguous_effect",
                    "effect variable shadows a concrete label",
                ));
            }
            let params = f
                .params
                .iter()
                .map(|(_, t)| self.resolve(t, &f.variables, f.span))
                .collect::<Result<_>>()?;
            if let Some(result) = &f.result {
                let result = self.resolve(result, &f.variables, f.span)?;
                let row = f.row();
                for label in &f.labels {
                    self.validate_label(&label.node, &f.variables, label.span)?;
                }
                let ty = if f.is_static {
                    result
                } else {
                    Ty::Arrow(params, row, Box::new(result))
                };
                self.report.signatures.insert(f.name.clone(), ty);
            }
        }
        Ok(())
    }

    fn group(&mut self, group: &BTreeSet<String>, total: bool) -> Result<()> {
        // Recursive calls use the least internally required row. Outside the
        // group callers always see the published upper bound, including extras.
        let mut needed: BTreeMap<String, Row> = BTreeMap::new();
        for n in group {
            let (file, f) = self.functions[n];
            let Some(body) = &f.body else {
                return Ok(());
            };
            let mut row = Row::new();
            if !total && !matches!(body.node, Term::Lambda(..)) {
                row.insert(Label::plain("Diverge"));
            }
            // A concrete branch or operator can constrain a recursive result
            // before the first call. The full body still checks every branch.
            if f.result.is_none()
                && !self.declarations.contains_key(n)
                && !f.is_static
                && let Some(out) = infer::result_constraint(body)
            {
                let inputs = f
                    .params
                    .iter()
                    .map(|(_, t)| self.resolve(t, &f.variables, f.span))
                    .collect::<Result<_>>()
                    .map_err(|e| e.at(file))?;
                self.report
                    .signatures
                    .insert(n.clone(), Ty::Arrow(inputs, row.clone(), Box::new(out)));
            }
            needed.insert(n.clone(), row);
        }
        loop {
            let mut changed = false;
            for n in group {
                let (file, f) = self.functions[n];
                let analysis = infer::body(self, f, &needed, total).map_err(|e| e.at(file))?;
                let row = needed.get_mut(n).unwrap();
                let before = row.len();
                row.extend(analysis.row);
                changed |= row.len() != before;
                if f.result.is_none() && !self.declarations.contains_key(n) {
                    let params = f
                        .params
                        .iter()
                        .map(|(_, t)| self.resolve(t, &f.variables, f.span))
                        .collect::<Result<_>>()
                        .map_err(|e| e.at(file))?;
                    let ty = if f.is_static {
                        analysis.ty
                    } else {
                        Ty::Arrow(params, row.clone(), Box::new(analysis.ty))
                    };
                    self.report.signatures.insert(n.clone(), ty);
                }
            }
            if !changed {
                break;
            }
        }
        for n in group {
            let (file, f) = self.functions[n];
            let contract = self.declarations.get(n).copied().unwrap_or(f);
            if contract.result.is_none() && !f.is_static {
                continue;
            }
            let row = &needed[n];
            let declared = contract.row();
            if !row.is_subset(&declared) {
                let missing = row
                    .difference(&declared)
                    .map(Label::to_string)
                    .collect::<Vec<_>>();
                return Err(error(
                    f.span,
                    "undeclared_effect",
                    format!("'{n}' requires {}", missing.join(", ")),
                )
                .at(file));
            }
            let mut seen = Row::new();
            let open = row.iter().any(|e| f.variables.contains(&e.name));
            for label in &f.labels {
                if seen.insert(label.node.clone()) && !row.contains(&label.node) && !open {
                    self.report.warnings.push(UnusedEffect {
                        file,
                        span: label.span,
                        definition: n.clone(),
                        label: label.node.clone(),
                    });
                }
            }
        }
        Ok(())
    }
}
