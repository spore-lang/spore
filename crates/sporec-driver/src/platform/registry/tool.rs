//! A tool is a checked application with its own upstream lock. An exact fetch
//! never changes the version selected by an unqualified offline invocation.
use super::{Release, Tools, Version, git, index, select, validate_name};
use crate::{
    CheckFailure,
    platform::{Snapshot, manifest},
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn split_target(target: &str) -> Result<(&str, Option<&str>), String> {
    let (name, version) = target
        .split_once('@')
        .map_or((target, None), |(n, v)| (n, Some(v)));
    validate_name(name)?;
    Ok((name, version))
}

fn tool_dir(name: &str) -> Result<PathBuf, String> {
    Ok(git::home()?.join("tools").join(name))
}

// Keep the directory as a stable lock across receipt replacements and removals.
fn lock(root: &Path, create: bool) -> io::Result<fs::File> {
    for dir in [root.parent().unwrap(), root] {
        if create {
            fs::create_dir_all(dir)?;
        }
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::Error::other(format!(
                "expected a directory: {}",
                dir.display()
            )));
        }
    }
    let file = fs::File::open(root)?;
    file.lock()?;
    Ok(file)
}

fn read_state(entry: &fs::DirEntry) -> io::Result<String> {
    if !entry.file_type()?.is_file() {
        return Err(io::Error::other(format!(
            "expected a regular file: {}",
            entry.path().display()
        )));
    }
    fs::read_to_string(entry.path())
}

fn save(path: &Path, text: &str) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(text.as_bytes())?;
    file.persist(path)?;
    Ok(())
}

fn exact(value: &str) -> Result<Version, String> {
    Version::parse(value)
        .ok()
        .filter(|v| v.build.is_empty())
        .ok_or_else(|| format!("expected an exact tool version (X.Y.Z), got '{value}'"))
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedTarget {
    tool: Release,
    packages: super::Index,
}
fn receipt_data(text: &str) -> Result<(Release, super::Index), String> {
    if let Ok(info) = toml::from_str::<PreparedTarget>(text) {
        if info.tool.archive.is_none() {
            return Err("invalid v2 tool receipt".into());
        }
        return Ok((info.tool, info.packages));
    }
    toml::from_str(text)
        .map(|r| (r, super::Index::new()))
        .map_err(|e| format!("invalid tool receipt: {e}"))
}

fn parse_receipt(
    name: &str,
    version: &Version,
    text: &str,
) -> Result<(Release, super::Index), String> {
    let (pin, packages) = receipt_data(text)?;
    pin.validate(name, true)?;
    if pin.version != *version || pin.yanked {
        return Err("invalid tool receipt".into());
    }
    Ok((pin, packages))
}

pub struct Tool {
    packages: super::Index,
    source: String,
    pin: Release,
    receipt: Option<PathBuf>,
    current: Option<PathBuf>,
}

impl Tool {
    /// Publish selection only after the host has built a runnable executable.
    pub fn ready(self) -> io::Result<String> {
        if let Some(path) = self.receipt {
            let text = if self.pin.archive.is_some() {
                toml::to_string(&PreparedTarget {
                    tool: self.pin.clone(),
                    packages: self.packages,
                })
            } else {
                toml::to_string(&self.pin)
            }
            .map_err(io::Error::other)?;
            let _lock = lock(path.parent().unwrap(), true)?;
            save(&path, &text)?;
            if let Some(current) = self.current {
                save(&current, &self.pin.version.to_string())?;
            }
        }
        Ok(self.source)
    }

    /// Forget one exact version or every prepared version, without loading sources.
    pub fn uninstall(target: &str) -> Result<(), Box<dyn std::error::Error>> {
        let (name, version) = split_target(target)?;
        let requested = version.map(exact).transpose()?;
        let matches = |v: &Version| requested.as_ref().is_none_or(|r| r == v);
        let root = tool_dir(name)?;
        let _lock = match lock(&root, false) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err("no prepared tool".into()),
            result => result?,
        };
        let mut receipts = Vec::new();
        let mut clear_default = false;
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let file = entry.file_name();
            if file == "current" {
                clear_default = matches(&exact(&read_state(&entry)?)?);
            } else if let Some(v) = file
                .to_str()
                .and_then(|s| s.strip_suffix(".toml"))
                .and_then(|s| exact(s).ok())
                && matches(&v)
            {
                parse_receipt(name, &v, &read_state(&entry)?)?;
                receipts.push(entry.path());
            }
        }
        if receipts.is_empty() {
            return Err("no prepared tool".into());
        }
        // A later exact install must not revive a stale default.
        if clear_default {
            fs::remove_file(root.join("current"))?;
        }
        for path in receipts {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

pub(in super::super) fn load(target: &str, fetch: bool) -> Result<(Snapshot, Tool), CheckFailure> {
    let (name, version) = split_target(target).map_err(CheckFailure::Message)?;
    let requested = match version {
        Some("latest") if !fetch => {
            return Err(CheckFailure::Message(
                "@latest requires --fetch; omit @latest to use the prepared version".into(),
            ));
        }
        Some("latest") | None => None,
        Some(v) => Some(exact(v).map_err(CheckFailure::Message)?),
    };
    let root = tool_dir(name).map_err(CheckFailure::Message)?;
    let current = root.join("current");
    let receipt = |v: &Version| root.join(format!("{v}.toml"));
    let missing = || {
        CheckFailure::Message(format!(
            "no prepared tool '{target}'; use `spore install {target}` or `./{name}` for a local project"
        ))
    };
    let (pin, packages) = if fetch {
        let mut catalog = index(Tools::Named(name)).map_err(CheckFailure::Message)?;
        let pin = catalog
            .tools
            .remove(name)
            .and_then(|versions| select(versions, requested.as_ref()))
            .ok_or_else(|| CheckFailure::Message(format!("no active registry tool '{target}'")))?;
        if let Ok(text) = fs::read_to_string(receipt(&pin.version))
            && let Ok((old, _)) = receipt_data(&text)
            && old != pin
        {
            return Err(CheckFailure::Message(format!(
                "registry changed immutable tool '{name}@{}'",
                pin.version
            )));
        }
        (pin, catalog.packages)
    } else {
        let version = match &requested {
            Some(version) => version.clone(),
            None => exact(&fs::read_to_string(&current).map_err(|_| missing())?)
                .map_err(CheckFailure::Message)?,
        };
        let text = fs::read_to_string(receipt(&version)).map_err(|_| missing())?;
        parse_receipt(name, &version, &text).map_err(CheckFailure::Message)?
    };
    let (snapshot, saved) = if pin.archive.is_some() {
        manifest::targets::tool(name, &pin, &packages, fetch)
    } else {
        manifest::tool(name, &pin, fetch.then_some(&packages)).map(|s| (s, super::Index::new()))
    }
    .map_err(|e| CheckFailure::Message(format!("{name}@{}: {e}", pin.version)))?;
    let tool = Tool {
        packages: saved,
        source: format!("{name}@{} ({})", pin.version, pin.source()),
        receipt: fetch.then(|| receipt(&pin.version)),
        current: requested.is_none().then_some(current),
        pin,
    };
    Ok((snapshot, tool))
}
