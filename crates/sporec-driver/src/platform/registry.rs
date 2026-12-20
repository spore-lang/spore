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
pub(super) use solve::{Policy, resolve};

const INDEX: &str = "https://github.com/spore-lang/spore-registry";

pub(super) type Requirements = BTreeMap<String, Vec<VersionReq>>;
pub(super) type Releases = BTreeMap<String, Release>;
type Index = BTreeMap<String, Vec<Release>>;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Release {
    pub version: Version,
    pub git: String,
    pub rev: String,
    pub sha256: String,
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
    fn validate(&self, name: &str) -> Result<(), String> {
        validate_name(name)?;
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

    pub(super) fn load(&self, fetch: bool) -> Result<Package, String> {
        let root = git::home()?.join("registry/sha256").join(&self.sha256);
        let path = root.join("sources");
        if let Ok(bytes) = fs::read(&path)
            && let Ok(mut pkg) = serde_json::from_slice::<Package>(&bytes)
            && digest(&pkg) == self.sha256
        {
            pkg.root = root;
            return Ok(pkg);
        }
        if !fetch {
            return Err(format!(
                "missing or corrupt package {}; run `spore fetch`",
                self.sha256
            ));
        }
        let mut pkg = git::load(&self.git, &self.rev, true)?;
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
    hash.update(b"spore-package-v1\0");
    let mut file = |path: &str, contents: &str| {
        for field in [path, contents] {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field.as_bytes());
        }
    };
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

fn index() -> Result<Index, String> {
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
        return read_index(Path::new(dir.trim_end()), "HEAD");
    }
    let repo = tempfile::tempdir().map_err(|e| e.to_string())?;
    git::fetch(repo.path(), INDEX, "refs/heads/main")?;
    read_index(repo.path(), "FETCH_HEAD")
}

fn read_index(repo: &Path, revision: &str) -> Result<Index, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Config {
        format: u32,
    }

    let tree = git::git(
        repo,
        &["ls-tree", "-rz", revision, "--", "config.toml", "packages"],
    )?;
    let mut index = Index::new();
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
        let name = path
            .split('/')
            .nth(1)
            .ok_or("invalid registry package path")?;
        if path != format!("packages/{name}/{}.toml", release.version) {
            return Err(format!("registry path and version disagree: {path}"));
        }
        release.validate(name)?;
        index.entry(name.to_owned()).or_default().push(release);
    }
    if format != Some(1) {
        return Err("missing or unsupported registry config.toml".into());
    }
    for versions in index.values_mut() {
        versions.sort_by(|a, b| b.version.cmp(&a.version));
    }
    Ok(index)
}
