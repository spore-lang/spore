use super::{Kind, Result, report};
use crate::{
    build::slots,
    cache::{CACHE, lock},
};
use blake3::Hash;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;

const HEADER: usize = blake3::OUT_LEN;

fn budget() -> u64 {
    CACHE.native_bytes.unwrap_or(512 * 1024 * 1024)
}

// Automatic collection after a write needs no JSON allocation.
#[derive(Default, serde::Serialize)]
pub(super) struct Usage {
    entries: usize,
    bytes: u64,
    budget: u64,
    reclaimable: u64,
    removed: u64,
}

fn digest(key: &Hash, kind: Kind, bytes: &[u8]) -> Hash {
    if kind == Kind::Function {
        return blake3::keyed_hash(key.as_bytes(), bytes);
    }
    // Most of the reserved text is zero. Compare every padding
    // block, hashing its exact length instead of hashing megabytes of zeros.
    // Derive the split from the bytes, never from an untrusted code length.
    let slot = slots(bytes.len()).next().unwrap_or(0..0);
    let (mut prefix, suffix) = bytes.split_at(slot.end);
    const ZERO: &[u8] = &[0; 16 * 1024];
    while prefix.len() >= slot.start + ZERO.len() && prefix.ends_with(ZERO) {
        prefix = &prefix[..prefix.len() - ZERO.len()];
    }
    blake3::Hasher::new_keyed(key.as_bytes())
        .update(&(bytes.len() as u64).to_le_bytes())
        .update(&(prefix.len() as u64).to_le_bytes())
        .update(prefix)
        .update(suffix)
        .finalize()
}

pub(super) struct Store {
    root: PathBuf,
    budget: u64,
    read_only: bool,
}

pub(super) enum Lookup {
    Hit(Vec<u8>, File),
    // Only the owner of the lock may publish. Read-only misses have no owner.
    Miss(Option<File>),
}

impl Store {
    pub(super) fn open() -> Result<Self> {
        let root = CACHE
            .directory("native", true)?
            .ok_or("missing native cache")?;
        Ok(Self::new(root))
    }

    fn new(root: PathBuf) -> Self {
        Self {
            root,
            budget: budget(),
            read_only: CACHE.read_only,
        }
    }

    pub(super) fn inspect(remove: bool) -> Result<serde_json::Value> {
        if remove && CACHE.read_only {
            return Err("read-only native cache".into());
        }
        let usage = match CACHE.directory("native", false)? {
            Some(root) => Self::new(root).collect(remove)?,
            None => Usage {
                budget: budget(),
                ..Usage::default()
            },
        };
        Ok(serde_json::to_value(usage)?)
    }

    fn entry(&self, key: &Hash, kind: Kind) -> PathBuf {
        // Older collectors may remove any .entry without taking a lease.
        let ext = if kind == Kind::Function {
            "entry"
        } else {
            "digest"
        };
        self.root.join(format!("{key}.{ext}"))
    }

    pub(super) fn app(&self, key: &Hash) -> PathBuf {
        self.root.join(format!("{key}.bin"))
    }

    pub(super) fn lookup(&self, key: &Hash, kind: Kind) -> io::Result<Lookup> {
        // Bounded lock stripes survive eviction. A waiting builder rechecks
        // the entry after the producer has atomically published the bytes.
        let lock = if self.read_only {
            None
        } else {
            Some(lock(&self.root, &format!("{:02x}", key.as_bytes()[0]))?)
        };
        if let Some((bytes, file)) = self.read(key, kind)? {
            report(kind, "hit", key);
            Ok(Lookup::Hit(bytes, file))
        } else {
            Ok(Lookup::Miss(lock))
        }
    }

    fn read(&self, key: &Hash, kind: Kind) -> io::Result<Option<(Vec<u8>, File)>> {
        let path = self.entry(key, kind);
        let meta = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        if !meta.is_file() || meta.len() > self.budget {
            return Ok(None);
        }
        let mut file = File::open(path)?;
        let mut sum = [0; HEADER];
        if meta.len() < HEADER as u64 || (kind != Kind::Function && meta.len() != HEADER as u64) {
            report(kind, "corrupt", key);
            return Ok(None);
        }
        file.read_exact(&mut sum)?;
        let mut bytes = vec![];
        if kind == Kind::Function {
            file.read_to_end(&mut bytes)?;
        } else {
            file.lock_shared()?;
            let app = self.app(key);
            let meta = match fs::symlink_metadata(&app) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                other => other?,
            };
            if !meta.is_file() || meta.len() > self.budget - HEADER as u64 {
                return Ok(None);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if file.metadata()?.nlink() != 1
                    || meta.uid() != rustix::process::geteuid().as_raw()
                    || meta.mode() & 0o7777 != 0o500
                    || meta.nlink() != 1
                {
                    return Ok(None);
                }
            }
            bytes = fs::read(app)?;
        }
        if bytes.is_empty() || sum != *digest(key, kind, &bytes).as_bytes() {
            report(kind, "corrupt", key);
            return Ok(None);
        }
        if !self.read_only {
            let _ = file.set_modified(SystemTime::now());
        }
        Ok(Some((bytes, file)))
    }

    pub(super) fn save(&self, key: &Hash, kind: Kind, bytes: &[u8]) -> io::Result<File> {
        if bytes.len() as u64 + HEADER as u64 > self.budget {
            return Err(io::Error::other("artifact exceeds budget"));
        }
        let mut temp = NamedTempFile::new_in(&self.root)?;
        temp.write_all(digest(key, kind, bytes).as_bytes())?;
        // The loader needs the original, signed bytes at offset zero. Keep
        // only the keyed digest in the entry for a runnable application.
        let app = if kind != Kind::Function {
            temp.as_file().lock_shared()?;
            let mut app = NamedTempFile::new_in(&self.root)?;
            app.write_all(bytes)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                app.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o500))?;
            }
            Some(app.into_temp_path())
        } else {
            temp.write_all(bytes)?;
            None
        };
        // GC must not remove a replacement based on the old entry's age.
        let _lock = lock(&self.root, "store")?;
        let path = self.entry(key, kind);
        let Some(app) = app else {
            return Ok(temp.persist(path)?);
        };
        // Repair must respect the old readers, too. Unlink the old binary
        // before a read-only lookup can lease its replacement's digest.
        let old;
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                old = File::open(&path)?;
                old.try_lock()?;
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        let binary = self.app(key);
        remove_app(&binary)?;
        let entry = temp.persist(path)?;
        app.persist(binary)?;
        Ok(entry)
    }

    pub(super) fn collect(&self, remove: bool) -> io::Result<Usage> {
        if self.read_only && remove {
            return Err(io::Error::other("read-only native cache"));
        }
        let _lock = if remove {
            Some(lock(&self.root, "store")?)
        } else {
            None
        };
        let mut entries = vec![];
        let mut total = 0u64;
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            let app = match path.extension().and_then(|s| s.to_str()) {
                Some("entry") => None,
                Some("digest") => Some(path.with_extension("bin")),
                _ => continue,
            };
            if path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_none_or(|s| Hash::from_hex(s).is_err())
            {
                continue;
            }
            let meta = entry.metadata()?;
            if meta.is_file() {
                let mut size = meta.len();
                if let Some(app) = &app {
                    match app.symlink_metadata() {
                        Ok(meta) if meta.is_file() => size += meta.len(),
                        Ok(_) => continue,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                        Err(e) => return Err(e),
                    }
                }
                entries.push((meta.modified()?, path, size, app));
                total += size;
            }
        }
        if total > self.budget {
            entries.sort_unstable();
        }
        let mut freed = 0;
        for (_, path, bytes, app) in &entries {
            if total - freed <= self.budget {
                break;
            }
            // On macOS, unlinking even just after spawn can kill the child
            // during startup. Skip live entries without blocking other GC.
            let lease;
            if app.is_some() {
                lease = File::open(path)?;
                match lease.try_lock() {
                    Ok(()) => (),
                    Err(fs::TryLockError::WouldBlock) => continue,
                    Err(fs::TryLockError::Error(e)) => return Err(e),
                }
            }
            if remove {
                if let Some(app) = app {
                    remove_app(app)?;
                }
                fs::remove_file(path)?;
            }
            freed += bytes;
        }
        Ok(Usage {
            entries: entries.len(),
            bytes: total,
            budget: self.budget,
            reclaimable: freed,
            removed: if remove { freed } else { 0 },
        })
    }
}

fn remove_app(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
