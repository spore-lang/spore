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

fn save(path: &Path, text: &str) -> io::Result<()> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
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
            save(&path, &text)?;
            if let Some(current) = self.current {
                save(&current, &self.pin.version.to_string())?;
            }
        }
        Ok(self.source)
    }
}

pub(in super::super) fn load(target: &str, fetch: bool) -> Result<(Snapshot, Tool), CheckFailure> {
    let (name, version) = target
        .split_once('@')
        .map_or((target, None), |(n, v)| (n, Some(v)));
    validate_name(name).map_err(CheckFailure::Message)?;
    let requested = match version {
        Some("latest") if !fetch => {
            return Err(CheckFailure::Message(
                "@latest requires --fetch; omit @latest to use the prepared version".into(),
            ));
        }
        Some("latest") | None => None,
        Some(v) => Some(exact(v).map_err(CheckFailure::Message)?),
    };
    let root = git::home()
        .map_err(CheckFailure::Message)?
        .join("tools")
        .join(name);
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
        let (pin, packages) = receipt_data(&text).map_err(CheckFailure::Message)?;
        pin.validate(name, true).map_err(CheckFailure::Message)?;
        if pin.version != version || pin.yanked {
            return Err(CheckFailure::Message("invalid tool receipt".into()));
        }
        (pin, packages)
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
