//! An inline manifest owns one entry and its reachable siblings, not the directory.
use super::*;
use crate::{
    CheckedFiles,
    check::{ParsedFiles, imported_modules},
};

// File names need not be valid package names and can coincide with dependencies.
pub(super) const APP: &str = "#script";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Metadata {
    requires_spore: Option<VersionReq>,
    platform: Option<String>,
    entry: Option<String>,
    #[serde(default)]
    platform_packages: BTreeSet<String>,
    #[serde(default)]
    dependencies: BTreeMap<String, Dependency>,
}

pub fn is_inline_script(path: &Path) -> bool {
    if path.extension().is_none_or(|ext| ext != "sp") || !path.is_file() || path.is_symlink() {
        return false;
    }
    let Ok(source) = fs::read_to_string(path) else {
        return false;
    };
    for line in source.lines().map(str::trim_end) {
        if !line.is_empty() && !line.starts_with('#') {
            break;
        }
        if line == "# /// script" {
            return true;
        }
    }
    false
}

fn metadata(source: &str) -> Result<Metadata, String> {
    let mut lines = source.lines().map(str::trim_end);
    let mut header = None;
    while let Some(line) = lines.next() {
        if !line.is_empty() && !line.starts_with('#') {
            break;
        }
        if line != "# /// script" {
            continue;
        }
        if header.is_some() {
            return Err("duplicate script metadata".into());
        }
        let mut text = String::new();
        loop {
            match lines.next() {
                Some("# ///") => break,
                Some("#") => (),
                Some(line) if line.starts_with("# ") => text.push_str(&line[2..]),
                _ => return Err("expected commented script metadata ending with `# ///`".into()),
            }
            text.push('\n');
        }
        header = Some(text);
    }
    let Some(text) = header else {
        return Ok(Metadata::default());
    };
    let meta: Metadata =
        toml::from_str(&text).map_err(|e| format!("invalid script metadata: {e}"))?;
    check_requires_spore(meta.requires_spore.as_ref(), "script")?;
    if let Some(entry) = &meta.entry
        && !identifier(entry)
    {
        return Err(format!("invalid script entry binding '{entry}'"));
    }
    match &meta.platform {
        None if !meta.dependencies.is_empty() => {
            return Err("script dependencies require a platform".into());
        }
        None if !meta.platform_packages.is_empty() => {
            return Err("script platform-packages require a platform".into());
        }
        Some(name) if !meta.dependencies.contains_key(name) => {
            return Err(format!(
                "platform '{name}' must be a direct script dependency"
            ));
        }
        _ => (),
    }
    Ok(meta)
}

fn siblings(
    path: &Path,
    name: &str,
    entry: SourceFile,
) -> Result<BTreeMap<String, SourceFile>, String> {
    let mut modules = BTreeMap::new();
    let mut pending = BTreeMap::from([(name.to_owned(), entry)]);
    while let Some((name, file)) = pending.pop_first() {
        // The project checker reports syntax errors against the unmodified source.
        let parsed = sporec_parser::parse(file.contents());
        modules.insert(name, file);
        let Ok(module) = parsed else { continue };
        let mut imports = BTreeSet::new();
        imported_modules(&module.items, &mut imports);
        for name in imports {
            if !module_name(name) || modules.contains_key(name) || pending.contains_key(name) {
                continue;
            }
            let sibling = path.with_file_name(format!("{name}.sp"));
            if !sibling.try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            if canonical(&sibling)? != sibling || !sibling.is_file() {
                return Err(format!("invalid script module '{}'", sibling.display()));
            }
            pending.insert(
                name.to_owned(),
                crate::source_file(sibling.display().to_string(), read(&sibling)?),
            );
        }
    }
    Ok(modules)
}

struct Script {
    path: PathBuf,
    source: SourceFile,
    meta: Metadata,
}

impl Script {
    fn read(path: &Path) -> Result<Self, String> {
        if path.extension().is_none_or(|ext| ext != "sp") || !path.is_file() || path.is_symlink() {
            return Err(format!("expected a regular .sp script: {}", path.display()));
        }
        let path = canonical(path)?;
        let text = read(&path)?;
        let meta = metadata(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self {
            source: crate::source_file(path.display().to_string(), text),
            path,
            meta,
        })
    }

    fn graph(self, fetch: bool) -> Result<(Graph, PathBuf), String> {
        let root = self.path.parent().unwrap();
        let entry = self
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| module_name(s))
            .unwrap_or("#entry");
        let manifest = Manifest {
            exports: None,
            package: Package {
                name: APP.into(),
                kind: Kind::Application,
                version: env!("CARGO_PKG_VERSION").into(),
                requires_spore: self.meta.requires_spore,
            },
            project: Some(Project {
                platform: self.meta.platform.unwrap(),
                default_entry: Some("app".into()),
                platform_packages: self.meta.platform_packages,
            }),
            platform: None,
            build: None,
            entries: BTreeMap::from([(
                "app".into(),
                Entry {
                    path: format!("{entry}.sp"),
                    binding: self.meta.entry.unwrap_or_else(|| "main".into()),
                },
            )]),
            dependencies: self.meta.dependencies,
        };
        let mut graph = Graph::new();
        visit_dependencies(&mut graph, &mut vec![], root, &manifest, false, fetch)?;
        let modules = siblings(&self.path, entry, self.source)?;
        graph.insert(
            APP.into(),
            PackageFiles {
                root: root.to_owned(),
                manifest,
                // The entry source already includes the inline manifest verbatim.
                inputs: vec![],
                modules,
            },
        );
        Ok((graph, self.path))
    }

    fn resolve(self, command: Option<Packages<'_>>) -> Result<Snapshot, String> {
        let (graph, path) = self.graph(command.is_some())?;
        resolve_graph(graph, APP.into(), command, Some(&path))
    }
}

pub enum ResolvedScript {
    Standalone(ParsedFiles),
    Application(Snapshot),
}

impl ResolvedScript {
    pub fn load(path: &Path) -> Result<Self, CheckFailure> {
        let script = Script::read(path).map_err(CheckFailure::Message)?;
        if script.meta.platform.is_none() {
            return ParsedFiles::from_script(script.source, script.meta.entry)
                .map(Self::Standalone);
        }
        script
            .resolve(None)
            .map(Self::Application)
            .map_err(CheckFailure::Message)
    }

    pub fn check_fill(self, id: &str, expression: &str) -> Result<crate::Fill, CheckFailure> {
        match self {
            Self::Standalone(files) => CheckedFiles::verify_fill(files.check(), id, expression),
            Self::Application(snapshot) => snapshot.check_fill(id, expression),
        }
    }

    pub fn check(self) -> Result<CheckedScript, CheckFailure> {
        self.check_with(None)
    }

    /// Check fresh inputs with an optional process-local termination snapshot.
    pub fn check_with(
        self,
        session: Option<&mut crate::CheckSession>,
    ) -> Result<CheckedScript, CheckFailure> {
        match self {
            Self::Standalone(files) => files.check_with(session).map(CheckedScript::Standalone),
            Self::Application(snapshot) => {
                snapshot.check_with(session).map(CheckedScript::Application)
            }
        }
    }
}

pub enum CheckedScript {
    Standalone(CheckedFiles),
    Application(Checked),
}

impl CheckedScript {
    #[cfg(feature = "native")]
    pub fn native_tests(&self) -> Result<crate::build::TestPlan, String> {
        match self {
            Self::Application(app) => app.suite(),
            Self::Standalone(plain) => plain.suite(),
        }
        .native()
    }

    pub fn load(path: &Path) -> Result<Self, CheckFailure> {
        ResolvedScript::load(path)?.check()
    }
}

pub fn why_script(path: &Path, name: &str) -> Result<Explanation, String> {
    let script = Script::read(path)?;
    if script.meta.platform.is_none() {
        return Err(format!("'{name}' is not a dependency of '{APP}'"));
    }
    let (graph, path) = script.graph(false)?;
    why_graph(graph, APP, name, Some(&path))
}

pub fn preview_script(path: &Path) -> Result<UpdatePlan, String> {
    Resolution::Update.preview_script(path)
}

impl Resolution {
    pub fn preview_script(self, path: &Path) -> Result<UpdatePlan, String> {
        let script = Script::read(path)?;
        if script.meta.platform.is_none() {
            return Ok(UpdatePlan::default());
        }
        let (graph, path) = script.graph(false)?;
        preview_graph(graph, APP, self, Some(&path))
    }
}

pub fn script_packages(path: &Path, command: Packages<'_>) -> Result<(), String> {
    if matches!(command, Packages::Add(_) | Packages::Remove(_)) {
        return Err("edit the script's [dependencies] block directly".into());
    }
    let script = Script::read(path)?;
    if script.meta.platform.is_some() {
        script.resolve(Some(command))?;
    }
    Ok(())
}
