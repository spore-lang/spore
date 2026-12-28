//! Input fingerprints and local storage shared by native builds and checks.
pub(crate) mod check;

use blake3::{Hash, Hasher};
use sporec_diagnostics::SourceFile;
use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

// Both CLIs take one snapshot. Never read settings from the project or
// SPORE_HOME, which may point inside a checkout used for package fixtures.
pub(crate) static CACHE: LazyLock<Cache> = LazyLock::new(|| {
    Cache::load().unwrap_or_else(|reason| {
        eprintln!("sporec cache: disabled ({reason})");
        Cache::default()
    })
});

#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub(crate) struct Cache {
    enabled: Option<String>,
    dir: Option<PathBuf>,
    pub(crate) read_only: bool,
    report: bool,
    salt: String,
    pub(crate) native_bytes: Option<u64>,
}

impl Cache {
    fn load() -> Result<Self> {
        #[derive(serde::Deserialize)]
        struct User {
            #[serde(default)]
            cache: Cache,
        }

        let choice = env::var_os("SPORE_CACHE");
        if !cfg!(unix) || choice.as_deref() == Some("off".as_ref()) {
            return Ok(Self::default());
        }
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let mut cache = Self::default();
        if let Some(home) = &home {
            let path = home.join(".config/spore/config.toml");
            match fs::read_to_string(&path) {
                Ok(text) => {
                    cache = toml::from_str::<User>(&text)
                        .map_err(|e| format!("{}: {}", path.display(), e.message()))?
                        .cache;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(format!("{}: {e}", path.display()).into()),
            }
        }
        if let Some(choice) = choice {
            cache.enabled = Some(choice.into_string().map_err(|_| "invalid SPORE_CACHE")?);
        }
        match cache.enabled.as_deref() {
            None | Some("off") => return Ok(Self::default()),
            Some("native" | "check" | "all") => (),
            _ => return Err("expected native, check, all or off for cache selection".into()),
        }
        cache.dir = env::var_os("SPORE_CACHE_DIR")
            .map(PathBuf::from)
            .or(cache.dir)
            .or_else(|| home.map(|p| p.join(".cache/spore")));
        Ok(cache)
    }

    pub(crate) fn enabled(&self, name: &str) -> bool {
        matches!(self.enabled.as_deref(), Some(value) if value == "all" || value == name)
    }

    /// Inspection can find a configured but still empty store. Never create
    /// directories for stats, GC or a read-only lookup.
    pub(crate) fn directory(&self, name: &str, create: bool) -> Result<Option<PathBuf>> {
        if !self.enabled(name) {
            return Err(format!("{name} cache disabled").into());
        }
        let dir = self
            .dir
            .as_deref()
            .filter(|p| p.is_absolute())
            .ok_or("set SPORE_CACHE_DIR or cache.dir to an absolute path")?;
        let root = dir.join(format!("spore-{name}-v1"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, MetadataExt};
            if create && !self.read_only {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&root)?;
            }
            let meta = match fs::symlink_metadata(&root) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                result => result?,
            };
            if !meta.is_dir()
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.mode() & 0o077 != 0
            {
                return Err(
                    format!("expected a private, user-owned {name} cache directory").into(),
                );
            }
        }
        Ok(Some(root))
    }

    pub(crate) fn describe(&self, stats: &mut serde_json::Value) -> Result<()> {
        stats["enabled"] = self.enabled.as_deref().unwrap_or("off").into();
        stats["dir"] = self.dir.as_ref().map(|p| p.display().to_string()).into();
        stats["read_only"] = self.read_only.into();
        stats["report"] = self.report.into();
        if self.enabled("check") {
            stats["check"] = check::stats(self.directory("check", false)?)?;
        }
        Ok(())
    }

    pub(crate) fn report(&self, kind: &str, status: &str, detail: impl std::fmt::Display) {
        if self.report {
            eprintln!("sporec cache: {status} {kind} {detail}");
        }
    }

    pub(crate) fn compiler(&self) -> Hash {
        let mut key = Hasher::new_keyed(include_bytes!(concat!(env!("OUT_DIR"), "/compiler-id")));
        key.update(self.salt.as_bytes());
        key.finalize()
    }

    pub(crate) fn sources(
        &self,
        names: &[String],
        files: &[SourceFile],
        settings: impl serde::Serialize,
    ) -> serde_json::Result<Hash> {
        let mut hash = Hasher::new_keyed(self.compiler().as_bytes());
        hash.update(b"spore-sources-v1\0");
        // A checkout path is not a module identity. Order, names and the exact
        // bytes (including proofs and otherwise unreachable declarations) are.
        serde_json::to_writer(&mut hash, &(settings, names))?;
        for file in files {
            let bytes = file.contents().as_bytes();
            hash.update(&(bytes.len() as u64).to_le_bytes())
                .update(bytes);
        }
        Ok(hash.finalize())
    }
}

pub(crate) fn lock(root: &Path, name: &str) -> io::Result<File> {
    let path = root.join(format!("{name}.lock"));
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}
