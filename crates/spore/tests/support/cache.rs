use std::{ffi::OsString, fs, path::Path};

/// Share the store, but never rewrite a running child's configuration.
/// The enclosing test owns the temporary root and removes all the homes.
pub fn env(root: &Path, options: &str) -> [(&'static str, OsString); 3] {
    let home = tempfile::tempdir_in(root).unwrap().keep();
    let dir = home.join(".config/spore");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("config.toml"), format!("[cache]\n{options}\n")).unwrap();
    [
        ("HOME", home.into_os_string()),
        ("SPORE_CACHE", "all".into()),
        ("SPORE_CACHE_DIR", root.join("cache").into_os_string()),
    ]
}
