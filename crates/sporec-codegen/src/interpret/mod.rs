//! Tree-walking interpreter for Spore (PoC execution backend).
//!
//! Evaluates a type-checked AST directly. No compilation step —
//! this is the simplest execution model for the PoC phase.
//! Will be replaced by Cranelift codegen in the prototype phase.

mod bindings;
mod builtins;
mod env;
mod error;
mod eval;
mod pattern;

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use sporec_parser::ast::*;
use sporec_stdlib::prelude;

use crate::effect_handler::EffectHandler;
use crate::value::{TaskHandle, Value};

use bindings::ModuleBindings;
use env::{Env, RuntimeEffectArm, named_function_closure};
use error::Result;
pub use error::RuntimeError;

/// The tree-walking interpreter.
pub struct Interpreter {
    modules: Vec<ModuleBindings>,
    active_module: usize,
    /// Effect handlers for effect-gated operations (e.g. I/O).
    effect_handlers: Vec<Box<dyn EffectHandler>>,
    /// Stack of handler frames installed by `handle ... with { ... }`.
    handler_stack: Vec<Vec<RuntimeEffectArm>>,
    /// Active task scopes for `parallel_scope`.
    task_scopes: Vec<Vec<TaskHandle>>,
    /// Rotation cursor used to avoid fixed-priority `select` behavior.
    select_cursor: usize,
}

impl Interpreter {
    pub fn new() -> Self {
        Self {
            modules: vec![ModuleBindings::default()],
            active_module: 0,
            effect_handlers: Vec::new(),
            handler_stack: Vec::new(),
            task_scopes: Vec::new(),
            select_cursor: 0,
        }
    }

    /// Load the prelude (embedded at compile time).
    pub fn load_prelude(&mut self) {
        if let Ok(module) = sporec_parser::parse(prelude().source) {
            self.load_module(&module);
        }
    }

    /// Load a module's declarations.
    pub fn load_module(&mut self, module: &Module) {
        self.modules[self.active_module]
            .extend(ModuleBindings::declarations(module, self.active_module));
    }

    /// Load public declarations into the current interpreter namespace.
    pub fn load_module_functions(&mut self, module_path: &str, module: &Module) {
        let declarations = ModuleBindings::declarations(module, self.active_module);
        self.modules[self.active_module].import(module_path, &declarations);
    }

    /// Build each module's lexical scope from its own declarations and direct imports.
    pub(crate) fn for_modules(modules: &[(&str, &Module)]) -> Result<Self> {
        let mut interp = Self::new();
        interp.load_prelude();
        let declarations: BTreeMap<_, _> = modules
            .iter()
            .enumerate()
            .map(|(index, (name, ast))| (*name, ModuleBindings::declarations(ast, index + 1)))
            .collect();
        if declarations.len() != modules.len() {
            return Err(RuntimeError::new("duplicate module name in property suite"));
        }
        for &(name, ast) in modules {
            let mut names = interp.modules[0].clone();
            for item in &ast.items {
                let (path, alias) = match item {
                    Item::Import(ImportDecl::Import { path, alias, .. }) => (path, alias),
                    Item::Import(ImportDecl::Alias { path, name, .. }) => (path, name),
                    _ => continue,
                };
                let source = declarations
                    .get(path.as_str())
                    .or_else(|| (path == prelude().logical_name).then(|| &interp.modules[0]))
                    .ok_or_else(|| {
                        RuntimeError::new(format!(
                            "module `{name}` imports missing module `{path}`"
                        ))
                    })?;
                let mut imported = ModuleBindings::default();
                imported.import(if alias.is_empty() { path } else { alias }, source);
                names.extend(imported);
            }
            names.extend(declarations[name].clone());
            interp.modules.push(names);
        }
        Ok(interp)
    }

    fn bindings(&self) -> &ModuleBindings {
        &self.modules[self.active_module]
    }

    pub(crate) fn in_module<T>(&mut self, module: usize, run: impl FnOnce(&mut Self) -> T) -> T {
        let caller = std::mem::replace(&mut self.active_module, module);
        let result = run(self);
        self.active_module = caller;
        result
    }

    /// Register an effect handler for effect-gated operations.
    pub fn register_effect_handler(&mut self, handler: Box<dyn EffectHandler>) {
        self.effect_handlers.push(handler);
    }

    /// Get a named function as a first-class closure value.
    pub fn named_function_value(&self, name: &str) -> Result<Value> {
        let func = self
            .bindings()
            .functions
            .get(name)
            .ok_or_else(|| RuntimeError::new(format!("unknown function `{name}`")))?;
        Ok(named_function_closure(name, &func.item, func.module))
    }

    /// Call a named function with arguments.
    pub fn call_function(&mut self, name: &str, args: Vec<Value>) -> Result<Value> {
        let func = self
            .bindings()
            .functions
            .get(name)
            .ok_or_else(|| RuntimeError::new(format!("undefined function `{name}`")))?
            .clone();

        let module = func.module;
        let func = func.item;
        if func.params.len() != args.len() {
            return Err(RuntimeError::new(format!(
                "function `{name}` expects {} args, got {}",
                func.params.len(),
                args.len()
            )));
        }

        let mut env = Env::new();
        for (param, arg) in func.params.iter().zip(args) {
            env.define(param.name.clone(), arg);
        }

        match &func.body {
            Some(body) => eval::finish_function_result(
                self.in_module(module, |interp| interp.eval(body, &mut env)),
                matches!(func.return_type, Some(TypeExpr::Outcome(_, _))),
            ),
            None if func.is_foreign => Err(RuntimeError::new(format!(
                "foreign function `{name}` is not available in interpreter mode"
            ))),
            None => Err(RuntimeError::new(format!(
                "function `{name}` has no body (hole)"
            ))),
        }
    }

    /// Call a method selected by the runtime owner type.
    pub(super) fn call_method(
        &mut self,
        owner_name: &str,
        method_name: &str,
        args: Vec<Value>,
    ) -> Result<Value> {
        let method = self
            .bindings()
            .methods
            .get(&(owner_name.to_string(), method_name.to_string()))
            .ok_or_else(|| {
                RuntimeError::new(format!("undefined method `{owner_name}.{method_name}`"))
            })?
            .clone();

        let module = method.module;
        let method = method.item;
        if method.params.len() != args.len() {
            return Err(RuntimeError::new(format!(
                "method `{owner_name}.{method_name}` expects {} args, got {}",
                method.params.len(),
                args.len()
            )));
        }

        let mut env = Env::new();
        for (param, arg) in method.params.iter().zip(args) {
            env.define(param.name.clone(), arg);
        }

        match &method.body {
            Some(body) => eval::finish_function_result(
                self.in_module(module, |interp| interp.eval(body, &mut env)),
                matches!(method.return_type, Some(TypeExpr::Outcome(_, _))),
            ),
            None if method.is_foreign => Err(RuntimeError::new(format!(
                "foreign method `{owner_name}.{method_name}` is not available in interpreter mode"
            ))),
            None => Err(RuntimeError::new(format!(
                "method `{owner_name}.{method_name}` has no body (hole)"
            ))),
        }
    }

    /// Evaluate an expression in a fresh environment.
    pub fn eval_expr(&mut self, expr: &Expr) -> Result<Value> {
        let mut env = Env::new();
        self.eval(expr, &mut env)
    }

    /// Evaluate an expression in a fresh environment with explicit bindings.
    pub fn eval_expr_with_bindings(
        &mut self,
        expr: &Expr,
        bindings: &[(String, Value)],
    ) -> Result<Value> {
        let mut env = Env::new();
        for (name, value) in bindings {
            env.define(name.clone(), value.clone());
        }
        self.eval(expr, &mut env)
    }

    /// Return each visible function with source properties once, including aliased imports.
    pub fn functions_with_properties(&self) -> Vec<(String, FnDef)> {
        let mut seen = HashSet::new();
        self.bindings()
            .functions
            .iter()
            .filter(|(_, f)| f.item.properties_clause.is_some() && seen.insert(Rc::as_ptr(&f.item)))
            .map(|(name, f)| (name.clone(), (*f.item).clone()))
            .collect()
    }

    /// Public wrapper around `call_value` for validation evaluation.
    pub fn call_value_pub(&mut self, callee: &Value, args: Vec<Value>) -> Result<Value> {
        self.call_value(callee, args)
    }
}

fn type_expr_base_name(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named(name) | TypeExpr::Generic(name, _) => Some(name),
        _ => None,
    }
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}
