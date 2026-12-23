//! An explicit hole is a failed check, never a stand-in term in a checked image.
use crate::{CheckFailure, CheckedFiles, check::problem_diagnostic};
use sha2::{Digest, Sha256};
use sporec_diagnostics::{HoleBinding, HoleReport, Severity, SourceFile};
use sporec_typeck::Problem;
use std::fmt::Write;

// Bind a request to the exact inputs, not just the offset of a surviving `@{}`.
fn hole_id(sources: &[SourceFile], manifests: &[String], file: usize, start: usize) -> String {
    let mut hash = Sha256::new();
    hash.update(b"spore-hole-v1");
    for n in [file, start, manifests.len()] {
        hash.update((n as u64).to_le_bytes());
    }
    for text in manifests.iter().map(String::as_str).chain(
        sources
            .iter()
            .flat_map(|file| [file.name(), file.contents()]),
    ) {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    let mut id = String::new();
    for byte in hash.finalize() {
        write!(id, "{byte:02x}").unwrap();
    }
    id
}

pub(crate) fn type_failure(
    sources: Vec<SourceFile>,
    manifests: &[String],
    mut problem: Problem,
) -> CheckFailure {
    let hole = problem.hole.take();
    let file = problem.file;
    let mut diagnostic = problem_diagnostic(&sources, problem, Severity::Error);
    if let (Some(ctx), Some(i), Some(span)) = (hole, file, &diagnostic.primary_span)
        && let Some(range) = span.byte_range()
        && &sources[i].contents()[range.clone()] == "@{}"
    {
        let (definition, signatures) = sporec_parser::parse::documentation::definition_context(
            sources[i].contents(),
            range.start,
        )
        .expect("source already parsed");
        let expected_type = ctx.expected.map(|ty| ty.to_string());
        if let Some(ty) = &expected_type {
            diagnostic.help = Some(format!("replace @{{}} with an expression of type {ty}"));
        }
        diagnostic.hole = Some(Box::new(HoleReport {
            schema_version: 1,
            id: hole_id(&sources, manifests, i, range.start),
            byte_start: range.start,
            byte_end: range.end,
            definition,
            expected_type,
            equality_candidate: ctx.equality_candidate,
            static_position: ctx.static_position,
            bindings: ctx
                .bindings
                .into_iter()
                .map(|(name, ty, erased)| HoleBinding {
                    name,
                    ty: ty.to_string(),
                    erased,
                })
                .collect(),
            evidence: ctx
                .evidence
                .iter()
                .map(ToString::to_string)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
            related_signatures: signatures.into_iter().map(str::to_owned).collect(),
        }));
    }
    CheckFailure::Diagnostics {
        sources,
        diagnostics: vec![diagnostic],
    }
}

#[derive(PartialEq, Eq, serde::Serialize)]
pub struct Fill {
    pub file: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub replacement: String,
}

pub(crate) fn prepare<T>(
    original: Result<T, CheckFailure>,
    id: &str,
    expression: &str,
) -> Result<(Vec<SourceFile>, usize, Fill), CheckFailure> {
    let failure = match original {
        Ok(_) => return Err(CheckFailure::Message("no outstanding hole".into())),
        Err(error) => error,
    };
    let CheckFailure::Diagnostics {
        mut sources,
        diagnostics,
    } = failure
    else {
        return Err(failure);
    };
    let Some((hole, span)) = diagnostics
        .first()
        .and_then(|d| d.hole.as_ref().zip(d.primary_span.as_ref()))
    else {
        return Err(CheckFailure::Diagnostics {
            sources,
            diagnostics,
        });
    };
    if hole.id != id {
        return Err(CheckFailure::Message(
            "stale or unknown hole id; check the original again".into(),
        ));
    }
    if hole
        .definition
        .as_ref()
        .is_none_or(|name| name.starts_with(crate::check::TEST_PREFIX))
    {
        return Err(CheckFailure::Message(
            "only holes in non-test definition bodies can be filled".into(),
        ));
    }
    let file = span.file.clone();
    let i = sources.iter().position(|s| s.name() == file).unwrap();
    let replacement = sporec_parser::parse::fill_expression(expression)
        .map_err(|e| CheckFailure::Message(e.message))?;
    let mut text = sources[i].contents().to_owned();
    text.replace_range(hole.byte_start..hole.byte_end, &replacement);
    sources[i] = SourceFile::new(&file, text);
    Ok((
        sources,
        i,
        Fill {
            file,
            byte_start: hole.byte_start,
            byte_end: hole.byte_end,
            replacement,
        },
    ))
}

impl CheckedFiles {
    pub fn check_fill(file: &str, id: &str, expression: &str) -> Result<Fill, CheckFailure> {
        Self::check_document_fill(crate::files::read_source(file)?, |_| None, id, expression)
    }

    pub fn check_document_fill(
        source: SourceFile,
        overlay: impl Fn(&std::path::Path) -> Option<SourceFile>,
        id: &str,
        expression: &str,
    ) -> Result<Fill, CheckFailure> {
        let (_, original) = Self::check_document(source, overlay);
        Self::verify_fill(original, id, expression)
    }

    pub(crate) fn verify_fill(
        original: Result<Self, CheckFailure>,
        id: &str,
        expression: &str,
    ) -> Result<Fill, CheckFailure> {
        let (sources, _, edit) = prepare(original, id, expression)?;
        Self::from_sources(sources)?;
        Ok(edit)
    }
}
