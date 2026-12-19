use crate::check::CheckFailure;
use crate::diagnostics::source_file;
use sporec_diagnostics::SourceFile;

pub fn file_source(path: &str, contents: String) -> SourceFile {
    source_file(path.replace('\\', "/"), contents)
}

pub fn read_sources(paths: &[&str]) -> Result<Vec<SourceFile>, CheckFailure> {
    let mut sources = Vec::with_capacity(paths.len());
    for path in paths {
        let contents = std::fs::read_to_string(path)
            .map_err(|e| CheckFailure::Message(format!("cannot read `{path}`: {e}")))?;
        sources.push(file_source(path, contents));
    }
    Ok(sources)
}
