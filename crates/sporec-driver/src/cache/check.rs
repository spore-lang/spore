//! A clean check has no payload. Keep the last 128 full fingerprints per
//! first byte, so one write replaces at most 4 KiB without scanning a store.
use super::{CHECK, Result, lock};
use crate::platform::ResolvedScript;
use blake3::{Hash, OUT_LEN};
use sporec_diagnostics::SourceFile;
use std::{
    fs::File,
    io::{self, Read, Write},
    ops::ControlFlow::{self, Break, Continue},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const LIMIT: usize = 128 * OUT_LEN;

pub(crate) struct Pending {
    _lock: File,
    path: PathBuf,
    keys: Vec<u8>,
    key: Hash,
}

pub(crate) fn lookup(target: &ResolvedScript) -> ControlFlow<&[SourceFile], Option<Pending>> {
    match probe(target) {
        Ok(result) => result,
        Err(reason) => {
            CHECK.report("check", "bypass", reason);
            Continue(None)
        }
    }
}

fn probe(target: &ResolvedScript) -> Result<ControlFlow<&[SourceFile], Option<Pending>>> {
    let (root, read_only) = CHECK.open(true)?;
    let (sources, key) = match target {
        ResolvedScript::Standalone(s) => (
            &s.sources,
            CHECK.sources(&s.names, &s.sources, ("check", &s.entry))?,
        ),
        ResolvedScript::Application(s) => (
            &s.sources,
            CHECK.sources(
                &s.names,
                &s.sources,
                ("check-project", s.manifest_key.as_bytes()),
            )?,
        ),
    };
    let stripe = format!("{:02x}", key.as_bytes()[0]);
    let path = root.join(&stripe);
    // A hit never waits for an unrelated check on this stripe. On a miss
    // lock and read once more, as another process may have just published.
    let mut producer = None;
    loop {
        let keys = read(&path)?;
        if keys.chunks_exact(OUT_LEN).any(|k| k == key.as_bytes()) {
            CHECK.report("check", "hit", key);
            return Ok(Break(sources));
        }
        if read_only || producer.is_some() {
            CHECK.report("check", "miss", key);
            return Ok(Continue(producer.map(|_lock| Pending {
                _lock,
                path,
                keys,
                key,
            })));
        }
        producer = Some(lock(&root, &stripe)?);
    }
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() => return Ok(vec![]),
        Ok(_) => (),
    }
    let mut keys = Vec::new();
    File::open(path)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut keys)?;
    if keys.len() > LIMIT || !keys.len().is_multiple_of(OUT_LEN) {
        keys.clear();
    }
    Ok(keys)
}

impl Pending {
    pub(crate) fn publish(self) {
        if let Err(reason) = self.save() {
            CHECK.report("check", "skip-store", reason);
        }
    }

    fn save(&self) -> io::Result<()> {
        let mut file = NamedTempFile::new_in(self.path.parent().unwrap())?;
        file.write_all(self.key.as_bytes())?;
        file.write_all(&self.keys[..self.keys.len().min(LIMIT - OUT_LEN)])?;
        file.persist(&self.path)?;
        Ok(())
    }
}
