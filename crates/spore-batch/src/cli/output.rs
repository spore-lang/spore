//! Stage stdout in the caller's directory. Pin it once so a renamed directory
//! or a retargeted parent symlink cannot redirect publication or cleanup.
use rustix::fs::{AtFlags, Mode, OFlags, linkat, openat, statat, unlinkat};
use std::{ffi::OsStr, fs::File, io};
use tempfile::NamedTempFile;

pub(super) struct Output {
    directory: File,
    name: String,
    staged: NamedTempFile,
    failure: Option<io::Error>,
}

impl Output {
    pub(super) fn take(argv: &mut Vec<String>) -> Result<Option<Self>, String> {
        match argv.get(1).map(String::as_str) {
            Some("--") => {
                argv.remove(1);
                Ok(None)
            }
            Some("--output-file") => {
                let usage = "expected --output-file PATH -- [ARG...]";
                let [path, end, ..] = &argv[2..] else {
                    return Err(usage.into());
                };
                if path.is_empty() || path == "--" || end != "--" {
                    return Err(usage.into());
                }
                let output = Self::create(path).map_err(|e| format!("{path}: {e}"))?;
                argv.drain(1..4);
                Ok(Some(output))
            }
            _ => Ok(None),
        }
    }

    fn create(path: &str) -> io::Result<Self> {
        let (parent, name) = path.split_at(path.rfind('/').map_or(0, |i| i + 1));
        if matches!(name, "" | "." | "..") {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let parent = if parent.is_empty() { "." } else { parent };
        let directory = File::open(parent)?;
        match statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
        // Let tempfile retry name collisions. Only use the final component,
        // including for cleanup, so no operation reopens the parent path.
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        let staged = tempfile::Builder::new()
            .prefix(if name.starts_with('.') {
                "spore-"
            } else {
                ".spore-"
            })
            .disable_cleanup(true)
            .make_in(parent, |candidate| {
                let tmp = candidate.file_name().unwrap();
                Ok(File::from(openat(&directory, tmp, flags, mode)?))
            })?;
        Ok(Self {
            directory,
            name: name.to_owned(),
            staged,
            failure: None,
        })
    }

    fn temporary(&self) -> &OsStr {
        self.staged.path().file_name().unwrap()
    }

    pub(super) fn write(&mut self, bytes: &[u8]) -> bool {
        if self.failure.is_none() {
            self.failure = super::send(self.staged.as_file_mut(), bytes).err();
        }
        self.failure.is_none()
    }

    pub(super) fn publish(mut self) -> io::Result<()> {
        if let Some(e) = self.failure.take() {
            return Err(e);
        }
        self.staged.as_file().sync_all()?;
        // Creating the final link is the only publication step. A competing
        // creator wins even if the destination was absent at launch.
        linkat(
            &self.directory,
            self.temporary(),
            &self.directory,
            self.name.as_str(),
            AtFlags::empty(),
        )?;
        Ok(())
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = unlinkat(&self.directory, self.temporary(), AtFlags::empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn publication_and_cleanup_stay_in_the_chosen_directory() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("parent");
        let moved = root.path().join("moved");
        let alias = root.path().join("alias");
        fs::create_dir(&parent).unwrap();
        symlink(&parent, &alias).unwrap();
        let open = |name| Output::create(alias.join(name).to_str().unwrap()).unwrap();
        let mut output = open("saved");
        let abandoned = open("abandoned");
        assert!(output.write(b"before"));
        assert!(!parent.join("saved").exists());
        fs::rename(&parent, &moved).unwrap();
        fs::create_dir(&parent).unwrap();
        drop(abandoned);
        assert!(output.write(b"after"));
        output.publish().unwrap();
        assert_eq!(fs::read(moved.join("saved")).unwrap(), b"beforeafter");
        assert_eq!(fs::read_dir(moved).unwrap().count(), 1);
        assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
    }

    #[test]
    fn existing_and_racing_links_win_without_following_or_replacing_them() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let target = dir.join("result");
        let open = || Output::create(target.to_str().unwrap());
        let existing = dir.join("existing");
        fs::write(&existing, b"original").unwrap();
        for hard in [false, true] {
            let mut output = open().unwrap();
            assert!(output.write(b"new"));
            if hard {
                fs::hard_link(&existing, &target).unwrap();
            } else {
                symlink("missing", &target).unwrap();
            }
            assert!(open().is_err());
            assert_eq!(
                output.publish().unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            if hard {
                assert_eq!(fs::read(&target).unwrap(), b"original");
            } else {
                assert!(target.is_symlink() && !target.exists());
            }
            fs::remove_file(&target).unwrap();
        }
        assert!(Output::create(dir.join("missing/result").to_str().unwrap()).is_err());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }

    #[test]
    fn an_ignored_write_error_still_discards_all_bytes() {
        let root = tempfile::tempdir().unwrap();
        let mut output = Output::create(root.path().join("result").to_str().unwrap()).unwrap();
        assert!(output.write(b"prefix"));
        let readonly = File::open(output.staged.path()).unwrap();
        let writable = std::mem::replace(output.staged.as_file_mut(), readonly);
        assert!(!output.write(b"lost"));
        *output.staged.as_file_mut() = writable;
        assert!(!output.write(b"suffix"));
        assert!(output.publish().is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }
}
