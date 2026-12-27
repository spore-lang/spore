//! Input fingerprints and local storage shared by native builds and checks.
pub(crate) mod check;

use blake3::{Hash, Hasher};
use sporec_diagnostics::SourceFile;
use std::{
    env,
    fs::File,
    io,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(crate) const NATIVE: Cache = Cache {
    variable: "SPORE_NATIVE_CACHE",
    name: "native",
};
const CHECK: Cache = Cache {
    variable: "SPORE_CHECK_CACHE",
    name: "check",
};

pub(crate) struct Cache {
    variable: &'static str,
    name: &'static str,
}

impl Cache {
    pub(crate) fn open(&self, create: bool) -> Result<(PathBuf, bool)> {
        let root = env::var_os(self.variable).ok_or("not configured")?;
        let root = Path::new(&root).join(format!("spore-{}-v1", self.name));
        if !root.is_absolute() {
            return Err(format!("{} must be absolute", self.variable).into());
        }
        let read_only = match env::var(format!("{}_MODE", self.variable)).as_deref() {
            Ok("read-only") => true,
            Ok("read-write") | Err(env::VarError::NotPresent) => false,
            Ok("off") => return Err("disabled".into()),
            _ => return Err(format!("invalid {}_MODE", self.variable).into()),
        };
        #[cfg(unix)]
        {
            use std::{
                fs,
                os::unix::fs::{DirBuilderExt, MetadataExt},
            };
            if create && !read_only {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&root)?;
            }
            let meta = fs::symlink_metadata(&root)?;
            if !meta.is_dir()
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.mode() & 0o077 != 0
            {
                return Err(format!(
                    "expected a private, user-owned {} cache directory",
                    self.name
                )
                .into());
            }
        }
        if !cfg!(unix) {
            return Err(format!("{} caching requires Unix", self.name).into());
        }
        Ok((root, read_only))
    }

    pub(crate) fn report(&self, kind: &str, status: &str, detail: impl std::fmt::Display) {
        if env::var_os(format!("{}_REPORT", self.variable)).is_some_and(|s| s == "1") {
            eprintln!("sporec cache: {status} {kind} {detail}");
        }
    }

    pub(crate) fn compiler(&self) -> Hash {
        let mut key = Hasher::new_keyed(include_bytes!(concat!(env!("OUT_DIR"), "/compiler-id")));
        if let Some(salt) = env::var_os(format!("{}_SALT", self.variable)) {
            key.update(salt.as_encoded_bytes());
        }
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
