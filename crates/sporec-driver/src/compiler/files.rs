use std::path::{Path, PathBuf};

use crate::diagnostics::{diagnostics_for_parse_errors, diagnostics_for_type_errors, source_file};
use sporec_diagnostics::{Diagnostic as CanonicalDiagnostic, Severity, SourceFile};
use sporec_parser::ast::{Module, Span};
use sporec_typeck::module::{ModuleError, ModuleLoader, ModuleRegistry};
use sporec_typeck::type_check_with_registry;

use super::{CheckFailure, CheckReport, CompileOutput};

pub(super) fn push_source_if_missing(sources: &mut Vec<SourceFile>, source: &SourceFile) -> usize {
    if let Some(index) = sources
        .iter()
        .position(|existing| existing.name() == source.name())
    {
        return index;
    }
    sources.push(source.clone());
    sources.len() - 1
}

pub(super) fn file_source(path: &str, contents: String) -> SourceFile {
    source_file(path.replace('\\', "/"), contents)
}

pub(super) fn batch_error_source() -> SourceFile {
    source_file("<batch>", "")
}

pub(super) fn module_error_source(module_path: &str, loader: &ModuleLoader) -> Option<SourceFile> {
    loader
        .get_source(module_path)
        .map(|source| source_file(source_label_for_module(module_path), source.to_string()))
}

pub(super) fn anchor_diagnostics_to_source(
    source: &SourceFile,
    diagnostics: Vec<CanonicalDiagnostic>,
) -> Vec<CanonicalDiagnostic> {
    diagnostics
        .into_iter()
        .map(|diagnostic| {
            if diagnostic.primary_span.is_some() {
                diagnostic
            } else {
                diagnostic.with_primary_span(source.span(0..0))
            }
        })
        .collect()
}

pub(super) fn module_error_to_diagnostics(
    loader: &ModuleLoader,
    error: ModuleError,
    anchor: Option<(&SourceFile, Span)>,
) -> (SourceFile, Vec<CanonicalDiagnostic>) {
    match error {
        ModuleError::ParseErrors { module, errors } => {
            if let Some(source) = module_error_source(&module, loader) {
                let diagnostics = diagnostics_for_parse_errors(&source, &errors);
                (source, diagnostics)
            } else {
                let source = batch_error_source();
                let diagnostics = errors
                    .into_iter()
                    .map(|error| {
                        CanonicalDiagnostic::new(
                            "parse-error",
                            Severity::Error,
                            format!("parse error in module `{module}`: {}", error.message),
                        )
                    })
                    .collect();
                (source, diagnostics)
            }
        }
        other => {
            let code = match other {
                ModuleError::ModuleNotFound(_) => "module-not-found",
                ModuleError::SymbolNotFound { .. } => "import-symbol-not-found",
                ModuleError::PrivateSymbol { .. } => "private-symbol",
                ModuleError::CircularDependency(_) => "circular-module-dependency",
                ModuleError::IoError { .. } => "module-io-error",
                ModuleError::ParseErrors { .. } => unreachable!(),
            };
            let source = anchor
                .map(|(source, _)| source.clone())
                .unwrap_or_else(batch_error_source);
            let diagnostic = if let Some((source, span)) = anchor {
                CanonicalDiagnostic::new(code, Severity::Error, other.to_string())
                    .with_primary_span(source.span(span.start..span.end))
            } else {
                CanonicalDiagnostic::new(code, Severity::Error, other.to_string())
            };
            (source, vec![diagnostic])
        }
    }
}

struct FileModule {
    source_index: usize,
    ast: Module,
}

/// Standalone files checked against each other's interfaces, in input order.
pub struct CheckedFiles {
    sources: Vec<SourceFile>,
    warnings: Vec<CanonicalDiagnostic>,
    modules: Vec<FileModule>,
}

impl CheckedFiles {
    pub fn check(paths: &[&str]) -> Result<Self, CheckFailure> {
        Self::from_paths(paths, "check_files")
    }

    fn from_paths(paths: &[&str], caller: &str) -> Result<Self, CheckFailure> {
        let mut sources = Vec::new();
        let mut parsed = Vec::new();
        let mut diagnostics = Vec::new();

        for &path in paths {
            let contents = std::fs::read_to_string(path)
                .map_err(|e| CheckFailure::Message(format!("cannot read `{path}`: {e}")))?;
            let canonical_path = std::fs::canonicalize(path)
                .map_err(|e| CheckFailure::Message(format!("cannot canonicalize `{path}`: {e}")))?;
            let source_index = push_source_if_missing(&mut sources, &file_source(path, contents));
            let source = &sources[source_index];
            match sporec_parser::parse(source.contents()) {
                Ok(ast) => parsed.push((canonical_path, FileModule { source_index, ast })),
                Err(errors) => diagnostics.extend(diagnostics_for_parse_errors(source, &errors)),
            }
        }
        if !diagnostics.is_empty() {
            return Err(CheckFailure::Diagnostics {
                sources,
                diagnostics,
            });
        }

        let canonical_paths = parsed.iter().map(|(path, _)| path.as_path());
        let common_root =
            common_parent_dir(canonical_paths, caller).map_err(CheckFailure::Message)?;
        let mut registry = ModuleRegistry::new();
        let mut modules = Vec::with_capacity(parsed.len());
        for (path, mut file) in parsed {
            file.ast.name =
                module_name_for_path(&common_root, &path).map_err(CheckFailure::Message)?;
            registry.register(sporec_typeck::build_module_interface(&file.ast));
            modules.push(file);
        }

        let mut warnings = Vec::new();
        for file in &modules {
            let source = &sources[file.source_index];
            match type_check_with_registry(&file.ast, registry.clone()) {
                Ok(result) => warnings.extend(anchor_diagnostics_to_source(
                    source,
                    diagnostics_for_type_errors(source, &result.warnings),
                )),
                Err(errors) => diagnostics.extend(anchor_diagnostics_to_source(
                    source,
                    diagnostics_for_type_errors(source, &errors),
                )),
            }
        }

        if diagnostics.is_empty() {
            Ok(Self {
                sources,
                warnings,
                modules,
            })
        } else {
            Err(CheckFailure::Diagnostics {
                sources,
                diagnostics,
            })
        }
    }

    pub fn sources(&self) -> &[SourceFile] {
        &self.sources
    }

    pub fn warnings(&self) -> &[CanonicalDiagnostic] {
        &self.warnings
    }

    pub fn warning_messages(&self) -> Vec<String> {
        sporec_diagnostics::located_diagnostic_messages(&self.warnings)
    }

    /// Run properties on the same modules whose diagnostics the caller inspected.
    pub fn test_properties(&self) -> Result<Vec<sporec_codegen::PropertyResult>, String> {
        let mut results = Vec::new();
        for (index, file) in self.modules.iter().enumerate() {
            let imports = self
                .modules
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, other)| (other.ast.name.clone(), other.ast.clone()))
                .collect::<Vec<_>>();
            results.extend(
                sporec_codegen::test_properties_with_imports(&file.ast, &imports).map_err(
                    |error| format!("{}: {error}", self.sources[file.source_index].name()),
                )?,
            );
        }
        Ok(results)
    }
}

pub fn check_files(paths: &[&str]) -> CheckReport {
    match CheckedFiles::check(paths) {
        Ok(batch) => CheckReport::Success {
            sources: batch.sources,
            warnings: batch.warnings,
        },
        Err(failure) => CheckReport::Failure(failure),
    }
}

/// Check a standalone batch and evaluate its properties with cross-file imports.
pub fn test_properties_files(
    paths: &[&str],
) -> Result<Vec<sporec_codegen::PropertyResult>, String> {
    CheckedFiles::from_paths(paths, "test_properties_files")
        .map_err(|failure| failure.to_string())?
        .test_properties()
}

/// Compile standalone files with a shared module registry.
pub fn compile_files(paths: &[&str]) -> Result<CompileOutput, String> {
    let batch =
        CheckedFiles::from_paths(paths, "compile_files").map_err(|failure| failure.to_string())?;
    Ok(CompileOutput {
        warnings: batch.warning_messages(),
    })
}

fn common_parent_dir<'a>(
    mut paths: impl Iterator<Item = &'a Path>,
    caller: &str,
) -> Result<PathBuf, String> {
    let first = paths
        .next()
        .ok_or_else(|| format!("{caller} requires at least one input file"))?;
    let mut common = first
        .parent()
        .ok_or_else(|| {
            format!(
                "cannot determine parent directory for `{}`",
                first.display()
            )
        })?
        .to_path_buf();

    for path in paths {
        while !path.starts_with(&common) {
            if !common.pop() {
                return Err(format!(
                    "cannot determine a common module root for `{}` and `{}`",
                    first.display(),
                    path.display()
                ));
            }
        }
    }

    Ok(common)
}

fn module_name_for_path(common_root: &Path, path: &Path) -> Result<String, String> {
    let relative = path.strip_prefix(common_root).map_err(|_| {
        format!(
            "`{}` is not under common module root `{}`",
            path.display(),
            common_root.display()
        )
    })?;
    let mut components = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let Some(last) = components.last_mut() else {
        return Err(format!(
            "cannot derive module name from `{}`",
            path.display()
        ));
    };
    if let Some(stripped) = last
        .strip_suffix(".spore")
        .or_else(|| last.strip_suffix(".sp"))
    {
        *last = stripped.to_string();
    }
    Ok(components.join("."))
}

fn source_label_for_module(module_path: &str) -> String {
    format!("{}.sp", module_path.replace('.', "/"))
}
