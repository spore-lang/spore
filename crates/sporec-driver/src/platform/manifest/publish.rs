//! Prepare a signed request from committed Git objects, not a working-tree upload.
use super::*;
use sha2::{Digest, Sha256};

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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Registration {
    repository: String,
    repository_id: u64,
    owner_id: u64,
    #[serde(rename = "type")]
    kind: Kind,
    directory: Option<String>,
    publish: Signers,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signers {
    keys: Vec<String>,
}

fn run(root: &Path, args: &[&str]) -> Result<String, String> {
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
    fn sign(&self, root: &Path, rule: &Registration, policy: &str) -> Result<(), String> {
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
        if run(root, &["tag", "--list", &self.tag])?.is_empty() {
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
        }
        // Retry the same signed request after a transport error. Never replace a tag.
        let oid = run(root, &["rev-parse", "--verify", &reference])?;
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
        if !verified.status.success()
            || !status
                .lines()
                .any(|line| line.starts_with("[GNUPG:] GOODSIG "))
            || !signers
                .next()
                .is_some_and(|fingerprint| rule.publish.keys.iter().any(|key| key == fingerprint))
            || signers.next().is_some()
        {
            return Err(format!(
                "tag '{}' not signed by a registered OpenPGP key",
                self.tag
            ));
        }
        if self.registry != "local" {
            run(
                root,
                &[
                    "push",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                    "origin",
                    &format!("{oid}:{reference}"),
                ],
            )?;
        }
        Ok(())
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

fn manifest(source: &git::Package) -> Result<Manifest, String> {
    let manifest: Manifest =
        toml::from_str(&source.manifest).map_err(|e| format!("invalid spore.toml: {e}"))?;
    let package = &manifest.package;
    registry::validate_name(&package.name)?;
    let tool = package.kind == Kind::Application;
    if source.sources.is_empty() || source.sources.iter().any(|(name, _)| !module_name(name)) {
        return Err("expected valid committed modules under src/".into());
    }
    if package.requires_spore.is_some() {
        return Err("registry v1 does not support requires-spore".into());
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

pub fn publish(root: &Path, mode: Publish) -> Result<Publication, String> {
    let (mut source, rev, dir) = committed(root, mode)?;
    let manifest = manifest(&source)?;
    let package = &manifest.package;
    let name = &package.name;
    let tool = package.kind == Kind::Application;
    if !tool {
        if !dir.is_empty() {
            return Err("only tools can be published from a subdirectory".into());
        }
        source.lock = None;
    }
    let namespace = if tool { "tools" } else { "packages" };
    let subject = format!("{namespace}/{name}");
    let version = Version::parse(&package.version).map_err(|e| e.to_string())?;
    let (index, policy) = registry::catalog(tool.then_some(name), Some(&subject))?;
    let policy = policy.ok_or("missing publication policy")?;
    let rule: Registration =
        toml::from_str(&policy.document).map_err(|e| format!("invalid publisher: {e}"))?;
    if rule.repository_id == 0
        || rule.owner_id == 0
        || rule.kind != package.kind
        || rule.directory != tool.then_some(dir)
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
    let mut dependencies = BTreeMap::new();
    for (dep, spec) in &manifest.dependencies {
        let Dependency::Registry(req) = spec else {
            return Err("publication requires registry-only dependencies".into());
        };
        if dep == name || !index.packages.contains_key(dep) {
            return Err(format!("invalid or unregistered dependency '{dep}'"));
        }
        // The v1 wire format is narrower than semver::VersionReq.
        if req != "*"
            && (req.contains('+')
                || req.split(',').any(|part| {
                    part.split('-')
                        .next()
                        .is_some_and(|core| core.contains(['*', 'x', 'X']))
                }))
        {
            return Err(format!(
                "unsupported registry requirement for '{dep}': {req}"
            ));
        }
        dependencies.insert(dep.clone(), req.clone());
    }
    let pin = registry::Release {
        version,
        git: format!("https://github.com/{}", rule.repository),
        rev,
        sha256: registry::digest(&source),
        directory: rule.directory.clone(),
        dependencies,
        yanked: false,
    };
    pin.validate(name, tool)?;
    let releases = if tool {
        &index.tools[..]
    } else {
        index.packages.get(name).map_or(&[][..], Vec::as_slice)
    };
    let existing = releases.iter().find(|r| r.version == pin.version);
    if let Some(old) = existing {
        if old.yanked {
            return Err(format!("withdrawn release '{name}@{}'", pin.version));
        }
        if old != &pin {
            return Err(format!("immutable release '{name}@{}'", pin.version));
        }
    } else if tool && mode != Publish::Status {
        lock::check_tool_lock(
            &manifest,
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
        rev: pin.rev,
        sha256: pin.sha256,
        registry: policy.registry,
        git: pin.git,
    };
    match mode {
        _ if existing.is_some() => result.status = "published",
        Publish::Preview => result.status = "preview",
        Publish::Submit => {
            result.sign(root, &rule, &policy.document)?;
            result.status = "pending";
        }
        Publish::Status => {}
    }
    Ok(result)
}
