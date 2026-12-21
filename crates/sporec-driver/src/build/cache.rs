//! Cache compiler outputs only. Never restore the result of checking a
//! program, authorizing a project, or running an application.
mod key;
mod store;

use super::{APP, Artifact, CheckedFiles, Object, Program, Result};
use blake3::Hash;
use sporec_codegen::aot::CacheKvStore;
use std::{
    borrow::Cow,
    cell::Cell,
    env, fs,
    io::{self, Write},
    path::Path,
};
use store::{Lookup, Store};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Function,
    Managed,
    Project,
}

fn report(kind: Kind, status: &str, detail: impl std::fmt::Display) {
    if env::var_os("SPORE_NATIVE_CACHE_REPORT").is_some_and(|s| s == "1") {
        let kind = match kind {
            Kind::Function => "function",
            Kind::Managed => "managed",
            Kind::Project => "project",
        };
        eprintln!("sporec cache: {status} {kind} {detail}");
    }
}

struct Functions {
    store: Store,
    compiler: Hash,
    pending: Cell<Option<fs::File>>,
    wrote: bool,
}

impl CacheKvStore for Functions {
    fn get(&self, stencil: &[u8]) -> Option<Cow<'_, [u8]>> {
        // Cranelift owns the stencil key, including ISA, flags and signature.
        let key = blake3::keyed_hash(self.compiler.as_bytes(), stencil);
        self.pending.set(None);
        match self.store.lookup(&key, Kind::Function) {
            Ok(Lookup::Hit(bytes, _)) => Some(Cow::Owned(bytes)),
            Ok(Lookup::Miss(lock)) => {
                self.pending.set(lock);
                None
            }
            Err(reason) => {
                report(Kind::Function, "bypass", reason);
                None
            }
        }
    }

    fn insert(&mut self, stencil: &[u8], bytes: Vec<u8>) {
        let Some(_lock) = self.pending.take() else {
            return;
        };
        let key = blake3::keyed_hash(self.compiler.as_bytes(), stencil);
        match self.store.save(&key, Kind::Function, &bytes) {
            Ok(_) => self.wrote = true,
            Err(reason) => report(Kind::Function, "skip-store", reason),
        }
    }
}

pub(super) fn object(checked: &CheckedFiles) -> Result<Object> {
    let setup = Store::open(true).and_then(|store| {
        Ok(Functions {
            store,
            compiler: key::compiler()?,
            pending: Cell::new(None),
            wrote: false,
        })
    });
    let mut cache = match setup {
        Ok(cache) => cache,
        Err(reason) => {
            report(Kind::Function, "bypass", reason);
            return Ok(checked.native_object()?);
        }
    };
    let result = checked.native_object_with_cache(&mut cache);
    if cache.wrote
        && let Err(reason) = cache.store.collect(true)
    {
        report(Kind::Function, "gc", reason);
    }
    Ok(result?)
}

pub(super) fn write_app(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o777);
    file.write(true)
        .create_new(true)
        .open(dir.join(APP))?
        .write_all(bytes)
}

pub(super) fn managed(program: Program, parent: &Path) -> Result<Artifact> {
    let kind = if program.is_project() {
        Kind::Project
    } else {
        Kind::Managed
    };
    let lookup = || -> Result<_> {
        let store = Store::open(true)?;
        // The lowered program includes the selected provider and grants. A
        // separate domain avoids collisions with the scalar stencil keyspace.
        let mut hash = blake3::Hasher::new_keyed(key::compiler()?.as_bytes());
        hash.update(b"spore-app-v1").update(&program.key()?);
        let key = hash.finalize();
        let entry = store.lookup(&key, kind)?;
        Ok((store, key, entry))
    };
    let pending = match lookup() {
        Ok((store, key, Lookup::Hit(bytes, _lease))) => {
            return Ok(Artifact::Cached {
                path: store.app(&key),
                bytes,
                _lease,
            });
        }
        Ok((_, _, Lookup::Miss(None))) => None,
        Ok((store, key, Lookup::Miss(Some(lock)))) => Some((store, key, lock)),
        Err(reason) => {
            report(kind, "bypass", reason);
            None
        }
    };
    let dir = tempfile::tempdir_in(parent)?;
    super::link(dir.path(), program)?;
    if let Some((store, key, _lock)) = pending {
        let save = || -> io::Result<_> {
            let bytes = fs::read(dir.path().join(APP))?;
            let _lease = store.save(&key, kind, &bytes)?;
            store.collect(true)?;
            Ok(Artifact::Cached {
                path: store.app(&key),
                bytes,
                _lease,
            })
        };
        match save() {
            Ok(app) => return Ok(app),
            Err(reason) => report(kind, "skip-store", reason),
        }
    }
    Ok(Artifact::Staged(dir))
}

pub(super) fn inspect(remove: bool) -> Result<()> {
    println!("{}", Store::open(false)?.collect(remove)?);
    Ok(())
}
