//! The index selects source pins, never executable code or provider policy.
use super::git::{self, Package};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

mod solve;
mod tool;
pub(super) use solve::{Policy, locked, resolve};
pub use tool::Tool;
pub(super) use tool::load as tool;

const INDEX: &str = "https://github.com/spore-lang/spore-registry";

pub(super) type Requirements = BTreeMap<String, Vec<VersionReq>>;
pub(super) type Releases = BTreeMap<String, Release>;
pub(super) type Index = BTreeMap<String, Vec<Release>>;

#[derive(Default)]
struct Catalog {
    packages: Index,
    tools: Vec<Release>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Release {
    pub version: Version,
    pub git: String,
    pub rev: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default, skip_serializing)]
    yanked: bool,
}

fn validate_name(name: &str) -> Result<(), String> {
    if !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
    {
        return Err(format!("invalid registry name '{name}'"));
    }
    Ok(())
}

pub(super) fn requirement(name: &str, value: &str) -> Result<VersionReq, String> {
    validate_name(name)?;
    VersionReq::parse(value).map_err(|e| format!("invalid requirement for '{name}': {e}"))
}

impl Release {
    pub(super) fn source(&self) -> String {
        let mut source = format!("{}@{}", self.git, self.rev);
        if let Some(dir) = self.directory.as_deref().filter(|dir| !dir.is_empty()) {
            source.push('/');
            source.push_str(dir);
        }
        source
    }

    fn validate(&self, name: &str, tool: bool) -> Result<(), String> {
        validate_name(name)?;
        if tool != self.directory.is_some()
            || self.directory.as_ref().is_some_and(|dir| {
                !dir.is_empty()
                    && dir.split('/').any(|part| {
                        part.is_empty()
                            || !part
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                    })
            })
        {
            return Err(format!("invalid tool directory for '{name}'"));
        }
        git::validate(&self.git, &self.rev)?;
        if !self.version.build.is_empty()
            || self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(format!("invalid registry version or SHA-256 for '{name}'"));
        }
        for (dep, req) in &self.dependencies {
            requirement(dep, req)?;
        }
        Ok(())
    }

    pub(super) fn load(&self, fetch: bool, restore: &str) -> Result<Package, String> {
        let root = git::home()?.join("registry/sha256").join(&self.sha256);
        let path = root.join("sources");
        if let Ok(bytes) = fs::read(&path)
            && let Ok(mut pkg) = serde_json::from_slice::<Package>(&bytes)
            && pkg.lock.is_some() == self.directory.is_some()
            && digest(&pkg) == self.sha256
        {
            pkg.root = root;
            return Ok(pkg);
        }
        if !fetch {
            return Err(format!(
                "missing or corrupt package {}; run `{restore}`",
                self.sha256
            ));
        }
        let mut pkg = git::read_tree(&self.git, &self.rev, self.directory.as_deref())?;
        if self.directory.is_some() && pkg.lock.is_none() {
            return Err("registry tool requires a committed spore.lock".into());
        }
        if digest(&pkg) != self.sha256 {
            return Err(format!("SHA-256 mismatch for {}@{}", self.git, self.rev));
        }
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let file = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
        serde_json::to_writer(&file, &pkg).map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        pkg.root = root;
        Ok(pkg)
    }
}

// Hash the exact inputs in Git path order, independently of snapshot encoding.
fn digest(pkg: &Package) -> String {
    let mut hash = Sha256::new();
    if pkg.lock.is_some() {
        hash.update(b"spore-tool-v1\0");
    } else {
        hash.update(b"spore-package-v1\0");
    }
    let mut file = |path: &str, contents: &str| {
        for field in [path, contents] {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field.as_bytes());
        }
    };
    if let Some(lock) = &pkg.lock {
        file("spore.lock", lock);
    }
    file("spore.toml", &pkg.manifest);
    for (module, text) in &pkg.sources {
        file(&format!("src/{module}.sp"), text);
    }
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

fn index(tool: Option<&str>) -> Result<Catalog, String> {
    if let Some(path) = env::var_os("SPORE_REGISTRY") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("SPORE_REGISTRY must be an absolute path to a trusted Git checkout".into());
        }
        let dir = git::git(
            &path,
            &["--git-dir=.git", "rev-parse", "--absolute-git-dir"],
        )?;
        let dir = std::str::from_utf8(&dir).map_err(|e| e.to_string())?;
        return read_index(Path::new(dir.trim_end()), "HEAD", tool);
    }
    let repo = tempfile::tempdir().map_err(|e| e.to_string())?;
    git::fetch(repo.path(), INDEX, "refs/heads/main")?;
    read_index(repo.path(), "FETCH_HEAD", tool)
}

fn read_index(repo: &Path, revision: &str, tool: Option<&str>) -> Result<Catalog, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Config {
        format: u32,
    }

    // An unrelated tool must not block package resolution. When a tool is
    // requested, its records and dependency pins must come from one Git tree.
    let mut args = vec!["ls-tree", "-rz", revision, "--", "config.toml", "packages"];
    let path = tool.map(|name| format!("tools/{name}"));
    args.extend(path.as_deref());
    let tree = git::git(repo, &args)?;
    let mut catalog = Catalog::default();
    let mut format = None;
    for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let text = std::str::from_utf8(entry).map_err(|e| e.to_string())?;
        let (object, path) = text.split_once('\t').ok_or("invalid registry tree")?;
        let source = git::blob(repo, object, path)?;
        if path == "config.toml" {
            let config: Config = toml::from_str(&source).map_err(|e| format!("{path}: {e}"))?;
            format = Some(config.format);
            continue;
        }
        let release: Release = toml::from_str(&source).map_err(|e| format!("{path}: {e}"))?;
        let (kind, rest) = path.split_once('/').ok_or("invalid registry path")?;
        let (name, file) = rest
            .split_once('/')
            .ok_or("invalid registry release path")?;
        if file != format!("{}.toml", release.version) {
            return Err(format!("registry path and version disagree: {path}"));
        }
        release.validate(name, kind == "tools")?;
        match kind {
            "tools" if tool == Some(name) => catalog.tools.push(release),
            "packages" => catalog
                .packages
                .entry(name.to_owned())
                .or_default()
                .push(release),
            _ => return Err(format!("unexpected registry path: {path}")),
        }
    }
    if format != Some(1) {
        return Err("missing or unsupported registry config.toml".into());
    }
    for versions in catalog.packages.values_mut().chain([&mut catalog.tools]) {
        versions.sort_by(|a, b| b.version.cmp(&a.version));
    }
    Ok(catalog)
}
