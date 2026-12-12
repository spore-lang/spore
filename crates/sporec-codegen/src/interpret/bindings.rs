use std::collections::BTreeMap;
use std::rc::Rc;

use sporec_parser::ast::{FnDef, HandlerDef, Item, Module, StructDef, TypeDef, Visibility};

use super::type_expr_base_name;

#[derive(Clone)]
pub(super) struct Definition<T> {
    pub module: usize,
    pub item: Rc<T>,
}

impl<T: Clone> Definition<T> {
    fn new(module: usize, item: &T) -> Self {
        Self {
            module,
            item: Rc::new(item.clone()),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct ModuleBindings {
    pub functions: BTreeMap<String, Definition<FnDef>>,
    pub structs: BTreeMap<String, Rc<StructDef>>,
    pub types: BTreeMap<String, Rc<TypeDef>>,
    pub handlers: BTreeMap<String, Definition<HandlerDef>>,
    pub methods: BTreeMap<(String, String), Definition<FnDef>>,
}

impl ModuleBindings {
    pub fn declarations(ast: &Module, module: usize) -> Self {
        let mut names = Self::default();
        for item in &ast.items {
            match item {
                Item::Function(f) => {
                    names
                        .functions
                        .insert(f.name.clone(), Definition::new(module, f));
                }
                Item::StructDef(s) => {
                    names.structs.insert(s.name.clone(), Rc::new(s.clone()));
                }
                Item::TypeDef(t) => {
                    names.types.insert(t.name.clone(), Rc::new(t.clone()));
                }
                Item::HandlerDef(h) => {
                    names
                        .handlers
                        .insert(h.name.clone(), Definition::new(module, h));
                }
                Item::ImplDef(i) => {
                    if let Some(owner) =
                        type_expr_base_name(i.target_type.as_ref().unwrap_or(&i.interface_type))
                    {
                        for method in &i.methods {
                            names.methods.insert(
                                (owner.to_owned(), method.name.clone()),
                                Definition::new(module, method),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        names
    }

    pub fn import(&mut self, prefix: &str, source: &Self) {
        for (name, f) in &source.functions {
            if matches!(f.item.visibility, Visibility::Pub | Visibility::PubPkg) {
                self.functions.insert(format!("{prefix}.{name}"), f.clone());
                self.functions
                    .entry(name.clone())
                    .or_insert_with(|| f.clone());
            }
        }
        for (name, s) in &source.structs {
            if matches!(s.visibility, Visibility::Pub | Visibility::PubPkg) {
                self.structs
                    .entry(name.clone())
                    .or_insert_with(|| s.clone());
            }
        }
        for (name, t) in &source.types {
            if matches!(t.visibility, Visibility::Pub | Visibility::PubPkg) {
                self.types.entry(name.clone()).or_insert_with(|| t.clone());
            }
        }
        for (name, h) in &source.handlers {
            self.handlers.insert(format!("{prefix}.{name}"), h.clone());
            self.handlers
                .entry(name.clone())
                .or_insert_with(|| h.clone());
        }
        self.methods.extend(source.methods.clone());
    }

    pub fn extend(&mut self, inner: Self) {
        self.functions.extend(inner.functions);
        self.structs.extend(inner.structs);
        self.types.extend(inner.types);
        self.handlers.extend(inner.handlers);
        self.methods.extend(inner.methods);
    }
}
