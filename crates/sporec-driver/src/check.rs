use crate::diagnostics::diagnostics_for_parse_errors;
use crate::files::{read_source, read_sources};
use sporec_diagnostics::{Diagnostic, Severity, SourceFile};
pub use sporec_exec::Host;
use sporec_parser::{Item, Kind, Module};
use sporec_typeck::{InstanceMember, Problem, Type, core::Image};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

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
    pub(crate) image: Image,
    entry_module: Option<String>,
    entry: Option<String>,
    pub sources: Vec<SourceFile>,
    pub warnings: Vec<Diagnostic>,
    pub signatures: BTreeMap<String, Type>,
    pub instance_members: BTreeMap<(usize, usize), InstanceMember>,
}

/// Parsing discovers imports. The checker and native cache use these same bytes.
pub struct ParsedFiles {
    pub(crate) names: Vec<String>,
    pub(crate) sources: Vec<SourceFile>,
    pub(crate) entry: Option<String>,
    modules: Vec<Module>,
}

impl ParsedFiles {
    pub fn read(paths: &[&str]) -> Result<Self, CheckFailure> {
        Self::load(read_sources(paths)?, None, sibling)
    }

    pub(crate) fn from_script(
        source: SourceFile,
        entry: Option<String>,
    ) -> Result<Self, CheckFailure> {
        Self::load(vec![source], entry, sibling)
    }

    fn load(
        sources: Vec<SourceFile>,
        entry: Option<String>,
        resolve: impl Fn(&Path) -> Result<Option<SourceFile>, CheckFailure>,
    ) -> Result<Self, CheckFailure> {
        let mut modules = Vec::new();
        let (names, sources) = Self::parse(sources, &mut modules, resolve)?;
        Ok(Self {
            names,
            sources,
            entry,
            modules,
        })
    }

    pub fn check(self) -> Result<CheckedFiles, CheckFailure> {
        self.check_with(None)
    }

    pub(crate) fn check_with(
        self,
        session: Option<&mut crate::CheckSession>,
    ) -> Result<CheckedFiles, CheckFailure> {
        CheckedFiles::elaborate(
            &self.names,
            &self.modules,
            self.sources,
            self.entry,
            session,
        )
    }

    fn parse(
        mut sources: Vec<SourceFile>,
        modules: &mut Vec<Module>,
        mut resolve: impl FnMut(&Path) -> Result<Option<SourceFile>, CheckFailure>,
    ) -> Result<(Vec<String>, Vec<SourceFile>), CheckFailure> {
        let mut diagnostics = vec![];
        let mut names = sources.iter().map(module_name).collect::<Vec<_>>();
        let mut known = names.iter().cloned().collect::<BTreeSet<_>>();
        let mut index = 0;
        while index < sources.len() {
            let source = &sources[index];
            match sporec_parser::parse(source.contents()) {
                Ok(module) => {
                    modules.push(module);
                    let mut imports = BTreeSet::new();
                    sibling_imports(&modules.last().unwrap().items, &mut imports);
                    let dir = Path::new(source.name())
                        .parent()
                        .unwrap_or(Path::new(""))
                        .to_owned();
                    for name in imports {
                        if known.contains(name) {
                            continue;
                        }
                        if let Some(file) = resolve(&dir.join(format!("{name}.sp")))? {
                            names.push(name.to_owned());
                            known.insert(name.to_owned());
                            sources.push(file);
                        }
                    }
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
        Ok((names, sources))
    }
}

impl CheckedFiles {
    pub fn check(paths: &[&str]) -> Result<Self, CheckFailure> {
        ParsedFiles::read(paths)?.check()
    }

    /// Return the entry syntax even on type errors, so editor queries can reuse it.
    pub fn check_document(
        source: SourceFile,
        overlay: impl Fn(&Path) -> Option<SourceFile>,
    ) -> (Option<Module>, Result<Self, CheckFailure>) {
        Self::check_document_with(source, overlay, None)
    }

    /// Use a single editor-owned snapshot across successive full reparses.
    /// The overlay sees transitive sibling lookups before disk fallback, including misses.
    pub fn check_document_with(
        source: SourceFile,
        mut overlay: impl FnMut(&Path) -> Option<SourceFile>,
        session: Option<&mut crate::CheckSession>,
    ) -> (Option<Module>, Result<Self, CheckFailure>) {
        let mut modules = Vec::new();
        let result = ParsedFiles::parse(vec![source], &mut modules, |path| match overlay(path) {
            Some(source) => Ok(Some(source)),
            None => sibling(path),
        })
        .and_then(|(names, sources)| Self::elaborate(&names, &modules, sources, None, session));
        (modules.into_iter().next(), result)
    }

    /// In-memory callers supply their own complete source snapshot. No
    /// file is opened when resolving imports in this mode.
    pub fn from_sources(sources: Vec<SourceFile>) -> Result<Self, CheckFailure> {
        ParsedFiles::load(sources, None, |_| Ok(None))?.check()
    }

    fn elaborate(
        names: &[String],
        modules: &[Module],
        sources: Vec<SourceFile>,
        entry: Option<String>,
        session: Option<&mut crate::CheckSession>,
    ) -> Result<Self, CheckFailure> {
        let report = match session {
            Some(cache) => cache.check_package(names, modules),
            None => sporec_typeck::check_package(names, modules),
        };
        match report {
            Err(problem) => Err(crate::holes::type_failure(sources, &[], problem)),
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
                    entry,
                    warnings,
                    signatures: report.signatures,
                    instance_members: report.instance_members,
                })
            }
        }
    }

    pub fn run(&self) -> Result<String, String> {
        self.run_with(Host::Pure)
    }

    pub fn run_with(&self, host: Host) -> Result<String, String> {
        sporec_interp::run_with(&self.image, &self.entry(), host)
    }

    #[cfg(feature = "native")]
    pub fn wasm_module(&self, target: sporec_codegen::aot::Wasm) -> Result<Vec<u8>, String> {
        sporec_codegen::aot::compile_wasm(&self.image, &self.entry(), target)
    }

    #[cfg(feature = "native")]
    pub fn native_object(&self) -> Result<sporec_codegen::aot::Object, String> {
        sporec_codegen::aot::compile(&self.image, &self.entry())
    }

    #[cfg(feature = "native")]
    pub fn native_object_with_cache(
        &self,
        cache: &mut dyn sporec_codegen::aot::CacheKvStore,
    ) -> Result<sporec_codegen::aot::Object, String> {
        sporec_codegen::aot::compile_with_cache(&self.image, &self.entry(), Some(cache))
    }

    #[cfg(feature = "native")]
    pub fn native(&self, host: Host) -> Result<sporec_codegen::aot::Program, String> {
        sporec_codegen::aot::standalone(&self.image, &self.entry(), host)
    }

    pub(crate) fn entry(&self) -> String {
        let prefix = self
            .entry_module
            .as_ref()
            .map(|n| format!("{n}."))
            .unwrap_or_default();
        if let Some(binding) = &self.entry {
            return format!("{prefix}{binding}");
        }
        let mut entry = format!("{prefix}main");
        if !self.signatures.contains_key(&entry) {
            entry = format!("{prefix}answer");
        }
        entry
    }

    pub(crate) fn suite(&self) -> Suite<'_> {
        let module = self.entry_module.as_deref().unwrap_or("#root");
        Suite::new(&self.image, &format!("{module}."))
    }

    pub fn tests(&self) -> Vec<(String, Result<bool, String>)> {
        self.suite().interpret()
    }

    pub fn run_binding(&self, entry: &str) -> Result<String, String> {
        sporec_interp::run(&self.image, entry)
    }
}

pub(crate) const TEST_PREFIX: &str = "test_";

pub(crate) struct Suite<'a> {
    image: &'a Image,
    cases: Vec<(&'a str, &'a str)>,
}

impl<'a> Suite<'a> {
    pub(crate) fn new(image: &'a Image, prefix: &str) -> Self {
        let cases = image
            .functions
            .iter()
            .filter_map(|entry| {
                let name = entry.strip_prefix(prefix)?;
                let function = name.rsplit('.').next()?;
                function
                    .starts_with(TEST_PREFIX)
                    .then_some((name, entry.as_str()))
            })
            .collect();
        Self { image, cases }
    }

    pub(crate) fn interpret(self) -> Vec<(String, Result<bool, String>)> {
        self.cases
            .into_iter()
            .map(|(name, entry)| (name.to_owned(), sporec_interp::run_test(self.image, entry)))
            .collect()
    }

    #[cfg(feature = "native")]
    pub(crate) fn native(self) -> Result<crate::build::TestPlan, String> {
        sporec_codegen::aot::tests(self.image, &self.cases)
    }
}

fn sibling(path: &Path) -> Result<Option<SourceFile>, CheckFailure> {
    path.is_file()
        .then(|| read_source(&path.to_string_lossy()))
        .transpose()
}

fn module_name(source: &SourceFile) -> String {
    Path::new(source.name())
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

// Both file and platform scripts resolve standard imports from the embedded
// library. An unrelated file beside the entry must never supply those names.
pub(crate) fn sibling_imports<'a>(items: &'a [Item], names: &mut BTreeSet<&'a str>) {
    for item in items {
        if item.kind == Kind::Import && sporec_stdlib::get(&item.name.node).is_none() {
            names.insert(&item.name.node);
        }
        sibling_imports(&item.members, names);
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
