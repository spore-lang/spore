use blake3::{Hash, Hasher};
use std::{env, fs, io};

pub(super) fn compiler() -> io::Result<Hash> {
    // The runtime and providers are part of this executable, not additional
    // files whose identity must be resolved against the build environment.
    let mut hash = Hasher::new();
    hash.update_reader(fs::File::open(env::current_exe()?)?)?;
    let mut key = Hasher::new_keyed(hash.finalize().as_bytes());
    if let Some(salt) = env::var_os("SPORE_NATIVE_CACHE_SALT") {
        key.update(salt.as_encoded_bytes());
    }
    Ok(key.finalize())
}
