//! Only a fully checked, warning-free build can populate the source cache.
//! Neither diagnostics, runtime grants nor application results are restored.
mod store;

use super::{APP, Artifact, CheckedFiles, Entry, Host, Object, Program, Result};
use crate::{
    CheckFailure,
    cache::CACHE,
    check::ParsedFiles,
    cli,
    platform::{Bindings, Snapshot},
};
use blake3::Hash;
use sporec_codegen::aot::CacheKvStore;
use std::{
    borrow::Cow,
    cell::Cell,
    fs,
    io::{self, Write},
    ops::ControlFlow::{self, Break, Continue},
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
    let label = match kind {
        Kind::Function => "function",
        Kind::Managed => "managed",
        Kind::Project => "project",
    };
    CACHE.report(label, status, detail);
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
                report(Kind::Function, "miss", key);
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
    let setup = Store::open().map(|store| Functions {
        store,
        compiler: CACHE.compiler(),
        pending: Cell::new(None),
        wrote: false,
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

struct Pending {
    store: Store,
    key: Hash,
    kind: Kind,
    lock: Option<fs::File>,
}

enum Plan {
    Ready(Artifact),
    Link(Box<Program>, Option<Pending>),
}

/// A hit owns its lease. A miss keeps the producer lock through checking
/// and linking, so waiting callers never have to check a second time.
pub struct Prepared(Plan);

fn lookup(
    kind: Kind,
    fingerprint: impl FnOnce() -> Result<Hash>,
) -> ControlFlow<Prepared, Option<Pending>> {
    let probe = || -> Result<_> {
        let store = Store::open()?;
        let key = fingerprint()?;
        let entry = store.lookup(&key, kind)?;
        Ok((store, key, entry))
    };
    match probe() {
        Ok((store, key, Lookup::Hit(bytes, _lease))) => {
            Break(Prepared(Plan::Ready(Artifact::Cached {
                path: store.app(&key),
                bytes,
                _lease,
            })))
        }
        Ok((store, key, Lookup::Miss(lock))) => Continue(Some(Pending {
            store,
            key,
            kind,
            lock,
        })),
        Err(reason) => {
            report(kind, "bypass", reason);
            Continue(None)
        }
    }
}

impl From<Program> for Prepared {
    fn from(program: Program) -> Self {
        let kind = if program.is_project() {
            Kind::Project
        } else {
            Kind::Managed
        };
        match lookup(kind, || {
            let mut hash = blake3::Hasher::new_keyed(CACHE.compiler().as_bytes());
            hash.update(b"spore-app-v1").update(&program.key()?);
            Ok(hash.finalize())
        }) {
            Break(hit) => hit,
            Continue(pending) => Self(Plan::Link(Box::new(program), pending)),
        }
    }
}

impl Prepared {
    pub fn standalone(
        files: ParsedFiles,
        host: Host,
        json: bool,
    ) -> std::result::Result<Self, CheckFailure> {
        let probe = lookup(Kind::Managed, || {
            Ok(CACHE.sources(
                &files.names,
                &files.sources,
                ("standalone", &files.entry, host),
            )?)
        });
        Self::checked(probe, || {
            let checked = files.check()?;
            cli::report_warnings(&checked.sources, &checked.warnings, json);
            let program = checked.native(host).map_err(CheckFailure::Message)?;
            Ok((program, checked.warnings.is_empty()))
        })
    }

    pub fn project<S>(
        snapshot: Snapshot,
        bindings: &Bindings<S>,
        entry: Entry,
    ) -> std::result::Result<Self, CheckFailure> {
        let probe = lookup(Kind::Project, || {
            Ok(CACHE.sources(
                &snapshot.names,
                &snapshot.sources,
                (
                    "project",
                    snapshot.manifest_key.as_bytes(),
                    bindings.interface(),
                    &entry,
                ),
            )?)
        });
        Self::checked(probe, || {
            let checked = snapshot.check()?;
            cli::report_warnings(&checked.sources, &checked.warnings, false);
            let program = checked
                .native(bindings, entry)
                .map_err(CheckFailure::Message)?;
            Ok((program, checked.warnings.is_empty()))
        })
    }

    fn checked(
        probe: ControlFlow<Self, Option<Pending>>,
        compile: impl FnOnce() -> std::result::Result<(Program, bool), CheckFailure>,
    ) -> std::result::Result<Self, CheckFailure> {
        let pending = match probe {
            Break(hit) => return Ok(hit),
            Continue(pending) => pending,
        };
        let (program, clean) = compile()?;
        if !clean && pending.is_some() {
            // Regenerate warnings for the current paths and output format.
            // Release the stripe before probing the lowered cache.
            drop(pending);
            return Ok(program.into());
        }
        Ok(Self(Plan::Link(Box::new(program), pending)))
    }

    pub(super) fn finish(self, parent: &Path) -> Result<Artifact> {
        let (program, pending) = match self.0 {
            Plan::Ready(app) => return Ok(app),
            Plan::Link(program, pending) => (program, pending),
        };
        if let Some(pending) = &pending {
            report(pending.kind, "miss", pending.key);
        }
        let dir = tempfile::tempdir_in(parent)?;
        super::link(dir.path(), *program)?;
        if let Some(Pending {
            store,
            key,
            kind,
            lock: Some(_lock),
        }) = pending
        {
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
}

pub(super) fn inspect(remove: bool) -> Result<()> {
    // Preserve the native counters at the top level for existing consumers.
    let mut stats = if remove || CACHE.enabled("native") {
        Store::inspect(remove)?
    } else {
        serde_json::json!({})
    };
    if !remove {
        CACHE.describe(&mut stats)?;
    }
    println!("{stats}");
    Ok(())
}
