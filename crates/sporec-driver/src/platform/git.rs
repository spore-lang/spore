//! Pinned public packages. Never check out a working tree, execute filters,
//! recurse into submodules or contact a remote during normal compilation.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) struct Package {
    pub root: PathBuf,
    pub manifest: String,
    pub sources: Vec<(String, String)>,
}

fn cache(url: &str, rev: &str) -> Result<PathBuf, String> {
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
    let home = env::var_os("SPORE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join(".spore")))
        .filter(|p| p.is_absolute())
        .ok_or("set SPORE_HOME to an absolute directory")?;
    Ok(home.join("git/github.com").join(repo).join(rev))
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let result = Command::new("git")
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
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

pub(super) fn load(url: &str, rev: &str, fetch: bool) -> Result<Package, String> {
    let root = cache(url, rev)?;
    let kind = || git(&root, &["cat-file", "-t", rev]);
    let object = if let Ok(object) = kind() {
        object
    } else {
        if !fetch {
            return Err(format!(
                "missing {url}@{rev}; run `spore fetch` for this project"
            ));
        }
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        git(&root, &["init", "--bare", "--template=", "."])?;
        git(
            &root,
            &[
                "fetch",
                "--no-tags",
                "--depth=1",
                "--no-recurse-submodules",
                url,
                &format!("{rev}:refs/spore/package"),
            ],
        )?;
        kind()?
    };
    if object != b"commit\n" {
        return Err(format!("{url}@{rev} is not a commit"));
    }
    let tree = git(&root, &["ls-tree", "-rz", rev, "--", "spore.toml", "src/"])?;
    let mut manifest = None;
    let mut sources = vec![];
    for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let text = std::str::from_utf8(entry).map_err(|e| e.to_string())?;
        let (object, path) = text.split_once('\t').ok_or("invalid git tree")?;
        let module = path
            .strip_prefix("src/")
            .and_then(|p| p.strip_suffix(".sp"))
            .filter(|p| !p.contains('/'));
        if path != "spore.toml" && module.is_none() {
            continue;
        }
        let (mode, id) = object.rsplit_once(' ').ok_or("missing blob ID")?;
        if !matches!(mode, "100644 blob" | "100755 blob") {
            return Err(format!("expected regular file at {url}@{rev}:{path}"));
        }
        let contents =
            String::from_utf8(git(&root, &["cat-file", "blob", id])?).map_err(|e| e.to_string())?;
        if let Some(name) = module {
            sources.push((name.to_owned(), contents));
        } else {
            manifest = Some(contents);
        }
    }
    Ok(Package {
        root,
        manifest: manifest.ok_or_else(|| format!("missing spore.toml at {url}@{rev}"))?,
        sources,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
