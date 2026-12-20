use super::{Result, report};
use blake3::Hash;
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;

const HEADER: usize = blake3::OUT_LEN;
const DEFAULT_BYTES: u64 = 512 * 1024 * 1024;

pub(super) struct Store {
    root: PathBuf,
    budget: u64,
    read_only: bool,
}

pub(super) enum Lookup {
    Hit(Vec<u8>),
    // Only the owner of the lock may publish. Read-only misses have no owner.
    Miss(Option<File>),
}

impl Store {
    pub(super) fn open(create: bool) -> Result<Self> {
        let root = env::var_os("SPORE_NATIVE_CACHE").ok_or("not configured")?;
        let root = Path::new(&root).join("spore-native-v1");
        if !root.is_absolute() {
            return Err("SPORE_NATIVE_CACHE must be absolute".into());
        }
        let read_only = match env::var("SPORE_NATIVE_CACHE_MODE").as_deref() {
            Ok("read-only") => true,
            Ok("read-write") | Err(env::VarError::NotPresent) => false,
            Ok("off") => return Err("disabled".into()),
            _ => return Err("invalid SPORE_NATIVE_CACHE_MODE".into()),
        };
        let budget = match env::var_os("SPORE_NATIVE_CACHE_BYTES") {
            Some(n) => n.to_string_lossy().parse()?,
            None => DEFAULT_BYTES,
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, MetadataExt};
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
                return Err("expected a private, user-owned native cache directory".into());
            }
        }
        if !cfg!(unix) {
            return Err("native caching requires Unix".into());
        }
        Ok(Self {
            root,
            budget,
            read_only,
        })
    }

    fn lock(&self, name: &str) -> io::Result<File> {
        let path = self.root.join(format!("{name}.lock"));
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        file.lock()?;
        Ok(file)
    }

    fn entry(&self, key: &Hash) -> PathBuf {
        self.root.join(format!("{key}.entry"))
    }

    pub(super) fn lookup(&self, key: &Hash, kind: &str) -> io::Result<Lookup> {
        // Bounded lock stripes survive eviction. A waiting builder rechecks
        // the entry after the producer has atomically published the bytes.
        let lock = if self.read_only {
            None
        } else {
            Some(self.lock(&format!("{:02x}", key.as_bytes()[0]))?)
        };
        if let Some(bytes) = self.read(key, kind)? {
            report(kind, "hit", key);
            Ok(Lookup::Hit(bytes))
        } else {
            report(kind, "miss", key);
            Ok(Lookup::Miss(lock))
        }
    }

    fn read(&self, key: &Hash, kind: &str) -> io::Result<Option<Vec<u8>>> {
        let path = self.entry(key);
        let meta = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        if !meta.is_file() || meta.len() > self.budget {
            return Ok(None);
        }
        let mut file = File::open(path)?;
        let mut sum = [0; HEADER];
        let mut bytes = vec![];
        if meta.len() > HEADER as u64 {
            file.read_exact(&mut sum)?;
            file.read_to_end(&mut bytes)?;
        }
        if bytes.is_empty() || sum != *blake3::keyed_hash(key.as_bytes(), &bytes).as_bytes() {
            report(kind, "corrupt", key);
            return Ok(None);
        }
        if !self.read_only {
            let _ = file.set_modified(SystemTime::now());
        }
        Ok(Some(bytes))
    }

    pub(super) fn save(&self, key: &Hash, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() as u64 + HEADER as u64 > self.budget {
            return Err(io::Error::other("artifact exceeds budget"));
        }
        let mut temp = NamedTempFile::new_in(&self.root)?;
        temp.write_all(blake3::keyed_hash(key.as_bytes(), bytes).as_bytes())?;
        temp.write_all(bytes)?;
        // GC must not remove a replacement based on the old entry's age.
        let _lock = self.lock("store")?;
        temp.persist(self.entry(key))?;
        Ok(())
    }

    pub(super) fn collect(&self, remove: bool) -> io::Result<serde_json::Value> {
        if self.read_only && remove {
            return Err(io::Error::other("read-only native cache"));
        }
        let _lock = if remove {
            Some(self.lock("store")?)
        } else {
            None
        };
        let mut entries = vec![];
        let mut total = 0u64;
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|s| s != "entry")
                || path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_none_or(|s| Hash::from_hex(s).is_err())
            {
                continue;
            }
            let meta = entry.metadata()?;
            if meta.is_file() {
                entries.push((meta.modified()?, path, meta.len()));
                total += meta.len();
            }
        }
        if total > self.budget {
            entries.sort_unstable();
        }
        let mut freed = 0;
        for (_, path, bytes) in &entries {
            if total - freed <= self.budget {
                break;
            }
            if remove {
                fs::remove_file(path)?;
            }
            freed += bytes;
        }
        Ok(serde_json::json!({
            "entries": entries.len(),
            "bytes": total,
            "budget": self.budget,
            "reclaimable": freed,
            "removed": if remove { freed } else { 0 },
        }))
    }
}
