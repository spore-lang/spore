//! Cache compiler outputs only. Never restore the result of checking a
//! program, authorizing a project, or running an application.
mod key;
mod store;

use super::{CheckedFiles, Object, Program, Result};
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

fn report(kind: &str, status: &str, detail: impl std::fmt::Display) {
    if env::var_os("SPORE_NATIVE_CACHE_REPORT").is_some_and(|s| s == "1") {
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
        match self.store.lookup(&key, "function") {
            Ok(Lookup::Hit(bytes)) => Some(Cow::Owned(bytes)),
            Ok(Lookup::Miss(lock)) => {
                self.pending.set(lock);
                None
            }
            Err(reason) => {
                report("function", "bypass", reason);
                None
            }
        }
    }

    fn insert(&mut self, stencil: &[u8], bytes: Vec<u8>) {
        let Some(_lock) = self.pending.take() else {
            return;
        };
        let key = blake3::keyed_hash(self.compiler.as_bytes(), stencil);
        match self.store.save(&key, &bytes) {
            Ok(()) => self.wrote = true,
            Err(reason) => report("function", "skip-store", reason),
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
            report("function", "bypass", reason);
            return Ok(checked.native_object()?);
        }
    };
    let result = checked.native_object_with_cache(&mut cache);
    if cache.wrote
        && let Err(reason) = cache.store.collect(true)
    {
        report("function", "gc", reason);
    }
    Ok(result?)
}

pub(super) fn write_app(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o777);
    file.write(true)
        .create_new(true)
        .open(dir.join("app"))?
        .write_all(bytes)
}

pub(super) fn managed(
    dir: &Path,
    program: Program,
    emit: impl FnOnce(Program) -> Result<()>,
) -> Result<()> {
    let kind = if program.is_project() {
        "project"
    } else {
        "managed"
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
    let (store, key, _lock) = match lookup() {
        Ok((_, _, Lookup::Hit(bytes))) => return Ok(write_app(dir, &bytes)?),
        Ok((_, _, Lookup::Miss(None))) => return emit(program),
        Ok((store, key, Lookup::Miss(Some(lock)))) => (store, key, lock),
        Err(reason) => {
            report(kind, "bypass", reason);
            return emit(program);
        }
    };
    emit(program)?;
    let save = || -> io::Result<()> {
        store.save(&key, &fs::read(dir.join("app"))?)?;
        store.collect(true)?;
        Ok(())
    };
    if let Err(reason) = save() {
        report(kind, "skip-store", reason);
    }
    Ok(())
}

pub(super) fn inspect(remove: bool) -> Result<()> {
    println!("{}", Store::open(false)?.collect(remove)?);
    Ok(())
}
