use blake3::{Hash, Hasher};
use sporec_diagnostics::SourceFile;
use std::env;

pub(super) fn compiler() -> Hash {
    let mut key = Hasher::new_keyed(include_bytes!(concat!(env!("OUT_DIR"), "/compiler-id")));
    if let Some(salt) = env::var_os("SPORE_NATIVE_CACHE_SALT") {
        key.update(salt.as_encoded_bytes());
    }
    key.finalize()
}

pub(super) fn sources(
    names: &[String],
    files: &[SourceFile],
    settings: impl serde::Serialize,
) -> serde_json::Result<Hash> {
    let mut hash = Hasher::new_keyed(compiler().as_bytes());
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
