//! Next-edition platform projects. Select and read a source snapshot once,
//! check the complete graph, then link it to an explicit provider.
pub mod audit;
pub mod cabi;
pub mod console;
mod git;
mod manifest;
mod provider;
mod registry;
#[cfg(unix)]
pub mod worker;

use crate::{CheckFailure, check::problem_diagnostic, diagnostics::diagnostics_for_parse_errors};
pub use cabi::{CAbiArtifacts, CAbiBuild};
use sporec_diagnostics::{Diagnostic, Severity, SourceFile};
pub use sporec_exec::platform::{
    Abi, BigInt, Bindings, Closing, DataValue, Handle, Lease, Operation, Progress, Resources,
    Signature, StaleHandle, Wake,
};
use sporec_interp::platform::Linked;
pub use sporec_interp::platform::{Instance, InstanceState};
use sporec_typeck::platform::{self, Assembly, CheckedImage};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub root: PathBuf,
    pub package: String,
    pub version: String,
    pub module: String,
    pub target: String,
}

impl Origin {
    pub fn matches_logical(&self, other: &Self) -> bool {
        self.package == other.package
            && self.version == other.version
            && self.module == other.module
            && self.target == other.target
    }
}

/// A closed, offline-validated graph, before elaboration. Only the resolver
/// can construct one, so an import map cannot be detached from its sources.
#[derive(Clone)]
pub struct Snapshot {
    #[cfg(unix)]
    platform_archive: Option<String>,
    name: String,
    manifests: Vec<String>,
    origin: Box<Origin>,
    provider: Option<Box<provider::Provider>>,
    cabi_build: Option<Box<CAbiBuild>>,
    #[cfg(unix)]
    worker: Option<std::rc::Rc<worker::Bundle>>,
    pub(crate) names: Vec<String>,
    pub(crate) sources: Vec<SourceFile>,
    #[cfg(feature = "native")]
    pub(crate) manifest_key: blake3::Hash,
    assembly: Box<Assembly>,
}

pub struct Checked {
    name: String,
    origin: Origin,
    provider: Option<Box<provider::Provider>>,
    cabi_build: Option<Box<CAbiBuild>>,
    #[cfg(unix)]
    worker: Option<std::rc::Rc<worker::Bundle>>,
    pub sources: Vec<SourceFile>,
    checked: CheckedImage,
    pub warnings: Vec<Diagnostic>,
}

pub struct Program<S> {
    pub name: String,
    pub sources: Vec<SourceFile>,
    pub warnings: Vec<Diagnostic>,
    linked: Linked<S>,
}

pub use manifest::{
    CheckedScript, Publication, Publish, ResolvedScript, is_inline_script, preview, preview_script,
    publish, script_packages, why, why_script,
};
pub use registry::{SearchResult, Tool, search};

#[derive(Debug, Clone, Copy)]
pub enum Resolution {
    Sync { locked: bool },
    Update,
}

impl Resolution {
    pub fn command(self) -> Packages<'static> {
        match self {
            Self::Sync { locked: false } => Packages::Sync,
            Self::Sync { locked: true } => Packages::Fetch { locked: true },
            Self::Update => Packages::Update,
        }
    }
}

#[derive(Default, serde::Serialize)]
pub struct UpdatePlan {
    pub lock_changed: bool,
    pub changes: Vec<VersionChange>,
}

#[derive(serde::Serialize)]
pub struct VersionChange {
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(serde::Serialize)]
pub struct Explanation {
    pub name: String,
    pub version: String,
    pub edges: Vec<DependencyEdge>,
}

#[derive(serde::Serialize)]
pub struct DependencyEdge {
    pub from: String,
    pub to: String,
    pub requirement: String,
}

#[derive(Debug, Clone)]
pub enum Packages<'a> {
    Fetch { locked: bool },
    Sync,
    Update,
    Add(&'a str),
    Remove(&'a str),
}

/// Only explicit package commands may consult the index or write project state.
pub fn packages(root: &Path, command: Packages<'_>) -> Result<(), String> {
    manifest::resolve(root, Some(command)).map(|_| ())
}

impl Snapshot {
    pub fn load(root: &Path) -> Result<Self, CheckFailure> {
        manifest::resolve(root, None).map_err(CheckFailure::Message)
    }

    /// Resolve a standalone tool without consulting the invoking project.
    pub fn tool(target: &str, fetch: bool) -> Result<(Self, Tool), CheckFailure> {
        registry::tool(target, fetch)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn check_fill(mut self, id: &str, expression: &str) -> Result<crate::Fill, CheckFailure> {
        let (sources, index, edit) = crate::holes::prepare(self.clone().check(), id, expression)?;
        if !self.names[index].starts_with(&format!("{}::", self.name)) {
            return Err(CheckFailure::Message("cannot fill a dependency".into()));
        }
        self.sources = sources;
        self.check()?;
        Ok(edit)
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn is_platform_only(&self) -> bool {
        self.assembly.entry.is_none()
    }

    pub fn cabi_build(&self) -> Option<&CAbiBuild> {
        self.cabi_build.as_deref()
    }

    /// Checking parses and elaborates every module, including the private
    /// host declarations. Neither checking nor linking executes host code.
    pub fn check(self) -> Result<Checked, CheckFailure> {
        self.check_with(None)
    }
    pub(crate) fn check_with(
        self,
        session: Option<&mut crate::CheckSession>,
    ) -> Result<Checked, CheckFailure> {
        let Snapshot {
            name,
            manifests,
            origin,
            provider,
            cabi_build,
            #[cfg(unix)]
            worker,
            names,
            sources,
            assembly,
            ..
        } = self;
        let mut modules = vec![];
        let mut diagnostics = vec![];
        for source in &sources {
            match sporec_parser::parse(source.contents()) {
                Ok(module) => modules.push(module),
                Err(e) => diagnostics.extend(diagnostics_for_parse_errors(source, &[e])),
            }
        }
        if !diagnostics.is_empty() {
            return Err(CheckFailure::Diagnostics {
                sources,
                diagnostics,
            });
        }
        let result = match session {
            Some(cache) => cache.check_platform(&names, &modules, *assembly),
            None => platform::check(&names, &modules, *assembly),
        };
        let (checked, warnings) = match result {
            Ok(result) => result,
            Err(problem) => return Err(crate::holes::type_failure(sources, &manifests, problem)),
        };
        #[cfg(unix)]
        if let Some(bundle) = &worker {
            bundle
                .bindings()
                .and_then(|b| b.validate(&checked))
                .map_err(CheckFailure::Message)?;
        }
        let warnings = warnings
            .into_iter()
            .map(|p| problem_diagnostic(&sources, p, Severity::Warning))
            .collect();
        Ok(Checked {
            name,
            origin: *origin,
            provider,
            cabi_build,
            #[cfg(unix)]
            worker,
            sources,
            checked,
            warnings,
        })
    }
}

impl Checked {
    pub fn load(root: &Path) -> Result<Self, CheckFailure> {
        Snapshot::load(root)?.check()
    }

    pub fn check_fill(
        root: &Path,
        id: &str,
        expression: &str,
    ) -> Result<crate::Fill, CheckFailure> {
        Snapshot::load(root)?.check_fill(id, expression)
    }

    pub fn tool(target: &str, fetch: bool) -> Result<(Self, Tool), CheckFailure> {
        let (snapshot, tool) = Snapshot::tool(target, fetch)?;
        Ok((snapshot.check()?, tool))
    }

    #[cfg(feature = "native")]
    pub fn native<S>(
        &self,
        bindings: &Bindings<S>,
        entry: spore_rt::aot::Entry,
    ) -> Result<sporec_codegen::aot::Program, String> {
        if self.is_platform_only() {
            return Err(
                "cannot compile a standalone platform package without an application entry".into(),
            );
        }
        bindings.validate(&self.checked)?;
        sporec_codegen::aot::project(&self.checked, entry)
    }

    fn suite(&self) -> crate::check::Suite<'_> {
        crate::check::Suite::new(self.checked.image(), &format!("{}::", self.name))
    }

    pub fn tests(&self) -> Vec<(String, Result<bool, String>)> {
        self.suite().interpret()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn is_platform_only(&self) -> bool {
        !self.checked.has_entry()
    }

    pub fn cabi_build(&self) -> Option<&CAbiBuild> {
        self.cabi_build.as_deref()
    }

    pub fn emit_cabi_artifacts(
        &self,
        override_out_dir: Option<&Path>,
    ) -> Result<CAbiArtifacts, String> {
        let spec = self
            .cabi_build
            .as_deref()
            .ok_or_else(|| format!("project '{}' does not configure C ABI output", self.name))?;
        cabi::write_artifacts(self, spec, override_out_dir)
    }

    pub fn operations(&self) -> &BTreeMap<String, Signature> {
        self.checked.operations()
    }

    pub fn exports(&self) -> &BTreeMap<String, Signature> {
        self.checked.exports()
    }

    pub fn link<S>(
        self,
        provider: &Origin,
        bindings: Bindings<S>,
    ) -> Result<Program<S>, CheckFailure> {
        if self.is_platform_only() {
            return Err(CheckFailure::Message(
                "cannot link a standalone platform package without an application entry".into(),
            ));
        }
        if provider != &self.origin {
            return Err(CheckFailure::Message(format!(
                "wrong platform source or target, expected {:?}, found {provider:?}",
                self.origin
            )));
        }
        let linked = Linked::link(self.checked, bindings).map_err(CheckFailure::Message)?;
        Ok(Program {
            name: self.name,
            sources: self.sources,
            warnings: self.warnings,
            linked,
        })
    }
}

impl<S> Program<S> {
    pub fn instantiate(&self, state: S) -> Result<Instance<'_, S>, String> {
        self.linked.instantiate(state)
    }
}
