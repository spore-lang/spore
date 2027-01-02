//! Link a checked application to one platform. Package resolution supplies
//! unambiguous module identities, never source text or injected definitions.
use super::*;

#[derive(Clone)]
pub struct Assembly {
    /// Per file, map a source import to its package-qualified module.
    pub imports: Vec<Rc<BTreeMap<String, String>>>,
    pub entry: Option<String>,
    pub adapter: String,
    pub host: String,
}

/// The prototype exchanges closed data across the native boundary. The
/// App argument itself stays in Spore and can contain arbitrary closures.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum Abi {
    Unit,
    Bool,
    Int,
    Float,
    Str,
    Strings,
    /// A contiguous, length-delimited encoding of the standard `List[Byte]`.
    Bytes,
    Handle,
    Option(Box<Abi>),
    HandleResult(Box<Abi>),
}

impl Abi {
    pub fn contains_handle(&self) -> bool {
        match self {
            Self::Handle => true,
            Self::Option(inner) | Self::HandleResult(inner) => inner.contains_handle(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Signature {
    pub inputs: Vec<Abi>,
    pub result: Abi,
    pub runtime: bool,
}

impl Signature {
    pub fn runtime(inputs: impl Into<Vec<Abi>>, result: Abi) -> Self {
        Self {
            inputs: inputs.into(),
            result,
            runtime: true,
        }
    }
}

/// Code, module identity and both directions of the ABI come from the
/// same elaboration. A linker cannot swap in another program's interface.
pub struct CheckedImage {
    image: Image,
    host: String,
    operations: BTreeMap<String, Signature>,
    exports: BTreeMap<String, Signature>,
}

impl CheckedImage {
    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn operations(&self) -> &BTreeMap<String, Signature> {
        &self.operations
    }
    pub fn exports(&self) -> &BTreeMap<String, Signature> {
        &self.exports
    }
    pub fn has_entry(&self) -> bool {
        self.image.definitions.contains_key(CONNECTION)
    }
    pub fn image(&self) -> &Image {
        &self.image
    }
    pub fn into_image(self) -> Image {
        self.image
    }
}

/// Internal demand root. This name cannot be written in a source module.
pub const CONNECTION: &str = "#platform-connect";

pub(super) fn check_host_module(module: &ast::Module) -> Result<()> {
    for d in &module.items {
        // Imported types do not become native operations. The host file
        // needs only explicit standard modules outside the prelude.
        if d.kind == Kind::Import && matches!(d.name.node.as_str(), "os" | "numeric") {
            continue;
        }
        if d.kind != Kind::Fn
            || !matches!(d.source, Source::Ordinary | Source::Extern)
            || d.body.is_some()
            || d.public.as_deref() != Some("")
            || !d.levels.is_empty()
            || !d.generics.is_empty()
            || d.erased
        {
            return Err(error(
                d.name.span,
                "platform_host",
                "the selected host module accepts only public, monomorphic runtime function signatures",
            ));
        }
    }
    Ok(())
}

pub fn check(
    names: &[String],
    modules: &[ast::Module],
    assembly: Assembly,
) -> Result<(CheckedImage, Vec<Problem>)> {
    check_with(names, modules, assembly, None)
}

impl CheckSession {
    /// Check the next application snapshot, including its platform contracts.
    pub fn check_platform(
        &mut self,
        names: &[String],
        modules: &[ast::Module],
        assembly: Assembly,
    ) -> Result<(CheckedImage, Vec<Problem>)> {
        self.commit(|next| check_with(names, modules, assembly, Some(next)))
    }
}

fn check_with(
    names: &[String],
    modules: &[ast::Module],
    assembly: Assembly,
    session: Option<&mut CheckSession>,
) -> Result<(CheckedImage, Vec<Problem>)> {
    let invalid = |message: &str| error(Span::new(0, 0), "platform_contract", message);
    if names.len() != modules.len()
        || names.len() != assembly.imports.len()
        || !names.contains(&assembly.host)
        || names.iter().any(|n| !n.contains("::"))
    {
        return Err(invalid("incomplete platform module identities"));
    }
    let host = assembly.host.clone();
    let entry = assembly.entry.clone();
    let adapter = assembly.adapter.clone();
    let world = World::assemble(modules, names, Some(assembly))?;
    let mut checker = elaborate_with(world, session, false)?;
    checker.module = host.clone();
    let mut operations = BTreeMap::new();
    for q in checker.world.children_of(&host) {
        let d = &checker.world.defs[q];
        if d.item.kind == Kind::Import {
            continue;
        }
        let ty = &checker.report.signatures[q];
        let signature = checker.external_signature(d, ty)?;
        if !signature.runtime {
            return Err(d.error(
                "platform_host",
                "a native operation must use a runtime arrow",
            ));
        }
        operations.insert(d.item.name.node.clone(), signature);
    }
    // The implicit call may unfold the adapter's own aliases, not those
    // of the application or a third module that supplied an abstract type.
    checker.module = checker.world.module(world::outer(&adapter)).to_owned();
    let definition = |q: &str| {
        let decl = checker
            .world
            .defs
            .get(q)
            .ok_or_else(|| invalid(&format!("missing platform binding '{q}'")))?;
        let def = checker
            .report
            .image
            .definitions
            .get(q)
            .filter(|d| d.levels.is_empty() && !decl.item.erased)
            .ok_or_else(|| {
                decl.error(
                    "platform_contract",
                    format!("'{q}' needs a concrete definition"),
                )
            })?;
        Ok((decl, &def.ty))
    };
    let (connect, ty) = definition(&adapter)?;
    let bad_connect = || {
        connect.error(
            "platform_contract",
            "expected a pure connect(app: App) -> Exports function",
        )
    };
    let shape = checker.whnf(ty);
    let Some(([input], purity, result)) = shape.function() else {
        return Err(bad_connect());
    };
    if connect.item.kind != Kind::Fn
        || !purity.is_pure()
        || input.erased
        || input.upper
        || result.contains(&input.key)
    {
        return Err(bad_connect());
    }
    let exports = checker.export_fields(connect, result)?;
    if let Some(entry) = entry {
        let (decl, ty) = definition(&entry)?;
        let app = decl.clone();
        let value = Value::new(T::global(&entry), ty.clone());
        let site = Rc::new(ast::Located {
            span: app.span(),
            node: Term::Name(app.item.name.node.clone(), vec![]),
        });
        // Checking subtyping alone would lose the actual coercion for e.g.
        // an entry returning a wrapper with an `as super` projection.
        let argument = checker
            .expect(&Env::at(&app), value, &input.ty, &site)
            .map_err(|e| app.error("platform_entry", format!("entry '{entry}': {}", e.message)))?;
        argument.flow.pure(site.span).map_err(|e| e.at(app.file))?;
        // Use one ordinary, closed call as the root for runtime demand. Its
        // argument can be private and all exported callbacks remain reachable.
        checker.report.image.definitions.insert(
            CONNECTION.into(),
            core::Definition {
                body: T::global(&adapter).call(vec![argument.term]),
                levels: vec![],
                ty: result.clone(),
            },
        );
    }
    Ok((
        CheckedImage {
            image: checker.report.image,
            host,
            operations,
            exports,
        },
        checker.report.warnings,
    ))
}

impl Checker {
    fn export_fields(&self, connect: &Decl, ty: &T) -> Result<BTreeMap<String, Signature>> {
        let invalid = || {
            connect.error(
                "platform_exports",
                "expected a record with public callable export fields",
            )
        };
        let result = self.whnf(ty);
        let Nominal(q, args) = &*result else {
            return Err(invalid());
        };
        let record = self.world.defs.get(q).ok_or_else(invalid)?;
        if record.item.kind != Kind::Type
            || !args.is_empty()
            || record.item.parent.is_some()
            || self.world.branches.contains_key(q)
        {
            return Err(invalid());
        }
        let mut exports = BTreeMap::new();
        for name in self.world.children_of(q) {
            let d = &self.world.defs[name];
            if d.item.kind != Kind::Field || d.item.public.as_deref() != Some("") {
                continue;
            }
            let ty = self
                .report
                .image
                .field_types
                .get(q)
                .and_then(|fields| fields.get(&d.item.name.node))
                .ok_or_else(invalid)?;
            exports.insert(d.item.name.node.clone(), self.external_signature(d, ty)?);
        }
        if exports.is_empty() {
            return Err(invalid());
        }
        Ok(exports)
    }

    fn abi_type(&self, d: &Decl, ty: &T) -> Result<Abi> {
        let unsupported = || d.error("platform_abi", format!("unsupported native signature {ty}"));
        match &*self.whnf(ty) {
            Nominal(n, args) if args.is_empty() => match n.as_str() {
                "builtin.Unit" => Ok(Abi::Unit),
                "builtin.Bool" => Ok(Abi::Bool),
                "builtin.Int" => Ok(Abi::Int),
                "numeric.F64" => Ok(Abi::Float),
                "builtin.Str" => Ok(Abi::Str),
                "builtin.HostHandle" => Ok(Abi::Handle),
                _ => Err(unsupported()),
            },
            Nominal(n, args) if n == "builtin.List" && args.len() == 1 => {
                let element = self.whnf(&args[0]);
                if element == T::builtin("Str") {
                    Ok(Abi::Strings)
                } else if element == self.whnf(&T::global("builtin.Byte")) {
                    Ok(Abi::Bytes)
                } else {
                    Err(unsupported())
                }
            }
            Nominal(n, args) if n == "builtin.Option" && args.len() == 1 => {
                Ok(Abi::Option(Box::new(self.abi_type(d, &args[0])?)))
            }
            _ => Err(unsupported()),
        }
    }

    fn external_signature(&self, d: &Decl, ty: &T) -> Result<Signature> {
        let unsupported = || d.error("platform_abi", format!("unsupported native signature {ty}"));
        let shape = self.whnf(ty);
        let (inputs, purity, result) = shape.function().ok_or_else(unsupported)?;
        if inputs.iter().any(|p| p.erased || p.upper) || !(purity.is_runtime() || purity.is_pure())
        {
            return Err(unsupported());
        }
        let inputs = inputs
            .iter()
            .map(|p| self.abi_type(d, &p.ty))
            .collect::<Result<Vec<_>>>()?;
        let result = match &*self.whnf(result) {
            Nominal(n, args) if n == "builtin.HandleResult" && args.len() == 1 => {
                Abi::HandleResult(Box::new(self.abi_type(d, &args[0])?))
            }
            _ => self.abi_type(d, result)?,
        };
        // A host operation that uses a resource must be able to report a
        // stale token as ordinary data. Exports can handle that case in Spore.
        if d.item.kind == Kind::Fn
            && inputs.iter().any(Abi::contains_handle)
            && !matches!(result, Abi::HandleResult(_))
        {
            return Err(d.error(
                "platform_abi",
                "operations on HostHandle must return HandleResult",
            ));
        }
        Ok(Signature {
            inputs,
            runtime: purity.is_runtime(),
            result,
        })
    }
}
