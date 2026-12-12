/// sporec-codegen — Spore code generation / execution
///
/// PoC: tree-walking interpreter for direct AST evaluation.
/// Future native backends can be added without exposing unused scaffolding today.
pub mod effect_handler;
pub mod interpret;
pub mod native;
pub mod next;
pub mod value;

use effect_handler::{CliPlatformHandler, PackageHostHandler, RuntimeSignal};
use interpret::{Interpreter, RuntimeError};
use sporec_parser::ast::{FnDef, Item, Module, TypeExpr, Visibility};
use value::Value;

pub use effect_handler::{RuntimePlatform, RuntimeSignal as ProjectRuntimeSignal};
pub use native::{
    NativeError, NativeProgram, call_native, compile_native, emit_native_object, run_native,
};

/// Result of evaluating a single validation item.
#[derive(Debug, Clone)]
pub struct PropertyResult {
    pub fn_name: String,
    pub label: String,
    /// True only when at least one input was evaluated and all inputs passed.
    pub passed: bool,
    /// A counterexample or evaluation error for a failed property.
    pub error: Option<String>,
}
impl PropertyResult {
    /// The generator produced no input for this property.
    pub fn skipped(&self) -> bool {
        !self.passed && self.error.is_none()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectRunOutcome {
    Completed(Value),
    Exited(u8),
}

/// Execute a Spore module by calling its current default startup function
/// (`main`).
pub fn run(module: &Module) -> Result<Value, RuntimeError> {
    let mut interp = Interpreter::new();
    interp.register_effect_handler(Box::new(CliPlatformHandler));
    interp.load_prelude();
    interp.load_module(module);
    interp.call_function("main", vec![])
}

/// Execute a named function with arguments.
pub fn call(module: &Module, name: &str, args: Vec<Value>) -> Result<Value, RuntimeError> {
    let mut interp = Interpreter::new();
    interp.register_effect_handler(Box::new(CliPlatformHandler));
    interp.load_prelude();
    interp.load_module(module);
    interp.call_function(name, args)
}

fn register_project_runtime_handler(interp: &mut Interpreter, runtime_platform: RuntimePlatform) {
    match runtime_platform {
        RuntimePlatform::Cli => interp.register_effect_handler(Box::new(CliPlatformHandler)),
        RuntimePlatform::PackageHost => {
            // Registered by `project_interpreter`, which has access to the module graph.
        }
    }
}

fn project_interpreter(
    entry: &Module,
    imports: &[(String, Module)],
    runtime_platform: RuntimePlatform,
) -> Interpreter {
    let mut interp = Interpreter::new();
    register_project_runtime_handler(&mut interp, runtime_platform);
    if matches!(runtime_platform, RuntimePlatform::PackageHost) {
        interp.register_effect_handler(Box::new(PackageHostHandler::from_modules(entry, imports)));
    }
    interp.load_prelude();

    for (path, module) in imports {
        interp.load_module_functions(path, module);
    }

    interp.load_module(entry);
    interp
}

/// Execute a Spore project with cross-module imports.
///
/// Loads imported modules first (making their public symbols available),
/// then loads the entry module and calls the resolved startup function.
pub fn run_project(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
) -> Result<Value, RuntimeError> {
    run_project_on_platform(entry, imports, startup_function, RuntimePlatform::Cli)
}

/// Execute a Spore project against a selected runtime host profile.
pub fn run_project_on_platform(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
    runtime_platform: RuntimePlatform,
) -> Result<Value, RuntimeError> {
    match run_project_with_outcome_on_platform(entry, imports, startup_function, runtime_platform)?
    {
        ProjectRunOutcome::Completed(value) => Ok(value),
        ProjectRunOutcome::Exited(code) => Err(RuntimeError::signal(RuntimeSignal::Exit(code))),
    }
}

/// Execute a Spore project by routing startup through a platform adapter.
pub fn run_project_with_adapter(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
    adapter_function: &str,
) -> Result<Value, RuntimeError> {
    run_project_with_adapter_on_platform(
        entry,
        imports,
        startup_function,
        adapter_function,
        RuntimePlatform::Cli,
    )
}

/// Execute a Spore project through a platform adapter and runtime host profile.
pub fn run_project_with_adapter_on_platform(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
    adapter_function: &str,
    runtime_platform: RuntimePlatform,
) -> Result<Value, RuntimeError> {
    match run_project_with_adapter_outcome_on_platform(
        entry,
        imports,
        startup_function,
        adapter_function,
        runtime_platform,
    )? {
        ProjectRunOutcome::Completed(value) => Ok(value),
        ProjectRunOutcome::Exited(code) => Err(RuntimeError::signal(RuntimeSignal::Exit(code))),
    }
}

pub fn run_project_with_outcome(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
) -> Result<ProjectRunOutcome, RuntimeError> {
    run_project_with_outcome_on_platform(entry, imports, startup_function, RuntimePlatform::Cli)
}

pub fn run_project_with_outcome_on_platform(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
    runtime_platform: RuntimePlatform,
) -> Result<ProjectRunOutcome, RuntimeError> {
    let mut interp = project_interpreter(entry, imports, runtime_platform);
    project_run_outcome(interp.call_function(startup_function, vec![]))
}

pub fn run_project_with_adapter_outcome(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
    adapter_function: &str,
) -> Result<ProjectRunOutcome, RuntimeError> {
    run_project_with_adapter_outcome_on_platform(
        entry,
        imports,
        startup_function,
        adapter_function,
        RuntimePlatform::Cli,
    )
}

pub fn run_project_with_adapter_outcome_on_platform(
    entry: &Module,
    imports: &[(String, Module)],
    startup_function: &str,
    adapter_function: &str,
    runtime_platform: RuntimePlatform,
) -> Result<ProjectRunOutcome, RuntimeError> {
    let mut interp = project_interpreter(entry, imports, runtime_platform);
    let app_main = interp.named_function_value(startup_function)?;
    project_run_outcome(interp.call_function(adapter_function, vec![app_main]))
}

fn project_run_outcome(
    result: Result<Value, RuntimeError>,
) -> Result<ProjectRunOutcome, RuntimeError> {
    match result {
        Ok(value) => Ok(ProjectRunOutcome::Completed(value)),
        Err(error) => match error.runtime_signal() {
            Some(RuntimeSignal::Exit(code)) => Ok(ProjectRunOutcome::Exited(code)),
            None => Err(error),
        },
    }
}

/// Generate test input values for a given type.
///
/// Refinement types reuse the base type's sample values and keep only those
/// that satisfy the `when` predicate.
fn test_values_for_type(interp: &mut Interpreter, ty: &TypeExpr) -> Vec<Value> {
    match ty {
        TypeExpr::Named(name) => match name.as_str() {
            "I8" | "I16" | "I32" | "I64" => vec![
                Value::Int(0),
                Value::Int(1),
                Value::Int(-1),
                Value::Int(42),
                Value::Int(100),
            ],
            "U8" | "U16" | "U32" | "U64" => vec![
                Value::Int(0),
                Value::Int(1),
                Value::Int(42),
                Value::Int(100),
            ],
            "Bool" => vec![Value::Bool(true), Value::Bool(false)],
            "Str" => vec![Value::Str(String::new()), Value::Str("hello".into())],
            "F32" | "F64" => vec![Value::Float(0.0), Value::Float(1.0), Value::Float(-1.0)],
            _ => vec![],
        },
        TypeExpr::Refinement(base, binding, predicate) => test_values_for_type(interp, base)
            .into_iter()
            .filter(|candidate| {
                matches!(
                    interp.eval_expr_with_bindings(
                        predicate,
                        &[(binding.clone(), candidate.clone())],
                    ),
                    Ok(Value::Bool(true))
                )
            })
            .collect(),
        _ => vec![],
    }
}

/// Build the cartesian product of test value lists for each parameter.
fn cartesian_product(param_values: &[Vec<Value>]) -> Vec<Vec<Value>> {
    let mut result = vec![vec![]];
    for values in param_values {
        let mut next = Vec::new();
        for combo in &result {
            for val in values {
                let mut extended = combo.clone();
                extended.push(val.clone());
                next.push(extended);
            }
        }
        result = next;
    }
    result
}

/// Run all source-level properties in a module.
///
/// Source properties are evaluated as `Bool` predicates over generated inputs.
pub fn test_properties(module: &Module) -> Result<Vec<PropertyResult>, RuntimeError> {
    test_properties_with_imports(module, &[])
}

/// Run the entry's properties and the public properties of its imported modules.
pub fn test_properties_with_imports(
    module: &Module,
    imports: &[(String, Module)],
) -> Result<Vec<PropertyResult>, RuntimeError> {
    test_entry_properties(&module.name, module, imports, |_, _| true)
}

/// Select from the entry's own properties and the public properties in its import closure.
pub fn test_entry_properties(
    entry: &str,
    module: &Module,
    imports: &[(String, Module)],
    mut select: impl FnMut(&str, &str) -> bool,
) -> Result<Vec<PropertyResult>, RuntimeError> {
    let mut modules = vec![(entry, module)];
    modules.extend(
        imports
            .iter()
            .filter(|(name, _)| name != entry)
            .map(|(name, ast)| (name.as_str(), ast)),
    );
    test_module_properties(&modules, |name, f| {
        (name == entry || matches!(f.visibility, Visibility::Pub | Visibility::PubPkg))
            && select(name, &f.name)
    })
}

/// Evaluate selected declarations once, in the lexical scope of their source module.
pub fn test_module_properties(
    modules: &[(&str, &Module)],
    mut select: impl FnMut(&str, &FnDef) -> bool,
) -> Result<Vec<PropertyResult>, RuntimeError> {
    let mut interp = Interpreter::for_modules(modules)?;
    interp.register_effect_handler(Box::new(CliPlatformHandler));
    let mut results = Vec::new();
    for (index, &(name, ast)) in modules.iter().enumerate() {
        interp.in_module(index + 1, |interp| {
            for item in &ast.items {
                if let Item::Function(function) = item
                    && let Some(properties) = &function.properties_clause
                    && select(name, function)
                {
                    for property in &properties.items {
                        results.push(run_source_property(interp, &function.name, property));
                    }
                }
            }
        });
    }
    Ok(results)
}

fn run_source_property(
    interp: &mut Interpreter,
    fn_name: &str,
    property: &sporec_parser::ast::PropertyDecl,
) -> PropertyResult {
    let mut param_value_lists = Vec::with_capacity(property.params.len());
    for param in &property.params {
        param_value_lists.push(test_values_for_type(interp, &param.ty));
    }

    let combos = cartesian_product(&param_value_lists);

    if combos.is_empty() {
        return PropertyResult {
            fn_name: fn_name.to_string(),
            label: property.name.clone(),
            passed: false,
            error: None,
        };
    }

    for combo in combos {
        let bindings = property
            .params
            .iter()
            .zip(combo.iter())
            .map(|(param, value)| (param.name.clone(), value.clone()))
            .collect::<Vec<_>>();
        match interp.eval_expr_with_bindings(&property.predicate, &bindings) {
            Ok(Value::Bool(true)) => {}
            Ok(Value::Bool(false)) => {
                let args_str = combo.iter().map(|v| format!("{v}")).collect::<Vec<_>>();
                return PropertyResult {
                    fn_name: fn_name.to_string(),
                    label: property.name.clone(),
                    passed: false,
                    error: Some(format!("failed for ({})", args_str.join(", "))),
                };
            }
            Ok(other) => {
                return PropertyResult {
                    fn_name: fn_name.to_string(),
                    label: property.name.clone(),
                    passed: false,
                    error: Some(format!("expected Bool, got {}: {other}", other.type_name())),
                };
            }
            Err(e) => {
                return PropertyResult {
                    fn_name: fn_name.to_string(),
                    label: property.name.clone(),
                    passed: false,
                    error: Some(e.message.clone()),
                };
            }
        }
    }

    PropertyResult {
        fn_name: fn_name.to_string(),
        label: property.name.clone(),
        passed: true,
        error: None,
    }
}
