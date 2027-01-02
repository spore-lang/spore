//! Embedded Spore core standard library modules owned natively in `stdlib/`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdlibModule {
    pub logical_name: &'static str,
    pub file_name: &'static str,
    pub source: &'static str,
}

/// Core language-coupled standard library modules (`builtin`, `os`, `task`, `numeric`, `bytes`).
pub const MODULES: [StdlibModule; 5] = [
    StdlibModule {
        logical_name: "builtin",
        file_name: "builtin.sp",
        source: include_str!("../../../stdlib/builtin.sp"),
    },
    StdlibModule {
        logical_name: "os",
        file_name: "os.sp",
        source: include_str!("../../../stdlib/os.sp"),
    },
    StdlibModule {
        logical_name: "task",
        file_name: "task.sp",
        source: include_str!("../../../stdlib/task.sp"),
    },
    StdlibModule {
        logical_name: "numeric",
        file_name: "numeric.sp",
        source: include_str!("../../../stdlib/numeric.sp"),
    },
    StdlibModule {
        logical_name: "bytes",
        file_name: "bytes.sp",
        source: include_str!("../../../stdlib/bytes.sp"),
    },
];

pub fn builtin() -> &'static StdlibModule {
    &MODULES[0]
}

pub fn all() -> &'static [StdlibModule] {
    &MODULES
}

pub fn get(logical_name: &str) -> Option<&'static StdlibModule> {
    MODULES
        .iter()
        .find(|module| module.logical_name == logical_name)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::{MODULES, all, builtin, get};

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|path| path.parent())
            .expect("workspace root must exist")
            .to_path_buf()
    }

    fn collect_stdlib_files(dir: PathBuf) -> BTreeSet<String> {
        let mut files = BTreeSet::new();
        let mut stack = vec![dir.clone()];
        while let Some(path) = stack.pop() {
            for entry in std::fs::read_dir(&path).expect("stdlib directory should be readable") {
                let entry = entry.expect("stdlib entry should be readable");
                let entry_path = entry.path();
                if entry_path.is_dir() {
                    stack.push(entry_path);
                    continue;
                }
                if entry_path.extension().is_none_or(|ext| ext != "sp") {
                    continue;
                }
                let rel = entry_path
                    .strip_prefix(&dir)
                    .expect("stdlib file should stay under stdlib root")
                    .to_string_lossy()
                    .replace('\\', "/");
                files.insert(rel);
            }
        }
        files
    }

    #[test]
    fn module_lookup_round_trips() {
        assert_eq!(Some(builtin()), get("builtin"));
        assert_eq!(Some(&MODULES[1]), get("os"));
        assert_eq!(Some(&MODULES[2]), get("task"));
        assert_eq!(Some(&MODULES[3]), get("numeric"));
        assert_eq!(Some(&MODULES[4]), get("bytes"));
        assert_eq!(None, get("unknown"));
    }

    #[test]
    fn registry_matches_stdlib_directory() {
        let expected = collect_stdlib_files(workspace_root().join("stdlib"));
        let actual: BTreeSet<_> = all()
            .iter()
            .map(|module| module.file_name.to_string())
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn python_packaging_includes_stdlib_tree() {
        let pyproject = std::fs::read_to_string(workspace_root().join("pyproject.toml"))
            .expect("pyproject.toml should exist");
        assert!(
            pyproject.contains("stdlib/**/*.sp"),
            "python packaging must include the bundled stdlib tree",
        );
    }
}
