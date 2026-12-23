use crate::check::CheckFailure;
use crate::diagnostics::source_file;
use sporec_diagnostics::SourceFile;

pub fn file_source(path: &str, contents: String) -> SourceFile {
    source_file(path.replace(std::path::MAIN_SEPARATOR, "/"), contents)
}

pub(crate) fn read_source(path: &str) -> Result<SourceFile, CheckFailure> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| CheckFailure::Message(format!("cannot read `{path}`: {e}")))?;
    Ok(file_source(path, contents))
}

pub fn read_sources(paths: &[&str]) -> Result<Vec<SourceFile>, CheckFailure> {
    paths.iter().map(|path| read_source(path)).collect()
}
