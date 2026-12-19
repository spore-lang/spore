//! Fingerprint inputs by role and content, not checkout or output path.
use blake3::{Hash, Hasher};
use std::{env, fs, io, path::Path, process::Command};

pub(super) fn compiler() -> io::Result<Hash> {
    // Scope the private stencil encoding, codegen options and target ABI
    // even when two development builds have the same package version.
    let mut key = Key(Hasher::new());
    key.file(&env::current_exe()?)?;
    if let Some(salt) = env::var_os("SPORE_NATIVE_CACHE_SALT") {
        key.part(salt.as_encoded_bytes());
    }
    Ok(key.0.finalize())
}

pub(super) fn managed(
    dir: &Path,
    source: &str,
    sdk: &Path,
    host: Option<&Path>,
) -> io::Result<Hash> {
    let mut key = Key(Hasher::new_keyed(compiler()?.as_bytes()));
    // Generated Rust includes the checked platform adapter and grants.
    key.part(if host.is_some() {
        b"project"
    } else {
        b"managed"
    });
    key.part(source.as_bytes());
    key.library(&sdk.join("libspore_rt.rlib"))?;
    if let Some(host) = host {
        key.library(host)?;
    }
    key.tool(dir, "rustc", "-vV")?;
    key.tool(dir, "cc", "--version")?;
    key.tool(dir, "ld", "-v")?;
    for name in [
        "SDKROOT",
        "DEVELOPER_DIR",
        "MACOSX_DEPLOYMENT_TARGET",
        "LIBRARY_PATH",
        "LD_LIBRARY_PATH",
        "LD_RUN_PATH",
        "DYLD_LIBRARY_PATH",
        "COMPILER_PATH",
        "GCC_EXEC_PREFIX",
        "RUSTUP_TOOLCHAIN",
        "RUSTFLAGS",
        "SOURCE_DATE_EPOCH",
    ] {
        if let Some(value) = env::var_os(name) {
            key.part(name.as_bytes());
            key.part(value.as_encoded_bytes());
        }
    }
    Ok(key.0.finalize())
}

struct Key(Hasher);

impl Key {
    fn part(&mut self, bytes: &[u8]) {
        self.0
            .update(&(bytes.len() as u64).to_le_bytes())
            .update(bytes);
    }

    fn file(&mut self, path: &Path) -> io::Result<()> {
        let meta = fs::metadata(path)?;
        if !meta.is_file() {
            return Err(io::Error::other("non-file compiler input"));
        }
        let file = fs::File::open(path)?;
        self.0
            .update(&meta.len().to_le_bytes())
            .update_reader(file)?;
        Ok(())
    }

    fn library(&mut self, path: &Path) -> io::Result<()> {
        self.part(path.file_name().unwrap().as_encoded_bytes());
        self.file(path)?;
        // rustc can resolve transitive crates from either -L directory.
        // Include candidates by name and content, including newly added ones.
        let deps = path.parent().unwrap().join("deps");
        let mut files = vec![];
        for entry in fs::read_dir(deps)? {
            let path = entry?.path();
            if matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("rlib" | "rmeta" | "dylib" | "so" | "a" | "dll")
            ) {
                files.push(path);
            }
        }
        files.sort_unstable();
        self.part(&(files.len() as u64).to_le_bytes());
        for path in files {
            self.part(path.file_name().unwrap().as_encoded_bytes());
            self.file(&path)?;
        }
        Ok(())
    }

    fn tool(&mut self, dir: &Path, name: &str, version: &str) -> io::Result<()> {
        let path = env::var_os("PATH").ok_or_else(|| io::Error::other("no tool search path"))?;
        let tool = env::split_paths(&path)
            .map(|p| dir.join(p).join(name))
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::other(format!("cannot identify {name}")))?;
        self.file(&tool)?;
        let info = Command::new(std::path::absolute(tool)?)
            .arg(version)
            .current_dir(dir)
            .output()?;
        if !info.status.success() {
            return Err(io::Error::other(format!("unknown {name} version")));
        }
        self.part(&info.stdout);
        self.part(&info.stderr);
        Ok(())
    }
}
