//! Offline standard library reference and translator tools.
mod catalog;
mod examples;
mod library;
mod markdown;
mod reference;
mod render;

use bpaf::{Parser, construct, long, positional, short};
use examples::{Example, Examples};
use indexmap::IndexMap;
use library::{Library, Reading};
use reference::{Entry, Reference};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Clone)]
pub(crate) struct Options {
    name: Option<String>,
    format: String,
    languages: Vec<String>,
    ui: Option<String>,
    strict: bool,
    check: bool,
    output: Option<PathBuf>,
    baseline: Option<PathBuf>,
    stdlib: Option<PathBuf>,
    spec_repo: Option<PathBuf>,
}

pub(crate) fn parser() -> impl Parser<Options> {
    let name = positional::<String>("NAME")
        .help("Public name or unique suffix; optionally prefix with kind:")
        .optional();
    let format = short('f')
        .long("format")
        .help("text (default), json, html, report, review or examples")
        .argument::<String>("FORMAT")
        .guard(
            |f| {
                matches!(
                    f.as_str(),
                    "text" | "json" | "html" | "report" | "review" | "examples"
                )
            },
            "unknown documentation format",
        )
        .fallback("text".into());
    let languages = short('l')
        .long("language")
        .help("Ordered language preferences; repeat for alternatives")
        .argument::<String>("TAG")
        .many();
    let ui = long("ui")
        .help("Interface language, independent of prose")
        .argument::<String>("TAG")
        .optional();
    let strict = long("strict")
        .help("Require complete, exact translations")
        .switch();
    let check = long("check")
        .help("Validate documentation and registered translation resources without rendering")
        .switch();
    let output = short('o')
        .long("output")
        .help("Write to a file instead of stdout")
        .argument::<PathBuf>("FILE")
        .optional();
    let baseline = long("baseline")
        .help("Compare with a previous review JSON")
        .argument::<PathBuf>("FILE")
        .optional();
    let stdlib = long("stdlib")
        .help("Read a local standard library instead of the bundled sources and translations")
        .argument::<PathBuf>("DIR")
        .optional();
    let spec_repo = long("spec-repo")
        .help(
            "Load cases and run the verifier from this trusted spore-spec checkout (Python 3.12+)",
        )
        .argument::<PathBuf>("DIR")
        .optional();
    construct!(Options {
        format,
        languages,
        ui,
        strict,
        check,
        output,
        baseline,
        stdlib,
        spec_repo,
        name
    })
    .to_options()
    .descr("Look up a public declaration or build the standard library reference")
    .command("doc")
}

pub(crate) fn exec(options: Options) -> ExitCode {
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("spore doc: {error}");
            ExitCode::from(2)
        }
    }
}

fn run(options: Options) -> Result<()> {
    let format = options.format.as_str();
    if options.baseline.is_some() && format != "review" {
        return Err("--baseline requires --format review".into());
    }
    if options.name.is_some() && matches!(format, "report" | "review" | "examples") {
        return Err("review, report and examples apply to the whole library".into());
    }
    if options.check && (options.name.is_some() || format != "text" || options.output.is_some()) {
        return Err("--check validates the whole library without an output format or file".into());
    }
    let directory = options.stdlib.as_deref();
    let mut reference = Reference::read(directory)?;
    let programs = Examples::load(options.spec_repo.as_deref(), directory, &reference.entries)?;
    reference.examples = programs.select(&reference.entries, directory)?;
    let key = options
        .name
        .as_deref()
        .map(|name| reference.lookup(name))
        .transpose()?;
    let library = Library::new(&reference, directory)?;
    let ui = options.ui.as_deref();
    let reading = library.read(&options.languages, ui)?;
    if options.check {
        library.check()?;
    }
    if options.strict || format == "report" {
        let report = library.report(&reading.requested)?;
        if format == "report" {
            emit(&options, &serde_json::to_string_pretty(&report)?)?;
        }
        if options.strict {
            let incomplete: Vec<_> = report
                .iter()
                .filter(|(_, info)| info["complete"] != true)
                .map(|(tag, _)| tag.as_str())
                .collect();
            if !incomplete.is_empty() {
                return Err(format!("incomplete translations: {}", incomplete.join(", ")).into());
            }
        }
    }
    if options.check || format == "report" {
        return Ok(());
    }
    let result = match format {
        "examples" => programs.bundle()?,
        "json" => serde_json::to_string_pretty(&library.export(&reading, key))?,
        "review" => serde_json::to_string_pretty(&library.review(options.baseline.as_deref())?)?,
        "html" => render::html(&library, &reading, key, ui)?,
        _ => render::text(&reference, &reading, key),
    };
    emit(&options, &result)
}

fn emit(options: &Options, result: &str) -> Result<()> {
    let Some(path) = options.output.as_deref() else {
        writeln!(io::stdout().lock(), "{result}")?;
        return Ok(());
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let destination = if path.try_exists()? {
        path.canonicalize()?
    } else {
        parent.join(path.file_name().ok_or("expected an output file")?)
    };
    let root = options.stdlib.as_deref().unwrap_or(Path::new("stdlib"));
    if root
        .canonicalize()
        .is_ok_and(|root| destination.starts_with(root))
        || parent
            .ancestors()
            .any(|dir| dir.ends_with("stdlib") && dir.join("docs.toml").is_file())
        || options
            .baseline
            .as_ref()
            .is_some_and(|base| base.canonicalize().is_ok_and(|p| p == destination))
        || path.is_symlink()
        || (path.exists() && !path.is_file())
    {
        return Err(
            "choose a regular output file outside the standard library and baseline".into(),
        );
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(file, "{result}")?;
    file.persist(destination)?;
    Ok(())
}
