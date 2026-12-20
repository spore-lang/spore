//! Cache compiler outputs only. Never restore the result of checking a
//! program, authorizing a project, or running an application.
mod key;
mod store;

use super::{CheckedFiles, Object, Result};
use blake3::Hash;
use sporec_codegen::aot::CacheKvStore;
use std::{borrow::Cow, cell::Cell, env, fs, io, path::Path};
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

pub(super) fn managed(
    dir: &Path,
    source: &str,
    sdk: &Path,
    host: Option<&Path>,
    emit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let kind = if host.is_some() { "project" } else { "managed" };
    let output = dir.join("app");
    let lookup = || -> Result<_> {
        let store = Store::open(true)?;
        let key = key::managed(dir, source, sdk, host)?;
        let entry = store.lookup(&key, kind)?;
        Ok((store, key, entry))
    };
    let (store, key, _lock) = match lookup() {
        Ok((_, _, Lookup::Hit(bytes))) => {
            // Recreate a normal linker output under the caller's umask, not
            // a hard link whose contents or permissions affect future hits.
            use io::Write;
            let mut file = fs::File::options();
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o777);
            file.write(true)
                .create_new(true)
                .open(output)?
                .write_all(&bytes)?;
            return Ok(());
        }
        Ok((_, _, Lookup::Miss(None))) => return emit(),
        Ok((store, key, Lookup::Miss(Some(lock)))) => (store, key, lock),
        Err(reason) => {
            report(kind, "bypass", reason);
            return emit();
        }
    };
    emit()?;
    let save = || -> io::Result<()> {
        // An SDK rebuild can replace its libraries while rustc is running.
        if key::managed(dir, source, sdk, host)? != key {
            return Err(io::Error::other("inputs changed"));
        }
        store.save(&key, &fs::read(output)?)?;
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

#[cfg(all(test, unix))]
#[test]
fn project_keys_separate_builder_grants_provider_and_transitive_libraries() {
    use super::project::Project;
    use serde_json::{from_value, json};
    let root = tempfile::tempdir().unwrap();
    let sdk = root.path();
    let host = sdk.join("libspore_batch.rlib");
    let dep = sdk.join("deps/libtransitive.rlib");
    fs::create_dir(sdk.join("deps")).unwrap();
    fs::write(sdk.join("libspore_rt.rlib"), b"rt").unwrap();
    fs::write(&host, b"provider1").unwrap();
    fs::write(&dep, b"one").unwrap();
    let action = |read: bool, terminal: bool, exec: Option<(usize, &str)>| {
        let project: Project = from_value(json!({
            "names": ["app::main", "basic-cli::bridge", "basic-cli::native"],
            "sources": ["fn main() ~> Int { 42 }",
                "pub type Exports { pub field run: () ~> Int; } pub fn connect(app: () ~> Int) -> Exports { Exports { run: app } }",
                "pub fn argv() ~> List[Str];"],
            "imports": [{}, {}, {}],
            "entry": "app::main.main", "adapter": "basic-cli::bridge.connect", "host": "basic-cli::native"
        })).unwrap();
        let grants =
            from_value(json!({"read_argv":read, "terminal":terminal, "exec_argv":exec})).unwrap();
        let source = project.compile(grants).unwrap();
        key::managed(sdk, &source, sdk, Some(&host)).unwrap()
    };
    let denied = action(false, false, None);
    assert_eq!(denied, action(false, false, None));
    assert_ne!(denied, action(true, false, None));
    assert_ne!(denied, action(false, true, None));
    assert_ne!(denied, action(false, false, Some((1, ":::"))));
    fs::write(&host, b"provider2").unwrap();
    let changed = action(false, false, None);
    assert_ne!(denied, changed);
    fs::write(&dep, b"two").unwrap();
    assert_ne!(changed, action(false, false, None));
}
