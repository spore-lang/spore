//! Next-edition platform projects. Select and read a source snapshot once,
//! check the complete graph, then link it to an explicit Rust provider.
pub mod console;
mod git;
mod manifest;
mod registry;

use crate::{CheckFailure, check::problem_diagnostic, diagnostics::diagnostics_for_parse_errors};
use sporec_codegen::platform::Linked;
pub use sporec_codegen::platform::{
    Abi, BigInt, Bindings, Closing, DataValue, Handle, Instance, Lease, Operation, Progress,
    Resources, Signature, StaleHandle, Wake,
};
use sporec_diagnostics::{Diagnostic, Severity, SourceFile};
use sporec_typeck::platform::{self, Assembly, CheckedImage};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub root: PathBuf,
    pub package: String,
    pub version: String,
    pub module: String,
    pub target: String,
}

#[derive(Clone)]
struct Snapshot {
    name: String,
    manifests: Vec<String>,
    origin: Origin,
    names: Vec<String>,
    sources: Vec<SourceFile>,
    assembly: Assembly,
}

pub struct Checked {
    name: String,
    origin: Origin,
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

pub use manifest::{preview, why};
pub use registry::Tool;

#[derive(serde::Serialize)]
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

pub enum Packages<'a> {
    Fetch { locked: bool },
    Update,
    Add(&'a str),
}

/// Only explicit package commands may consult the index or write project state.
pub fn packages(root: &Path, command: Packages<'_>) -> Result<(), String> {
    manifest::resolve(root, Some(command)).map(|_| ())
}

impl Checked {
    /// Checking parses and elaborates every module, including the private
    /// host declarations. Neither checking nor linking executes host code.
    pub fn load(root: &Path) -> Result<Self, CheckFailure> {
        Self::check(manifest::resolve(root, None).map_err(CheckFailure::Message)?)
    }

    /// Resolve a standalone tool without consulting the invoking project.
    pub fn tool(target: &str, fetch: bool) -> Result<(Self, Tool), CheckFailure> {
        registry::tool(target, fetch)
    }

    pub fn check_fill(
        root: &Path,
        id: &str,
        expression: &str,
    ) -> Result<crate::Fill, CheckFailure> {
        let mut snapshot = manifest::resolve(root, None).map_err(CheckFailure::Message)?;
        let (sources, index, edit) =
            crate::holes::prepare(Self::check(snapshot.clone()), id, expression)?;
        if !snapshot.names[index].starts_with(&format!("{}::", snapshot.name)) {
            return Err(CheckFailure::Message("cannot fill a dependency".into()));
        }
        snapshot.sources = sources;
        Self::check(snapshot)?;
        Ok(edit)
    }

    #[cfg(feature = "native")]
    pub fn native<S>(
        &self,
        bindings: &Bindings<S>,
        entry: spore_rt::aot::Entry,
    ) -> Result<sporec_codegen::aot::Program, String> {
        bindings.validate(&self.checked)?;
        sporec_codegen::aot::project(&self.checked, entry)
    }

    fn check(snapshot: Snapshot) -> Result<Self, CheckFailure> {
        let Snapshot {
            name,
            manifests,
            origin,
            names,
            sources,
            assembly,
        } = snapshot;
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
        let (checked, warnings) = match platform::check(&names, &modules, assembly) {
            Ok(result) => result,
            Err(problem) => return Err(crate::holes::type_failure(sources, &manifests, problem)),
        };
        let warnings = warnings
            .into_iter()
            .map(|p| problem_diagnostic(&sources, p, Severity::Warning))
            .collect();
        Ok(Self {
            name,
            origin,
            sources,
            checked,
            warnings,
        })
    }

    pub fn tests(&self) -> Vec<(String, Result<bool, String>)> {
        crate::check::tests(self.checked.image(), &format!("{}::", self.name))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn link<S>(
        self,
        provider: &Origin,
        bindings: Bindings<S>,
    ) -> Result<Program<S>, CheckFailure> {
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
