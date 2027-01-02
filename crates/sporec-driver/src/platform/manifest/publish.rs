//! Prepare a trusted publication request from committed Git objects, not a working-tree upload.
mod submission;

use super::*;
use submission::Receipt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publish {
    Preview,
    Submit,
    Status,
}

#[derive(Serialize)]
pub struct Publication {
    pub status: &'static str,
    pub tag: String,
    pub rev: String,
    pub sha256: String,
    pub registry: &'static str,
    pub git: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Registration {
    repository: String,
    repository_id: u64,
    owner_id: u64,
    #[serde(rename = "type")]
    kind: Option<Kind>,
    targets: Option<Vec<String>>,
    directory: Option<String>,
    publish: PublishPolicy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct PublishPolicy {
    workflow: String,
    environment: Option<String>,
    tag_prefix: Option<String>,
}

impl PublishPolicy {
    fn is_valid(&self) -> bool {
        let workflow_ok = !self.workflow.is_empty()
            && !self.workflow.starts_with('.')
            && (self.workflow.ends_with(".yml") || self.workflow.ends_with(".yaml"))
            && self
                .workflow
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        let env_ok = self.environment.as_deref().is_none_or(|env| {
            !env.is_empty() && env.len() <= 255 && !env.chars().any(char::is_control)
        });
        let prefix_ok = self.tag_prefix.as_deref().is_none_or(|prefix| {
            (1..=128).contains(&prefix.len())
                && !prefix.starts_with('/')
                && !prefix.ends_with('/')
                && !prefix.contains("//")
                && !prefix.contains("..")
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        });
        workflow_ok && env_ok && prefix_ok
    }

    fn tag_for(&self, version: &Version) -> String {
        format!("{}{}", self.tag_prefix.as_deref().unwrap_or("v"), version)
    }
}

pub(super) fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let result = git::command(root)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    String::from_utf8(result.stdout)
        .map(|s| s.trim_end_matches('\n').into())
        .map_err(|e| e.to_string())
}

impl Publication {
    fn ensure_remote_tag(&self, git_dir: &Path, workflow: &str) -> Result<(), String> {
        let reference = format!("refs/tags/{}", self.tag);
        let peeled = format!("{reference}^{{}}");
        let refs = git::git(
            git_dir,
            &["ls-remote", "--tags", &self.git, &reference, &peeled],
        )?;
        if refs.is_empty() {
            return Err(format!(
                "release tag '{}' is not pushed to origin; push tag to trigger '{workflow}'",
                self.tag
            ));
        }
        let refs = std::str::from_utf8(&refs).map_err(|e| e.to_string())?;
        let lookup = |name: &str| {
            refs.lines().find_map(|line| {
                let (oid, path) = line.split_once('\t')?;
                (path == name).then_some(oid)
            })
        };
        let Some(target) = lookup(&peeled).or_else(|| lookup(&reference)) else {
            return Err(format!("conflicting publication tag '{}'", self.tag));
        };
        if target != self.rev {
            return Err(format!("conflicting publication tag '{}'", self.tag));
        }
        Ok(())
    }

    fn verify_origin_push(&self, root: &Path, repository: &str) -> Result<(), String> {
        let push = run(root, &["remote", "get-url", "--push", "--all", "origin"])?;
        let remote = push.strip_suffix(".git").unwrap_or(&push);
        if remote != self.git && remote != format!("git@github.com:{repository}") {
            return Err("origin must push only to the registered repository".into());
        }
        Ok(())
    }

    fn tag_local(&self, root: &Path) -> Result<(), String> {
        let existing = run(root, &["tag", "--list", &self.tag])?;
        if !existing.is_empty() {
            let target = run(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    &format!("refs/tags/{}^{{commit}}", self.tag),
                ],
            )?;
            if target != self.rev {
                return Err(format!("conflicting publication tag '{}'", self.tag));
            }
            return Ok(());
        }
        run(
            root,
            &["-c", "tag.gpgsign=false", "tag", &self.tag, &self.rev],
        )?;
        Ok(())
    }

    fn unconfirmed(&mut self, reason: &str) {
        self.status = "unknown";
        self.message = Some(format!(
            "could not confirm publication: {reason}; check `spore publish --status` or retry `spore publish`"
        ));
    }
}

fn committed(root: &Path, mode: Publish) -> Result<(git::Package, String, String), String> {
    let rev = run(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let prefix = run(root, &["rev-parse", "--show-prefix"])?;
    let dir = prefix.strip_suffix('/').unwrap_or(&prefix);
    let git_dir = run(root, &["rev-parse", "--absolute-git-dir"])?;
    if mode != Publish::Status
        && !run(
            root,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--",
                "spore.toml",
                "spore.lock",
                "src",
            ],
        )?
        .is_empty()
    {
        return Err("commit the manifest, lock and sources before publishing".into());
    }
    let source = git::committed(git_dir.into(), "HEAD", &rev, Some(dir))?;
    Ok((source, rev, dir.to_owned()))
}

// Check the committed spelling before VersionReq normalizes wildcards and drops build metadata.
pub(super) fn registry_requirement(name: &str, req: &str) -> Result<(), String> {
    if req != "*"
        && (req.contains('+')
            || req.split(',').any(|part| {
                part.split('-')
                    .next()
                    .is_some_and(|core| core.contains(['*', 'x', 'X']))
            }))
    {
        return Err(format!(
            "unsupported registry requirement for '{name}': {req}"
        ));
    }
    Ok(())
}

fn manifest(source: &git::Package) -> Result<Manifest, String> {
    let invalid = |e| format!("invalid spore.toml: {e}");
    let document: toml::Table = toml::from_str(&source.manifest).map_err(invalid)?;
    if let Some(req) = document
        .get("package")
        .and_then(|pkg| pkg.get("requires-spore"))
        .and_then(toml::Value::as_str)
    {
        registry_requirement("requires-spore", req)?;
    }
    let manifest: Manifest = document.try_into().map_err(invalid)?;
    let package = &manifest.package;
    registry::validate_name(&package.name)?;
    let tool = package.kind == Kind::Application;
    if source.sources.is_empty() || source.sources.iter().any(|(name, _)| !module_name(name)) {
        return Err("expected valid committed modules under src/".into());
    }
    if manifest.build.is_some() {
        return Err("published packages cannot declare [build]".into());
    }
    if (package.kind == Kind::Platform) != manifest.platform.is_some()
        || (!tool && !manifest.entries.is_empty())
        || (manifest.platform.is_some() && manifest.project.is_some())
    {
        return Err("invalid registry package role".into());
    }
    if let Some(project) = &manifest.project
        && (!project.platform_packages.is_empty()
            || project.default_entry.is_some() != tool
            || project.default_entry.as_deref() == Some("")
            || !manifest.dependencies.contains_key(&project.platform))
    {
        return Err("expected a direct platform and a default entry only for tools".into());
    }
    let has_module = |name: &str| source.sources.iter().any(|(module, _)| module == name);
    if let Some(platform) = &manifest.platform {
        platform.validate(&package.name, has_module)?;
    }
    if tool {
        manifest.entry(has_module)?;
    }
    Ok(manifest)
}

fn release<'a>(
    index: &'a registry::Catalog,
    name: &str,
    tool: bool,
    version: &Version,
) -> Option<&'a registry::Release> {
    let entries = if tool { &index.tools } else { &index.packages };
    entries.get(name)?.iter().find(|r| r.version == *version)
}

fn indexed(
    old: Option<&registry::Release>,
    name: &str,
    pin: &registry::Release,
) -> Result<bool, String> {
    let Some(old) = old else {
        return Ok(false);
    };
    if old.yanked {
        return Err(format!("withdrawn release '{name}@{}'", pin.version));
    }
    if old != pin {
        return Err(format!("immutable release '{name}@{}'", pin.version));
    }
    Ok(true)
}

pub fn publish(root: &Path, mode: Publish) -> Result<Publication, String> {
    let (mut source, rev, dir) = committed(root, mode)?;
    let targets = targets::Source::parse(&source.manifest)?;
    let legacy = targets.is_none().then(|| manifest(&source)).transpose()?;
    let (name, version, kind) = if let Some(doc) = &targets {
        (&doc.package.name, doc.package.version.clone(), None)
    } else {
        let package = &legacy.as_ref().ok_or("missing package")?.package;
        if mode != Publish::Status {
            check_requires_spore(
                package.requires_spore.as_ref(),
                &format!("package '{}'", package.name),
            )?;
        }
        (
            &package.name,
            Version::parse(&package.version).map_err(|e| e.to_string())?,
            Some(package.kind),
        )
    };
    let tool = kind == Some(Kind::Application);
    if !tool {
        if !dir.is_empty() {
            return Err("only tools can be published from a subdirectory".into());
        }
        if targets.is_none() {
            source.lock = None;
        }
    }
    let namespace = if tool { "tools" } else { "packages" };
    let subject = format!("{namespace}/{name}");

    let tools = if tool || targets.is_some() {
        registry::Tools::Named(name)
    } else {
        registry::Tools::Skip
    };
    let catalog = || registry::catalog(tools, Some(&subject));
    let (index, policy) = catalog()?;
    let policy = policy.ok_or("missing publication policy")?;
    let lookup = |idx: &registry::Catalog| -> Option<registry::Release> {
        let aggregate = idx.aggregates.get(&(name.clone(), version.clone()));
        if targets.is_some() {
            aggregate
                .or_else(|| release(idx, name, false, &version))
                .or_else(|| release(idx, name, true, &version))
                .cloned()
        } else {
            aggregate
                .or_else(|| release(idx, name, tool, &version))
                .cloned()
        }
    };
    let old = lookup(&index);
    let old = old.as_ref();
    let directory = tool.then_some(dir);
    // A transfer changes who may publish next, not the origin of an existing pin.
    let (git, authorization) = if let (Publish::Status, Some(pin)) = (mode, old) {
        let rule = policy
            .document
            .as_deref()
            .and_then(|doc| toml::from_str::<Registration>(doc).ok())
            .filter(|rule| rule.publish.is_valid());
        (pin.git.clone(), rule)
    } else {
        let document = policy
            .document
            .as_deref()
            .ok_or_else(|| format!("no registered publisher for '{subject}'; register the repository and GitHub Actions workflow by registry PR first"))?;
        let rule: Registration =
            toml::from_str(document).map_err(|e| format!("invalid publisher: {e}"))?;
        if rule.repository_id == 0
            || rule.owner_id == 0
            || rule.kind != kind
            || match (&targets, &rule.targets) {
                (Some(doc), Some(roles)) => doc.roles.keys().any(|k| !roles.contains(k)),
                (None, None) => false,
                _ => true,
            }
            || rule.directory != directory
            || !rule.publish.is_valid()
        {
            return Err("project does not match publisher registration".into());
        }
        (
            format!("https://github.com/{}", rule.repository),
            Some(rule),
        )
    };
    let mut dependencies = BTreeMap::new();
    for (dep, spec) in legacy.iter().flat_map(|m| &m.dependencies) {
        let Dependency::Registry(req) = spec else {
            return Err("publication requires registry-only dependencies".into());
        };
        if dep == name || !index.packages.contains_key(dep) {
            return Err(format!("invalid or unregistered dependency '{dep}'"));
        }
        registry_requirement(dep, req)?;
        dependencies.insert(dep.clone(), req.clone());
    }
    let pin = registry::Release {
        archive: None,
        version: version.clone(),
        git,
        rev: rev.clone(),
        sha256: match &targets {
            Some(doc) => doc.committed_digest(root, &source, &rev, mode != Publish::Status)?,
            None => registry::digest(&source),
        },
        directory,
        dependencies,
        yanked: false,
    };
    pin.validate(name, tool)?;
    let published = indexed(old, name, &pin)?;
    if !published && tool && mode != Publish::Status {
        lock::check_tool_lock(
            legacy.as_ref().ok_or("expected v1 tool")?,
            source
                .lock
                .as_deref()
                .ok_or("missing committed spore.lock")?,
            &index.packages,
        )?;
    }
    let tag = authorization.as_ref().map_or_else(
        || format!("v{}", pin.version),
        |rule| rule.publish.tag_for(&pin.version),
    );
    let workflow = authorization
        .as_ref()
        .map(|rule| rule.publish.workflow.clone());
    let mut result = Publication {
        status: "unpublished",
        tag,
        rev: pin.rev.clone(),
        sha256: pin.sha256.clone(),
        registry: policy.registry,
        git: pin.git.clone(),
        workflow,
        message: None,
    };
    if published || mode == Publish::Preview {
        result.status = if published { "published" } else { "preview" };
        return Ok(result);
    }
    let version_text = pin.version.to_string();
    let receipt = if let (Publish::Submit, Some(rule)) = (mode, authorization) {
        if policy.registry == "local" {
            result.tag_local(root)?;
            result.status = "pending";
            return Ok(result);
        }
        result.verify_origin_push(root, &rule.repository)?;
        result.ensure_remote_tag(&source.root, &rule.publish.workflow)?;
        submission::submit(
            &subject,
            &version_text,
            &result.rev,
            &rule.publish.workflow,
            &result.tag,
        )?
    } else {
        if policy.registry == "local" {
            return Ok(result);
        }
        submission::status(&subject, &version_text, &result.rev)?
    };
    match receipt {
        Receipt::Accepted => result.status = "accepted",
        Receipt::Unpublished => {}
        Receipt::Rejected(reason) => {
            result.status = "rejected";
            result.message = Some(format!("registry rejected publication: {reason}"));
        }
        Receipt::Unknown(reason) => result.unconfirmed(&reason),
        // A service receipt cannot replace an exact active pin in a fresh Git snapshot.
        Receipt::Indexed => match catalog() {
            Ok((fresh, _)) if indexed(lookup(&fresh).as_ref(), name, &pin)? => {
                result.status = "published";
            }
            Ok(_) => result.unconfirmed("no matching index record"),
            Err(e) => result.unconfirmed(&e),
        },
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_rejects_build_section_but_accepts_platform_c_abi() {
        let dir = PathBuf::from("/tmp/dummy");
        let with_build = git::Package {
            root: dir.clone(),
            manifest: r#"
[package]
name = "demo"
version = "0.1.0"
type = "application"

[project]
platform = "mem"
default-entry = "app"

[entries.app]
path = "main.sp"
binding = "main"

[build]
target = "c-abi"

[dependencies]
mem = "0.1.0"
"#
            .into(),
            lock: None,
            sources: vec![("main".into(), "fn main() -> Int { 0 }".into())],
        };
        let err = manifest(&with_build).err().unwrap();
        assert!(
            err.contains("published packages cannot declare [build]"),
            "{err}"
        );

        let platform_with_cabi = git::Package {
            root: dir,
            manifest: r#"
[package]
name = "mem"
version = "0.1.0"
type = "platform"

[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "mem-v1"

[platform.c-abi]
prefix = "mem"
"#
            .into(),
            lock: None,
            sources: vec![
                ("api".into(), "pub static x = 1;".into()),
                ("bridge".into(), "fn connect() -> Int { 0 }".into()),
                ("native".into(), "pub extern fn op() ~> Unit;".into()),
            ],
        };
        manifest(&platform_with_cabi).unwrap();
    }
}
