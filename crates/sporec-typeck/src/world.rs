//! Collect all declarations before resolving references. Container items
//! and receiver slots live in different namespaces.
use super::*;

pub(super) fn join(scope: &str, n: &str) -> String {
    if scope.is_empty() {
        n.to_owned()
    } else {
        format!("{scope}.{n}")
    }
}
pub(super) fn outer(q: &str) -> &str {
    q.rsplit_once('.').map_or("", |(prefix, _)| prefix)
}
pub(super) fn operator(symbol: &str, unary: bool) -> String {
    format!("{}:{symbol}", if unary { "prefix" } else { "infix" })
}
pub(super) fn special(k: Kind) -> &'static str {
    match k {
        Kind::AsType => "as type",
        Kind::AsFn => "as fn",
        Kind::DefaultMatch => "match",
        _ => unreachable!(),
    }
}
pub(super) fn instance(k: Kind) -> bool {
    k.is_instance()
}
pub(super) fn callable(k: Kind) -> bool {
    matches!(k, Kind::Fn | Kind::Method)
}
pub(super) fn container(k: Kind) -> bool {
    matches!(k, Kind::Type | Kind::Case | Kind::Module)
}
pub(super) fn local_name(d: &Item) -> String {
    match d.kind {
        Kind::Operator => operator(
            &d.name.node,
            d.fixity.as_ref().unwrap().0 == ast::Fixity::Prefix,
        ),
        Kind::AsType | Kind::AsFn | Kind::DefaultMatch => special(d.kind).into(),
        _ => d.name.node.clone(),
    }
}
fn has_container_member(items: &[Item], name: &str) -> bool {
    items.iter().any(|other| {
        if other.kind == Kind::Cases {
            has_container_member(&other.members, name)
        } else {
            !instance(other.kind)
                && !matches!(other.kind, Kind::AsSuper | Kind::Refines | Kind::Assertion)
                && local_name(other) == name
        }
    })
}
#[derive(Clone)]
pub(super) struct Decl {
    pub scope: String,
    pub file: usize,
    pub item: Rc<Item>,
    pub signature: Option<(usize, Rc<Item>)>,
    pub trusted: bool,
}
impl Decl {
    pub fn span(&self) -> Span {
        self.item.name.span
    }
    pub fn error(&self, code: &'static str, message: impl Into<String>) -> Problem {
        error(self.span(), code, message).at(self.file)
    }
    pub fn contract(&self) -> &Item {
        self.signature.as_ref().map_or(&self.item, |(_, s)| s)
    }
    pub fn contract_file(&self) -> usize {
        self.signature.as_ref().map_or(self.file, |(f, _)| *f)
    }
}

#[derive(Clone, Default)]
pub(super) struct World {
    pub defs: BTreeMap<String, Decl>,
    pub assertions: Vec<Decl>,
    pub field_rules: BTreeMap<String, Decl>,
    pub children: BTreeMap<String, Vec<String>>,
    pub branches: BTreeMap<String, Vec<String>>,
    pub files: BTreeSet<String>,
    pub(super) single: Option<String>,
    assembly: Option<Rc<platform::Assembly>>,
    #[cfg(test)]
    pub(super) leaf_checks: Option<crate::replay_calls::LeafChecks>,
}
impl World {
    fn standard() -> Result<Self> {
        let mut table = Self::default();
        for lib in sporec_stdlib::MODULES {
            let module = ast::parse(lib.source).expect("invalid embedded standard module");
            let items = control::lower_items(&module.items)?;
            table.collect_scope(lib.logical_name, &items, 0, true)?;
        }
        Ok(table)
    }
    pub fn collect(modules: &[ast::Module]) -> Result<Self> {
        Self::package(modules, &[])
    }
    pub fn package(modules: &[ast::Module], names: &[String]) -> Result<Self> {
        Self::assemble(modules, names, None)
    }
    pub fn assemble(
        modules: &[ast::Module],
        names: &[String],
        assembly: Option<platform::Assembly>,
    ) -> Result<Self> {
        // Embedded modules are immutable for the lifetime of this binary.
        // The cached declarations never see a package or its platform host.
        thread_local! {
            static STANDARD: Result<World> = World::standard();
        }
        let mut table = STANDARD.with(Clone::clone)?;
        table.assembly = assembly.map(Rc::new);
        for (i, m) in modules.iter().enumerate() {
            if let Some(op) = &m.conflict {
                return Err(error(
                    op.span,
                    "operator_grouping",
                    format!("'{}' requires explicit parentheses in this chain", op.node),
                )
                .at(i));
            }
            let root = if modules.len() == 1 && table.assembly.is_none() {
                table.single = names.first().cloned();
                "#root".to_owned()
            } else {
                names.get(i).cloned().unwrap_or_else(|| format!("#file{i}"))
            };
            if !table.files.insert(root.clone())
                || matches!(root.as_str(), "builtin" | "os" | "task" | "numeric")
            {
                return Err(error(
                    Span::new(0, 0),
                    "duplicate_module",
                    format!("ambiguous module '{root}'"),
                )
                .at(i));
            }
            if table.assembly.as_ref().is_some_and(|a| a.host == root) {
                platform::check_host_module(m).map_err(|e| e.at(i))?;
            }
            let items = control::lower_items(&m.items).map_err(|e| e.at(i))?;
            table.collect_scope(&root, &items, i, false)?;
        }
        for q in table.defs.keys() {
            table.validate(q)?;
        }
        Ok(table)
    }
    pub(super) fn is_file(&self, q: &str) -> bool {
        matches!(q, "builtin" | "os" | "task" | "numeric") || self.files.contains(q)
    }

    pub(super) fn module<'a>(&self, mut scope: &'a str) -> &'a str {
        while !scope.is_empty()
            && !self.is_file(scope)
            && !self
                .defs
                .get(scope)
                .is_some_and(|d| d.item.kind == Kind::Module)
        {
            scope = outer(scope);
        }
        scope
    }

    pub(super) fn validate(&self, q: &str) -> Result<()> {
        let d = &self.defs[q];
        if d.item.kind == Kind::Import {
            let name = &d.item.name.node;
            if !self.is_file(&self.binding(q.to_owned(), d)) && self.single.as_ref() != Some(name) {
                return Err(d.error("invalid_import", format!("unknown module '{name}'")));
            }
        }
        if !d.trusted
            && Self::signature(&d.item)
            && self.assembly.as_ref().is_none_or(|a| a.host != d.scope)
        {
            return Err(d.error("missing_definition", format!("missing definition of '{q}'")));
        }
        Ok(())
    }
    fn signature(item: &Item) -> bool {
        matches!(item.kind, Kind::Static | Kind::Fn)
            && item.source == Source::Ordinary
            && item.body.is_none()
    }
    pub(super) fn collect_scope(
        &mut self,
        scope: &str,
        items: &[Item],
        file: usize,
        trusted: bool,
    ) -> Result<()> {
        for item in items {
            let k = item.kind;
            let d = Decl {
                scope: scope.to_owned(),
                file,
                item: Rc::new(item.clone()),
                signature: None,
                trusted,
            };
            if k == Kind::Cases {
                if !self
                    .defs
                    .get(scope)
                    .is_some_and(|d| matches!(d.item.kind, Kind::Type | Kind::Case))
                    || self.branches.insert(scope.to_owned(), vec![]).is_some()
                {
                    return Err(d.error("invalid_cases", "cases must belong to exactly one type"));
                }
                self.collect_scope(scope, &item.members, file, trusted)?;
                continue;
            }
            if matches!(k, Kind::AsSuper | Kind::Refines) {
                if self.field_rules.contains_key(scope) {
                    return Err(d.error("invalid_projection", "only one field rule is allowed"));
                }
                self.field_rules.insert(scope.into(), d);
                continue;
            }
            if k == Kind::Assertion {
                self.assertions.push(d);
                continue;
            }
            if item.source == Source::Extern
                && self.assembly.as_ref().is_none_or(|a| a.host != scope)
            {
                return Err(d.error(
                    "platform_host",
                    "extern fn requires the selected platform's private host module",
                ));
            }
            if item.source == Source::Primitive
                && (!trusted
                    || !(scope == "builtin"
                        || scope.starts_with("builtin.")
                        || scope == "numeric"
                        || scope.starts_with("numeric.")))
            {
                return Err(d.error(
                    "unknown_primitive",
                    "only registered builtins may introduce primitives",
                ));
            }
            let mut short = local_name(item);
            if instance(k) && has_container_member(items, &short) {
                short = format!("#instance:{short}");
            }
            let q = join(scope, &short);
            if k == Kind::Operator && matches!(item.name.node.as_str(), "<:" | "~=" | "~~") {
                return Err(d.error("reserved_operator", "cannot rebind a fixed operator"));
            }
            if let Some(prev) = self.defs.get_mut(&q) {
                if prev.signature.is_none()
                    && Self::signature(&prev.item) != Self::signature(item)
                    && item.source == Source::Ordinary
                    && prev.item.source == Source::Ordinary
                    && matches!(item.kind, Kind::Fn | Kind::Static)
                    && matches!(prev.item.kind, Kind::Fn | Kind::Static)
                {
                    if Self::signature(item) {
                        prev.signature = Some((file, d.item));
                    } else {
                        prev.signature =
                            Some((prev.file, std::mem::replace(&mut prev.item, d.item)));
                        prev.file = file;
                    }
                    let s = prev.contract();
                    let b = &prev.item;
                    if b.public != s.public || b.open != s.open || b.levels.len() != s.levels.len()
                    {
                        return Err(prev.error(
                            "incompatible_signature",
                            format!("definition of '{q}' disagrees with its signature"),
                        ));
                    }
                    continue;
                }
                return Err(d.error("duplicate_name", format!("duplicate declaration '{q}'")));
            }
            if k == Kind::Case {
                self.branches.get_mut(scope).unwrap().push(q.clone());
            }
            self.children
                .entry(scope.into())
                .or_default()
                .push(q.clone());
            self.defs.insert(q.clone(), d);
            if container(k) {
                self.collect_scope(&q, &item.members, file, trusted)?;
            }
        }
        Ok(())
    }
    // An import binds a module in this scope. Only a single-file entry
    // has a different internal root from its source name.
    pub(super) fn binding(&self, q: String, d: &Decl) -> String {
        if d.item.kind != Kind::Import {
            return q;
        }
        let name = &d.item.name.node;
        if let Some(a) = &self.assembly
            && !d.trusted
        {
            return a.imports[d.file]
                .get(name)
                .cloned()
                .unwrap_or_else(|| name.clone());
        }
        if !self.is_file(name) && self.single.as_ref() == Some(name) {
            "#root".into()
        } else {
            name.clone()
        }
    }
    pub(super) fn check_local(&self, mut scope: &str, name: &str, span: Span) -> Result<()> {
        while !scope.is_empty() {
            if let Some(owner) = self.defs.get(scope)
                && matches!(owner.item.kind, Kind::Type | Kind::Case)
            {
                if name == owner.item.name.node {
                    return Err(error(
                        span,
                        "receiver_shadow",
                        "a binding hides its enclosing type",
                    ));
                }
                break;
            }
            scope = outer(scope);
        }
        Ok(())
    }

    pub fn resolve(&self, scope: &str, n: &str) -> Option<String> {
        // Sugar is hygienic, even under a local binding named task.
        if let Some(function) = n.strip_prefix("#Task.") {
            return Some(format!("task.Task.{function}"));
        }
        let mut path = scope;
        loop {
            let candidate = join(path, n);
            if let Some(d) = self.defs.get(&candidate)
                && !instance(d.item.kind)
                && !(d.item.kind.is_associated_value()
                    && self
                        .defs
                        .get(path)
                        .is_some_and(|owner| matches!(owner.item.kind, Kind::Type | Kind::Case)))
            {
                return Some(self.binding(candidate, d));
            }
            // The embedded modules are assembled independently. Names
            // at the client's root cannot change their dependencies.
            if path.is_empty() || self.is_file(path) {
                break;
            }
            path = outer(path);
        }
        let builtin = join("builtin", n);
        self.defs
            .get(&builtin)
            .filter(|d| d.item.public.is_some() || d.item.kind == Kind::Operator)
            .map(|_| builtin)
    }
    pub fn visible(&self, q: &str, scope: &str) -> bool {
        let Some(decl) = self.defs.get(q) else {
            return false;
        };
        let region = match &decl.item.public {
            Some(s) if s.is_empty() => return true,
            Some(s) => s,
            None if matches!(decl.item.kind, Kind::Case) => return true,
            None if decl.item.kind == Kind::Field
                && self
                    .defs
                    .get(&decl.scope)
                    .is_some_and(|p| p.item.public.is_none()) =>
            {
                let mut path = decl.scope.as_str();
                while self
                    .defs
                    .get(path)
                    .is_some_and(|d| matches!(d.item.kind, Kind::Type | Kind::Case))
                {
                    path = outer(path);
                }
                path
            }
            None => &decl.scope,
        };
        let effective = if decl.item.public.is_some()
            && self.assembly.is_some()
            && let Some((package, _)) = decl.scope.split_once("::")
        {
            format!("{package}::{region}")
        } else if decl.item.public.is_some()
            && !region.is_empty()
            && self.files.contains("#root")
            && !self.is_file(region.split('.').next().unwrap())
        {
            join("#root", region)
        } else {
            region.to_owned()
        };
        effective.is_empty() || scope == effective || scope.starts_with(&format!("{effective}."))
    }
    pub fn children_of(&self, q: &str) -> impl Iterator<Item = &String> {
        self.children.get(q).into_iter().flatten()
    }
}
