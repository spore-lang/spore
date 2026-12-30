//! Prepare a signed request from committed Git objects, not a working-tree upload.
mod submission;

use super::*;
use sha2::{Digest, Sha256};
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
    pub oid: Option<String>,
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
    publish: Signers,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signers {
    keys: Vec<String>,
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
    // A shallow checkout may not have the tag pushed by a previous CI job.
    fn remote_tag(&self, git_dir: &Path) -> Result<Option<String>, String> {
        let reference = format!("refs/tags/{}", self.tag);
        let target = format!("{reference}^{{}}");
        let refs = git::git(
            git_dir,
            &["ls-remote", "--tags", &self.git, &reference, &target],
        )?;
        if refs.is_empty() {
            return Ok(None);
        }
        let refs = std::str::from_utf8(&refs).map_err(|e| e.to_string())?;
        let lookup = |name: &str| {
            refs.lines().find_map(|line| {
                let (oid, path) = line.split_once('\t')?;
                (path == name).then_some(oid)
            })
        };
        let Some(oid) = lookup(&reference).filter(|_| lookup(&target) == Some(&self.rev)) else {
            return Err(format!("conflicting publication tag '{}'", self.tag));
        };
        git::validate(&self.git, oid)?;
        Ok(Some(oid.to_owned()))
    }

    fn sign(
        &self,
        root: &Path,
        git_dir: &Path,
        rule: &Registration,
        policy: &str,
    ) -> Result<(String, String), String> {
        let reference = format!("refs/tags/{}", self.tag);
        if self.registry != "local" {
            let push = run(root, &["remote", "get-url", "--push", "--all", "origin"])?;
            let remote = push.strip_suffix(".git").unwrap_or(&push);
            if remote != self.git && remote != format!("git@github.com:{}", rule.repository) {
                return Err("origin must push only to the registered repository".into());
            }
        }
        let message = format!(
            "spore-publish-v1\nregistry {}\nregistration {}\nsource {}\n",
            self.registry,
            registry::hex(Sha256::digest(policy)),
            self.sha256
        );
        let local = run(
            root,
            &["tag", "--list", &self.tag, "--format=%(objectname)"],
        )?;
        let oid = if !local.is_empty() {
            local
        } else if self.registry != "local"
            && let Some(oid) = self.remote_tag(git_dir)?
        {
            // Verify the advertised object without installing a ref or changing FETCH_HEAD.
            git::git(
                git_dir,
                &[
                    "fetch",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "--no-write-fetch-head",
                    "--no-prune",
                    "--refmap=",
                    &self.git,
                    &oid,
                ],
            )?;
            oid
        } else {
            run(
                root,
                &[
                    "-c",
                    "gpg.format=openpgp",
                    "tag",
                    "-s",
                    "--cleanup=verbatim",
                    "-m",
                    &message,
                    &self.tag,
                    &self.rev,
                ],
            )?;
            run(root, &["rev-parse", "--verify", &reference])?
        };
        let tag = run(root, &["cat-file", "tag", &oid])
            .map_err(|_| format!("expected a signed annotated tag '{}'", self.tag))?;
        let header = format!(
            "object {}\ntype commit\ntag {}\ntagger ",
            self.rev, self.tag
        );
        if !tag.starts_with(&header)
            || !tag.split_once("\n\n").is_some_and(|(_, body)| {
                body.starts_with(&format!("{message}-----BEGIN PGP SIGNATURE-----\n"))
            })
        {
            return Err(format!("conflicting publication tag '{}'", self.tag));
        }
        let verified = git::command(root)
            .args(["verify-tag", "--raw", &oid])
            .output()
            .map_err(|e| e.to_string())?;
        let status = String::from_utf8_lossy(&verified.stderr);
        let mut signers = status.lines().filter_map(|line| {
            line.strip_prefix("[GNUPG:] VALIDSIG ")?
                .split_whitespace()
                .next_back()
        });
        let signer = signers.next().unwrap_or_default();
        if !verified.status.success()
            || !status
                .lines()
                .any(|line| line.starts_with("[GNUPG:] GOODSIG "))
            || !rule.publish.keys.iter().any(|key| key == signer)
            || signers.next().is_some()
        {
            return Err(format!(
                "tag '{}' not signed by a registered OpenPGP key",
                self.tag
            ));
        }
        Ok((oid, signer.to_owned()))
    }

    fn submit(&self, root: &Path, oid: &str, signer: &str) -> Result<Receipt, String> {
        let signature = submission::sign(self.registry, &self.tag, oid, signer)?;
        run(
            root,
            &[
                "push",
                "--no-follow-tags",
                "--recurse-submodules=no",
                "origin",
                &format!("{oid}:refs/tags/{}", self.tag),
            ],
        )?;
        submission::submit(&self.tag, oid, &signature)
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
        (pin.git.clone(), None)
    } else {
        let document = policy
            .document
            .as_deref()
            .ok_or_else(|| format!("no registered publisher for '{subject}'; register the repository and signing key by registry PR first"))?;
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
            || rule.publish.keys.is_empty()
            || rule.publish.keys.iter().any(|key| {
                key.len() != 40
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
            })
        {
            return Err("project does not match publisher registration".into());
        }
        (
            format!("https://github.com/{}", rule.repository),
            Some((rule, document)),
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
    let mut result = Publication {
        status: "unpublished",
        tag: format!("spore/{subject}/v{}", pin.version),
        rev: pin.rev.clone(),
        sha256: pin.sha256.clone(),
        registry: policy.registry,
        git: pin.git.clone(),
        oid: None,
        message: None,
    };
    if published || mode == Publish::Preview {
        result.status = if published { "published" } else { "preview" };
        return Ok(result);
    }
    let (oid, receipt) = if let (Publish::Submit, Some((rule, document))) = (mode, authorization) {
        let (oid, signer) = result.sign(root, &source.root, &rule, document)?;
        if policy.registry == "local" {
            result.status = "pending";
            return Ok(result);
        }
        let receipt = result.submit(root, &oid, &signer)?;
        (oid, receipt)
    } else {
        if policy.registry == "local" {
            return Ok(result);
        }
        let tag = run(
            root,
            &[
                "tag",
                "--list",
                &result.tag,
                "--points-at",
                &result.rev,
                "--format=%(objecttype):%(objectname)",
            ],
        )?;
        let oid = if let Some(oid) = tag.strip_prefix("tag:") {
            oid.to_owned()
        } else if let Some(oid) = result.remote_tag(&source.root)? {
            oid
        } else {
            return Ok(result);
        };
        let receipt = submission::status(&result.tag, &oid)?;
        (oid, receipt)
    };
    result.oid = Some(oid);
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
                result.oid = None;
            }
            Ok(_) => result.unconfirmed("no matching index record"),
            Err(e) => result.unconfirmed(&e),
        },
    }
    Ok(result)
}
