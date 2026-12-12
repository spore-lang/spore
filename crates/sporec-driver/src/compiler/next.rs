use super::{CheckFailure, files::read_sources};
use crate::diagnostics::diagnostics_for_parse_errors;
use sporec_diagnostics::{Diagnostic, Severity, SourceFile};
use sporec_parser::next::{Module, Ty};
use sporec_typeck::next::{self, Problem};
use std::collections::BTreeMap;

/// A standalone next-edition batch. Run always uses the checked input snapshot.
pub struct NextFiles {
    modules: Vec<Module>,
    pub sources: Vec<SourceFile>,
    pub warnings: Vec<Diagnostic>,
    pub signatures: BTreeMap<String, Ty>,
}
impl NextFiles {
    pub fn check(paths: &[&str]) -> Result<Self, CheckFailure> {
        let (sources, _) = read_sources(paths)?;
        Self::from_sources(sources)
    }
    pub fn from_sources(sources: Vec<SourceFile>) -> Result<Self, CheckFailure> {
        let mut modules = vec![];
        let mut diagnostics = vec![];
        for source in &sources {
            match sporec_parser::next::parse(source.contents()) {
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
        let diagnostic = |p: Problem, severity| {
            Diagnostic::new(p.code, severity, p.message)
                .with_primary_span(sources[p.file].span(p.span.start..p.span.end))
        };
        match next::check(&modules) {
            Err(problem) => {
                diagnostics.push(diagnostic(problem, Severity::Error));
                Err(CheckFailure::Diagnostics {
                    sources,
                    diagnostics,
                })
            }
            Ok(report) => {
                let warnings = report
                    .warnings
                    .into_iter()
                    .map(|w| diagnostic(w.into(), Severity::Warning))
                    .collect();
                Ok(Self {
                    sources,
                    modules,
                    warnings,
                    signatures: report.signatures,
                })
            }
        }
    }
    pub fn run(&self) -> Result<String, String> {
        let entry = if self.signatures.contains_key("main") {
            "main"
        } else {
            "answer"
        };
        if let Some(Ty::Arrow(_, row, _)) = self.signatures.get(entry)
            && row.iter().any(|label| label.name != "Diverge")
        {
            return Err(format!("entry '{entry}' requires an external handler"));
        }
        sporec_codegen::next::run(&self.modules, entry)
    }
}
