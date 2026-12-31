use sporec_diagnostics::{Diagnostic, Severity, SourceFile};
use sporec_parser::ParseError;

pub fn source_file(name: impl Into<String>, contents: impl Into<String>) -> SourceFile {
    SourceFile::new(name, contents)
}

pub fn diagnostics_for_parse_errors(source: &SourceFile, errors: &[ParseError]) -> Vec<Diagnostic> {
    errors
        .iter()
        .map(|error| {
            let mut diagnostic =
                Diagnostic::new("parse-error", Severity::Error, error.message.clone());
            if let Some(help) = &error.help {
                diagnostic = diagnostic.with_help(help.clone());
            }
            let range = error.span.start..error.span.end;
            if source.contents().get(range.clone()).is_some() {
                diagnostic.with_primary_span(source.span(range))
            } else {
                diagnostic
            }
        })
        .collect()
}
