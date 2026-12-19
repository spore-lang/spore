//! Next-edition platform projects. Select and read a source snapshot once,
//! check the complete graph, then link it to an explicit Rust provider.
mod git;
mod manifest;

use crate::{CheckFailure, check::problem_diagnostic, diagnostics::diagnostics_for_parse_errors};
use serde::{Deserialize, Serialize};
use sporec_codegen::platform::Linked;
pub use sporec_codegen::platform::{
    Abi, BigInt, Bindings, Closing, DataValue, Handle, Instance, Lease, Operation, Progress,
    Resources, Signature, StaleHandle, Wake,
};
use sporec_diagnostics::{Diagnostic, Severity, SourceFile};
use sporec_typeck::platform::{self, Assembly, CheckedImage};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    #[serde(skip)]
    pub root: PathBuf,
    pub package: String,
    pub version: String,
    pub module: String,
    pub target: String,
}

struct Snapshot {
    name: String,
    origin: Origin,
    names: Vec<String>,
    sources: Vec<SourceFile>,
    assembly: Assembly,
}

#[derive(Serialize, Deserialize)]
pub struct Checked {
    name: String,
    origin: Origin,
    #[serde(skip)]
    pub sources: Vec<SourceFile>,
    checked: CheckedImage,
    #[serde(skip)]
    pub warnings: Vec<Diagnostic>,
}

pub struct Program<S> {
    pub name: String,
    pub sources: Vec<SourceFile>,
    pub warnings: Vec<Diagnostic>,
    linked: Linked<S>,
}

/// Fetch missing immutable dependencies. Checking itself never fetches.
pub fn fetch(root: &Path) -> Result<(), String> {
    manifest::resolve(root, true).map(|_| ())
}

impl Checked {
    /// Checking parses and elaborates every module, including the private
    /// host declarations. Neither checking nor linking executes host code.
    pub fn load(root: &Path) -> Result<Self, CheckFailure> {
        Self::check(manifest::resolve(root, false).map_err(CheckFailure::Message)?)
    }

    /// The external compiler rechecks source, never a deserialized trusted IR.
    /// Both sides see the same immutable package graph, even for local files.
    pub fn native_inputs(root: &Path) -> Result<(Self, serde_json::Value), CheckFailure> {
        let snapshot = manifest::resolve(root, false).map_err(CheckFailure::Message)?;
        let assembly = &snapshot.assembly;
        let inputs = serde_json::json!({
            "names": snapshot.names,
            "sources": snapshot.sources.iter().map(|s| s.contents()).collect::<Vec<_>>(),
            "imports": assembly.imports.iter().map(|map| map.as_ref()).collect::<Vec<_>>(),
            "entry": assembly.entry,
            "adapter": assembly.adapter,
            "host": assembly.host,
        });
        Ok((Self::check(snapshot)?, inputs))
    }

    fn check(snapshot: Snapshot) -> Result<Self, CheckFailure> {
        let Snapshot {
            name,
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
            Err(problem) => {
                diagnostics.push(problem_diagnostic(&sources, problem, Severity::Error));
                return Err(CheckFailure::Diagnostics {
                    sources,
                    diagnostics,
                });
            }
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
