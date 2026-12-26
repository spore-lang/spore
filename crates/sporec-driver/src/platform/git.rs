//! Pinned public packages. Never check out a working tree, execute filters,
//! recurse into submodules or contact a remote during normal compilation.
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Package {
    #[serde(skip)]
    pub root: PathBuf,
    pub manifest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<String>,
    pub sources: Vec<(String, String)>,
}

pub(super) fn validate<'a>(url: &'a str, rev: &str) -> Result<&'a str, String> {
    let repo = url
        .strip_prefix("https://github.com/")
        .ok_or("expected a public https://github.com/owner/repo URL")?;
    let valid = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    if !repo
        .split_once('/')
        .is_some_and(|(owner, name)| valid(owner) && valid(name))
    {
        return Err("invalid GitHub repository name".into());
    }
    if rev.len() != 40
        || !rev
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("rev must be a full lowercase commit ID".into());
    }
    Ok(repo)
}

pub(super) fn home() -> Result<PathBuf, String> {
    env::var_os("SPORE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join(".spore")))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| "set SPORE_HOME to an absolute directory".into())
}

fn cache(url: &str, rev: &str) -> Result<PathBuf, String> {
    let repo = validate(url, rev)?;
    Ok(home()?.join("git/github.com").join(repo).join(rev))
}

pub(super) fn command(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

pub(super) fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let result = command(root)
        .env("GIT_ALLOW_PROTOCOL", "https")
        .args(["--git-dir=.", "-c", "credential.helper="])
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
    }
    Ok(result.stdout)
}

const SNAPSHOT: &str = "spore-sources-v1";

// The local cache is trusted, like Git's object database. Bind the
// snapshot to its pin to detect accidental corruption or transposition.
fn checksum(url: &str, rev: &str, bytes: &[u8]) -> blake3::Hash {
    blake3::Hasher::new()
        .update(url.as_bytes())
        .update(rev.as_bytes())
        .update(bytes)
        .finalize()
}

impl Package {
    fn read(root: PathBuf, url: &str, rev: &str) -> std::io::Result<Self> {
        let bytes = fs::read(root.join(SNAPSHOT))?;
        let (sum, body) = bytes
            .split_at_checked(blake3::OUT_LEN)
            .ok_or(std::io::ErrorKind::UnexpectedEof)?;
        if checksum(url, rev, body).as_bytes() != sum {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut package: Self = serde_json::from_slice(body)?;
        package.root = root;
        Ok(package)
    }

    fn save(&self, url: &str, rev: &str) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        file.write_all(checksum(url, rev, &bytes).as_bytes())?;
        file.write_all(&bytes)?;
        file.persist(self.root.join(SNAPSHOT))?;
        Ok(())
    }
}

pub(super) fn fetch(root: &Path, url: &str, revision: &str) -> Result<(), String> {
    git(root, &["init", "--bare", "--template=", "."])?;
    git(
        root,
        &[
            "fetch",
            "--no-tags",
            "--depth=1",
            "--no-recurse-submodules",
            url,
            revision,
        ],
    )?;
    Ok(())
}

pub(super) fn blob(root: &Path, object: &str, path: &str) -> Result<String, String> {
    let (mode, id) = object.rsplit_once(' ').ok_or("missing blob ID")?;
    if !matches!(mode, "100644 blob" | "100755 blob") {
        return Err(format!("expected regular file at {path}"));
    }
    String::from_utf8(git(root, &["cat-file", "blob", id])?).map_err(|e| e.to_string())
}

pub(super) fn load(url: &str, rev: &str, download: bool) -> Result<Package, String> {
    if !download {
        return Package::read(cache(url, rev)?, url, rev).map_err(|e| {
            format!("cannot read {url}@{rev}: {e}; run `spore fetch` for a project or `spore fetch --script FILE.sp` for a script")
        });
    }
    let package = read_tree(url, rev, None)?;
    package.save(url, rev).map_err(|e| e.to_string())?;
    Ok(package)
}

pub(super) fn read_tree(url: &str, rev: &str, directory: Option<&str>) -> Result<Package, String> {
    let root = cache(url, rev)?;
    let kind = || git(&root, &["cat-file", "-t", rev]);
    let object = if let Ok(object) = kind() {
        object
    } else {
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        fetch(&root, url, &format!("{rev}:refs/spore/package"))?;
        kind()?
    };
    if object != b"commit\n" {
        return Err(format!("{url}@{rev} is not a commit"));
    }
    committed(root, url, rev, directory)
}

pub(super) fn committed(
    root: PathBuf,
    url: &str,
    rev: &str,
    directory: Option<&str>,
) -> Result<Package, String> {
    let treeish = match directory {
        Some(dir) if !dir.is_empty() => format!("{rev}:{dir}"),
        _ => rev.to_owned(),
    };
    let tree = git(
        &root,
        &[
            "ls-tree",
            "-rz",
            &treeish,
            "--",
            "spore.toml",
            "spore.lock",
            "src/",
        ],
    )?;
    let mut manifest = None;
    let mut lock = None;
    let mut sources = vec![];
    for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let text = std::str::from_utf8(entry).map_err(|e| e.to_string())?;
        let (object, path) = text.split_once('\t').ok_or("invalid git tree")?;
        let module = path
            .strip_prefix("src/")
            .and_then(|p| p.strip_suffix(".sp"))
            .filter(|p| !p.contains('/'));
        if path == "spore.lock" && directory.is_some() {
            lock = Some(blob(&root, object, path)?);
            continue;
        }
        if path != "spore.toml" && module.is_none() {
            continue;
        }
        let contents = blob(&root, object, &format!("{url}@{rev}:{path}"))?;
        if let Some(name) = module {
            sources.push((name.to_owned(), contents));
        } else {
            manifest = Some(contents);
        }
    }
    Ok(Package {
        root,
        manifest: manifest.ok_or_else(|| format!("missing spore.toml at {url}@{treeish}"))?,
        lock,
        sources,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_are_bound_to_the_pin_and_can_be_replaced_after_damage() {
        let dir = tempfile::tempdir().unwrap();
        let package = Package {
            root: dir.path().into(),
            manifest: "[package]".into(),
            lock: None,
            sources: vec![("main".into(), "static main = 42;".into())],
        };
        let read = |url, rev| Package::read(dir.path().into(), url, rev);
        package.save("repo", "a").unwrap();
        assert!(read("other", "a").is_err());
        assert!(read("repo", "b").is_err());
        let path = dir.path().join(SNAPSHOT);
        let mut bytes = fs::read(&path).unwrap();
        bytes[0] ^= 1;
        for bad in [&bytes[..], &bytes[..3]] {
            fs::write(&path, bad).unwrap();
            assert!(read("repo", "a").is_err());
        }
        package.save("repo", "a").unwrap();
        let restored = read("repo", "a").unwrap();
        assert_eq!(restored.sources, package.sources);
        assert_eq!(restored.manifest, package.manifest);
    }

    #[test]
    fn reject_non_pins_and_paths_before_accessing_git() {
        let url = "https://github.com/spore-lang/basic-cli";
        let rev = "a".repeat(40);
        for bad in ["main", "abcdef", "--upload-pack=other", "HEAD~1"] {
            assert!(cache(url, bad).is_err());
        }
        for bad in [
            "file:///tmp/repo",
            "https://github.com/a/../b",
            "https://github.com/a/..",
            "https://github.com/owner/repo?x",
            "https://github.com@host/a/b",
        ] {
            assert!(cache(bad, &rev).is_err());
        }
    }
}
