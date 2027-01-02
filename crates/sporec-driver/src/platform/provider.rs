//! A caller-selected Spore provider. Its imports are a closed, separate map:
//! it can construct the operation record but cannot import its own clients.
use super::*;
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write, rc::Rc};

const PORTS: &str = "#provider::ports";
const IMPL: &str = "#provider::implementation";
const LINK: &str = "#provider::link";
const SINK: &str = "#provider::stdout";
pub(super) const WRITE_SOME: &str = "stdout.write_some";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    provider: Selection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    platform: Local,
    target: String,
    source: PathBuf,
    factory: String,
    inputs: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Local {
    path: PathBuf,
}

#[derive(Clone)]
pub(super) struct Provider {
    pub declarations: SourceFile,
    pub sites: BTreeMap<String, sporec_typeck::core::TrustSite>,
    pub source: String,
    pub factory: String,
}

// Project only the closed, checked ABI. Never paste source type expressions
// (or unchecked profile strings) into the private provider namespace.
fn uses_float(abi: &Abi) -> bool {
    match abi {
        Abi::Float => true,
        Abi::Option(inner) | Abi::HandleResult(inner) => uses_float(inner),
        _ => false,
    }
}

fn spelling(abi: &Abi) -> String {
    match abi {
        Abi::Unit => "Unit",
        Abi::Bool => "Bool",
        Abi::Int => "Int",
        Abi::Float => "numeric.F64",
        Abi::Str => "Str",
        Abi::Strings => "List[Str]",
        Abi::Bytes => "List[Byte]",
        Abi::Handle => "HostHandle",
        Abi::Option(ty) => return format!("Option[{}]", spelling(ty)),
        Abi::HandleResult(ty) => return format!("HandleResult[{}]", spelling(ty)),
    }
    .into()
}

fn project(ops: &BTreeMap<String, Signature>) -> (String, String, String) {
    let needs_numeric = ops
        .values()
        .any(|sig| sig.inputs.iter().any(uses_float) || uses_float(&sig.result));
    let mut record = if needs_numeric {
        String::from("import numeric;\npub type Provider {\n")
    } else {
        String::from("pub type Provider {\n")
    };
    let mut alias = String::from("binding");
    while ops.contains_key(&alias) {
        alias.push('_');
    }
    let mut functions = if needs_numeric {
        format!("import numeric;\nimport {alias};\n")
    } else {
        format!("import {alias};\n")
    };
    for (name, signature) in ops {
        let args: Vec<_> = signature.inputs.iter().map(spelling).collect();
        let result = spelling(&signature.result);
        let ty = match args.as_slice() {
            [one] => one.clone(),
            _ => format!("({})", args.join(", ")),
        };
        writeln!(record, "pub field {name}: {ty} ~> {result};").unwrap();
        let names: Vec<_> = (0..args.len()).map(|i| format!("arg{i}")).collect();
        let params = names
            .iter()
            .zip(args)
            .map(|(n, t)| format!("{n}: {t}"))
            .collect::<Vec<_>>()
            .join(", ");
        let values = names.join(", ");
        writeln!(
            functions,
            "pub fn {name}({params}) ~> {result} {{ {alias}.instance.{name}({values}) }}"
        )
        .unwrap();
    }
    record.push_str("}\n");
    (record, functions, alias)
}

impl Snapshot {
    #[cfg(unix)]
    pub fn worker(&self) -> Option<&worker::Bundle> {
        self.worker.as_deref()
    }

    pub fn has_provider(&self) -> bool {
        self.provider.is_some()
    }

    fn private_module(&mut self, name: &str, source: SourceFile, imports: &[(&str, &str)]) {
        self.names.push(name.into());
        self.sources.push(source);
        self.assembly.imports.push(Rc::new(
            imports
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ));
    }

    /// Only an explicit launcher argument selects a profile. A package cannot
    /// opt itself in by shipping a host.toml next to its manifest.
    pub fn with_host(mut self, path: &Path) -> Result<Self, CheckFailure> {
        let fail = CheckFailure::Message;
        if self.is_platform_only() {
            return Err(fail("--host requires an application project".into()));
        }
        #[cfg(unix)]
        {
            if self.has_provider() || self.worker.is_some() {
                return Err(fail("provider already selected".into()));
            }
            if let Some(hash) = path.to_str().and_then(|p| p.strip_prefix("sha256:")) {
                let bundle =
                    worker::Bundle::select(hash, &self.origin, self.platform_archive.as_deref())
                        .map_err(fail)?;
                self.worker = Some(Rc::new(bundle));
                return Ok(self);
            }
        }
        let base = path.parent().unwrap_or(Path::new("."));
        let text = manifest::read(path).map_err(fail)?;
        let Profile { provider: p } = toml::from_str(&text).map_err(|e| {
            fail(format!(
                "invalid provider profile '{}': {e}",
                path.display()
            ))
        })?;
        if self.has_provider()
            || p.target != self.origin.target
            || manifest::canonical(&base.join(p.platform.path)).map_err(fail)? != self.origin.root
        {
            return Err(fail("provider platform source or target mismatch".into()));
        }
        if !manifest::identifier(&p.factory)
            || p.inputs
                != BTreeMap::from([(
                    "out".into(),
                    BTreeMap::from([("write_some".into(), WRITE_SOME.into())]),
                )])
        {
            return Err(fail(
                "expected a provider factory and only out.write_some = stdout.write_some".into(),
            ));
        }
        // Validate the original declarations in their own resolution context
        // before deriving the record. The final graph is checked again with
        // ordinary Spore rules, including purity of the factory and field types.
        let checked = self.clone().check()?.checked;
        if checked.exports() != &BTreeMap::from([("run".into(), Signature::runtime([], Abi::Int))])
        {
            return Err(fail(
                "stdout provider requires exactly run: () ~> Int".into(),
            ));
        }
        let (record, functions, alias) = project(checked.operations());
        let index = self.names.iter().position(|n| n == checked.host()).unwrap();
        let file = manifest::canonical(&base.join(p.source)).map_err(fail)?;
        let implementation = SourceFile::new(
            file.display().to_string(),
            manifest::read(&file).map_err(fail)?,
        );
        let link = format!(
            "import ports; import implementation; import sink;\n\
             pub static instance: ports.Provider = implementation.{}(implementation.Output {{ write_some: sink.write_some }});\n",
            p.factory
        );
        self.private_module(PORTS, SourceFile::new("<provider ports>", record), &[]);
        self.private_module(IMPL, implementation, &[("ports", PORTS)]);
        self.private_module(
            LINK,
            SourceFile::new("<provider link>", link),
            &[("implementation", IMPL), ("ports", PORTS), ("sink", SINK)],
        );
        self.private_module(
            SINK,
            SourceFile::new(
                "<stdout>",
                "pub extern fn write_some(bytes: List[Byte], offset: Int) ~> Int;",
            ),
            &[],
        );
        self.assembly.host = SINK.into();
        self.assembly.imports[index] = Rc::new(BTreeMap::from([(alias, LINK.into())]));
        let declarations = std::mem::replace(
            &mut self.sources[index],
            SourceFile::new("<provider exports>", functions),
        );
        #[cfg(feature = "native")]
        {
            let mut hash = blake3::Hasher::new_keyed(self.manifest_key.as_bytes());
            hash.update(declarations.contents().as_bytes());
            self.manifest_key = hash.finalize();
        }
        let sites = checked
            .into_image()
            .trust
            .into_iter()
            .filter(|(_, site)| site.file == index)
            .collect();
        self.provider = Some(Box::new(Provider {
            declarations,
            sites,
            source: file.display().to_string(),
            factory: p.factory,
        }));
        Ok(self)
    }
}

impl Checked {
    #[cfg(unix)]
    pub fn worker(&self) -> Option<&worker::Bundle> {
        self.worker.as_deref()
    }

    pub fn has_provider(&self) -> bool {
        self.provider.is_some()
    }
}
