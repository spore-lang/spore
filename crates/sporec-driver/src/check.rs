use crate::diagnostics::diagnostics_for_parse_errors;
use crate::files::read_sources;
pub use sporec_codegen::Host;
use sporec_diagnostics::{Diagnostic, Severity, SourceFile};
use sporec_parser::{Item, Kind};
use sporec_typeck::{Problem, Type, core::Image};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone)]
pub enum CheckReport {
    Success {
        sources: Vec<SourceFile>,
        warnings: Vec<Diagnostic>,
    },
    Failure(CheckFailure),
}

#[derive(Debug, Clone)]
pub enum CheckFailure {
    Message(String),
    Diagnostics {
        sources: Vec<SourceFile>,
        diagnostics: Vec<Diagnostic>,
    },
}

impl std::fmt::Display for CheckFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) => f.write_str(message),
            Self::Diagnostics { diagnostics, .. } => f.write_str(
                &sporec_diagnostics::located_diagnostic_messages(diagnostics).join("\n"),
            ),
        }
    }
}

/// A standalone checked batch of Spore source files. Execution always uses the
/// checked input snapshot.
pub struct CheckedFiles {
    image: Image,
    entry_module: Option<String>,
    pub sources: Vec<SourceFile>,
    pub warnings: Vec<Diagnostic>,
    pub signatures: BTreeMap<String, Type>,
}

impl CheckedFiles {
    pub fn check(paths: &[&str]) -> Result<Self, CheckFailure> {
        let sources = read_sources(paths)?;
        Self::load(sources, true)
    }

    /// In-memory callers supply their own complete source snapshot. No
    /// file is opened when resolving imports in this mode.
    pub fn from_sources(sources: Vec<SourceFile>) -> Result<Self, CheckFailure> {
        Self::load(sources, false)
    }

    fn load(mut sources: Vec<SourceFile>, discover: bool) -> Result<Self, CheckFailure> {
        let mut modules = vec![];
        let mut diagnostics = vec![];
        let mut names = sources.iter().map(module_name).collect::<Vec<_>>();
        let mut known = names.iter().cloned().collect::<BTreeSet<_>>();
        let mut index = 0;
        while index < sources.len() {
            let source = &sources[index];
            match sporec_parser::parse(source.contents()) {
                Ok(module) => {
                    if discover {
                        let dir = Path::new(source.name())
                            .parent()
                            .unwrap_or_else(|| Path::new(""));
                        let mut imports = BTreeSet::new();
                        imported_modules(&module.items, &mut imports);
                        let mut files = vec![];
                        for name in imports {
                            if matches!(name, "builtin" | "os" | "task") || known.contains(name) {
                                continue;
                            }
                            let file = dir.join(format!("{name}.sp"));
                            if file.is_file() {
                                files.push(file);
                                names.push(name.to_owned());
                                known.insert(name.to_owned());
                            }
                        }
                        for path in files {
                            let deps = read_sources(&[path.to_string_lossy().as_ref()])?;
                            sources.extend(deps);
                        }
                    }
                    modules.push(module);
                }
                Err(e) => diagnostics.extend(diagnostics_for_parse_errors(source, &[e])),
            }
            index += 1;
        }
        if !diagnostics.is_empty() {
            return Err(CheckFailure::Diagnostics {
                sources,
                diagnostics,
            });
        }
        match sporec_typeck::check_package(&names, &modules) {
            Err(problem) => {
                diagnostics.push(problem_diagnostic(&sources, problem, Severity::Error));
                Err(CheckFailure::Diagnostics {
                    sources,
                    diagnostics,
                })
            }
            Ok(report) => {
                let warnings = report
                    .warnings
                    .into_iter()
                    .map(|w| problem_diagnostic(&sources, w, Severity::Warning))
                    .collect();
                Ok(Self {
                    sources,
                    image: report.image,
                    entry_module: if names.len() > 1 {
                        names.first().cloned()
                    } else {
                        None
                    },
                    warnings,
                    signatures: report.signatures,
                })
            }
        }
    }

    pub fn run(&self) -> Result<String, String> {
        self.run_with(Host::Pure)
    }

    pub fn run_with(&self, host: Host) -> Result<String, String> {
        let prefix = self
            .entry_module
            .as_ref()
            .map(|n| format!("{n}."))
            .unwrap_or_default();
        let mut entry = format!("{prefix}main");
        if !self.signatures.contains_key(&entry) {
            entry = format!("{prefix}answer");
        }
        sporec_codegen::run_with(&self.image, &entry, host)
    }

    pub fn run_binding(&self, entry: &str) -> Result<String, String> {
        sporec_codegen::run(&self.image, entry)
    }
}

fn module_name(source: &SourceFile) -> String {
    Path::new(source.name())
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn imported_modules<'a>(items: &'a [Item], names: &mut BTreeSet<&'a str>) {
    for item in items {
        if item.kind == Kind::Import {
            names.insert(&item.name.node);
        }
        imported_modules(&item.members, names);
    }
}

pub(crate) fn problem_diagnostic(
    sources: &[SourceFile],
    p: Problem,
    severity: Severity,
) -> Diagnostic {
    let d = Diagnostic::new(p.code, severity, p.message);
    let Some(source) = p.file.and_then(|index| sources.get(index)) else {
        return d;
    };
    let range = p.span.start..p.span.end;
    if source.contents().get(range.clone()).is_some() {
        d.with_primary_span(source.span(range))
    } else {
        d
    }
}
