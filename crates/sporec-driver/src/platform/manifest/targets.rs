//! Project a single role from a published multi-target package. A tool's own
//! dependencies come from its upstream lock, never the caller's working tree.
use super::*;
use registry::{Index, Release};
use serde_json::Value;

#[derive(Deserialize, Serialize, Default, PartialEq)]
#[serde(deny_unknown_fields)]
struct Root {
    pub packages: BTreeMap<String, Pin>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pin {
    pub version: Version,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    pub format: String,
    pub roots: BTreeMap<String, Root>,
}

fn decode<T: serde::de::DeserializeOwned>(data: &Value) -> Result<T, String> {
    serde_json::from_value(data.clone()).map_err(|e| e.to_string())
}

fn dependencies(data: &Value) -> Result<BTreeMap<String, String>, String> {
    data.get("dependencies")
        .map(decode)
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(in super::super) fn validate_descriptor(
    name: &str,
    role: &str,
    data: &Value,
) -> Result<(), String> {
    let fields = data.as_object().ok_or("invalid target descriptor")?;
    for field in fields.keys() {
        let allowed = match role {
            "tool" => matches!(field.as_str(), "entry" | "binding" | "platform"),
            "library" => matches!(field.as_str(), "path" | "exposes"),
            "platform" => matches!(
                field.as_str(),
                "path"
                    | "exposes"
                    | "target"
                    | "contract-module"
                    | "adapter-function"
                    | "host-module"
                    | "c-abi"
            ),
            _ => false,
        };
        if !allowed && !matches!(field.as_str(), "dependencies" | "requires-spore") {
            return Err(format!("unknown {role} field {field}"));
        }
    }
    if let Some(modules) = data.get("exposes") {
        let names: Vec<String> = decode(modules)?;
        if names.iter().any(|n| !identifier(n))
            || names.iter().collect::<BTreeSet<_>>().len() != names.len()
        {
            return Err("invalid exports".into());
        }
    }
    if let Some(req) = data.get("requires-spore") {
        let req: String = decode(req)?;
        publish::registry_requirement("requires-spore", &req)?;
        VersionReq::parse(&req).map_err(|e| e.to_string())?;
    }
    for (dep, req) in dependencies(data)? {
        registry::requirement(&dep, &req)?;
        publish::registry_requirement(&dep, &req)?;
        if dep == name {
            return Err("self dependency in target".into());
        }
    }
    match role {
        "platform" => {
            let pf = platform_fields(data)?;
            if !pf.target.bytes().all(|b| b.is_ascii_graphic()) {
                return Err("invalid platform target".into());
            }
            pf.validate(name, identifier)?;
        }
        "tool" => {
            let pf = data["platform"]
                .as_object()
                .filter(|pf| pf.len() == 2)
                .ok_or("expected a tool platform")?;
            let dep: String = decode(pf.get("name").ok_or("missing platform name")?)?;
            let req: String = decode(pf.get("version").ok_or("missing platform version")?)?;
            registry::requirement(&dep, &req)?;
            publish::registry_requirement(&dep, &req)?;
            let path: String = decode(&data["entry"])?;
            if !path
                .rsplit('/')
                .next()
                .and_then(|x| x.strip_suffix(".sp"))
                .is_some_and(module_name)
                || data
                    .get("binding")
                    .is_some_and(|b| !b.as_str().is_some_and(identifier))
            {
                return Err("invalid tool entry or binding".into());
            }
        }
        "library" => {}
        _ => return Err("invalid target kind".into()),
    }
    Ok(())
}

fn platform_fields(data: &Value) -> Result<Platform, String> {
    let mut fields = data.clone();
    for k in ["path", "requires-spore", "dependencies"] {
        fields.as_object_mut().ok_or("invalid platform")?.remove(k);
    }
    decode(&fields)
}

fn common(data: &Value, name: &str, version: &Version, kind: Kind) -> Result<Manifest, String> {
    let requires_spore = data.get("requires-spore").map(decode).transpose()?;
    check_requires_spore(requires_spore.as_ref(), name)?;
    let mut deps = BTreeMap::new();
    for (dep, req) in dependencies(data)? {
        registry::requirement(&dep, &req)?;
        if dep == name {
            return Err("self dependency in target".into());
        }
        deps.insert(dep, Dependency::Registry(req));
    }
    Ok(Manifest {
        package: Package {
            name: name.into(),
            version: version.to_string(),
            kind,
            requires_spore,
        },
        dependencies: deps,
        exports: None,
        entries: BTreeMap::new(),
        platform: None,
        project: None,
        build: None,
    })
}

pub(super) fn projected(
    name: &str,
    pin: &Release,
    data: &Value,
    pkg: git::Package,
) -> Result<PackageFiles, String> {
    if dependencies(data)? != pin.dependencies {
        return Err("target dependencies disagree with lock".into());
    }
    let kind = if pin.supports("platform") {
        Kind::Platform
    } else {
        Kind::Package
    };
    library_or_platform(name, &pin.version, kind, data, pkg)
}

fn library_or_platform(
    name: &str,
    version: &Version,
    kind: Kind,
    data: &Value,
    pkg: git::Package,
) -> Result<PackageFiles, String> {
    let mut manifest = common(data, name, version, kind)?;
    let modules = modules(name, pkg.sources)?;
    if kind == Kind::Platform {
        let platform = platform_fields(data)?;
        platform.validate(name, |s| modules.contains_key(s))?;
        manifest.platform = Some(platform);
    } else if let Some(exports) = data.get("exposes") {
        let names: Vec<String> = decode(exports)?;
        if names.iter().any(|s| !modules.contains_key(s)) {
            return Err("unknown library export".into());
        }
        manifest.exports = Some(names);
    }
    Ok(PackageFiles {
        root: pkg.root,
        manifest,
        inputs: vec![pkg.manifest],
        modules,
    })
}

fn app(
    name: &str,
    version: &Version,
    sibling: bool,
    data: &Value,
    pkg: git::Package,
) -> Result<PackageFiles, String> {
    let mut manifest = common(data, name, version, Kind::Application)?;
    // Separate the entry's module namespace from its same-release library.
    manifest.package.name = format!("#tool-{name}");
    if sibling {
        manifest
            .dependencies
            .insert(name.into(), Dependency::Registry(format!("={version}")));
    }
    let pf = &data["platform"];
    let dep: String = decode(&pf["name"])?;
    let req: String = decode(&pf["version"])?;
    registry::requirement(&dep, &req)?;
    // A transitive library may share this name even if the tool never imports it.
    let platform = format!("#platform-{dep}");
    manifest
        .dependencies
        .insert(platform.clone(), Dependency::Registry(req));
    manifest.project = Some(Project {
        platform,
        default_entry: Some("app".into()),
        platform_packages: BTreeSet::new(),
    });
    let path = data["entry"]
        .as_str()
        .and_then(|p| p.rsplit_once('/'))
        .ok_or("missing tool entry")?
        .1;
    let binding = data["binding"].as_str().unwrap_or("main");
    manifest.entries.insert(
        "app".into(),
        Entry {
            path: path.into(),
            binding: binding.into(),
        },
    );
    Ok(PackageFiles {
        root: pkg.root,
        manifest,
        inputs: vec![pkg.manifest],
        modules: modules(name, pkg.sources)?,
    })
}

fn pinned_version<'a>(
    index: &'a Index,
    name: &str,
    role: &str,
    version: &Version,
    digest: &str,
) -> Result<&'a Release, String> {
    index
        .get(name)
        .into_iter()
        .flatten()
        .find(|r| {
            !r.yanked && r.supports(role) && &r.version == version && digest == r.role_digest()
        })
        .ok_or_else(|| format!("missing or invalid pin {name}@{version}/{role}"))
}

fn requirements(app: &PackageFiles, siblings: &Graph) -> Result<registry::Requirements, String> {
    let mut needs = registry::Requirements::new();
    for source in siblings.values().chain(std::iter::once(app)) {
        for (key, dep) in &source.manifest.dependencies {
            let Dependency::Registry(value) = dep else {
                return Err("expected registry dependency".into());
            };
            let req = VersionReq::parse(value).map_err(|e| e.to_string())?;
            if let Some(sibling) = siblings.get(key) {
                let v =
                    Version::parse(&sibling.manifest.package.version).map_err(|e| e.to_string())?;
                if !req.matches(&v) {
                    return Err(format!("incompatible sibling version for {key}"));
                }
            } else {
                needs.entry(key.clone()).or_default().push(req);
            }
        }
    }
    Ok(needs)
}

fn assemble_tool(
    app: PackageFiles,
    mut graph: Graph,
    root: &Root,
    index: &Index,
    fetch: bool,
    restore: &str,
) -> Result<(Snapshot, Index), String> {
    let needs = requirements(&app, &graph)?;
    let mut pins = registry::Releases::new();
    let mut saved = Index::new();
    let platform = &app
        .manifest
        .project
        .as_ref()
        .ok_or("missing platform")?
        .platform;
    for (name, choice) in &root.packages {
        if choice.library.is_none() && choice.platform.is_none() {
            return Err("empty target pin".into());
        }
        for (role, digest) in [("library", &choice.library), ("platform", &choice.platform)] {
            let Some(digest) = digest else { continue };
            let key = if role == "platform" {
                if platform.strip_prefix("#platform-").unwrap_or(platform) != name {
                    return Err("unexpected locked platform".into());
                }
                platform
            } else {
                name
            };
            if graph.contains_key(key) {
                return Err("unexpected duplicate of a local target".into());
            }
            let pin = pinned_version(index, name, role, &choice.version, digest)?;
            pin.validate(name, false)?;
            let mut files = lock::pinned(name, pin, pin.load(fetch, restore)?)?;
            if (role == "platform") != files.manifest.platform.is_some()
                || files.manifest.project.is_some()
            {
                return Err(format!("unexpected dependency role for {name}"));
            }
            files.manifest.package.name = key.clone();
            saved.entry(name.clone()).or_default().push(pin.clone());
            if pins.insert(key.clone(), pin.clone()).is_some() {
                return Err("duplicate target role".into());
            }
            graph.insert(key.clone(), files);
        }
    }
    let app_name = app.manifest.package.name.clone();
    registry::check_pins(&needs, &BTreeSet::new(), &pins, "tool root")?;
    graph.insert(app_name.clone(), app);
    let mut snapshot = assemble(graph, app_name, &pins)?;
    snapshot.origin.package = snapshot
        .origin
        .package
        .trim_start_matches("#platform-")
        .to_string();
    snapshot.name = snapshot.name.trim_start_matches("#tool-").to_string();
    Ok((snapshot, saved))
}

pub(in super::super) fn tool(
    name: &str,
    pin: &Release,
    index: &Index,
    fetch: bool,
) -> Result<(Snapshot, Index), String> {
    let restore = format!("spore install {name}@{}", pin.version);
    let pkg = pin.load(fetch, &restore)?;
    let a = pin.archive.as_ref().ok_or("missing target")?;
    let mut lock: Lock = toml::from_str(pkg.lock.as_deref().ok_or("missing tool lock")?)
        .map_err(|e| e.to_string())?;
    if lock.format != "0.2" || lock.roots.len() != 1 {
        return Err("expected one tool lock root".into());
    }
    let root = lock.roots.remove("tool").ok_or("missing tool root")?;
    if let Some(own) = root.packages.get(name)
        && (own.version != pin.version || own.library.is_some() != a.sibling)
    {
        return Err("invalid same-release tool pin".into());
    }
    let app = app(name, &pin.version, a.sibling, &a.descriptor, pkg)?;
    assemble_tool(app, Graph::new(), &root, index, fetch, &restore)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Identity {
    pub name: String,
    pub version: Version,
}
pub(super) struct Source {
    pub package: Identity,
    pub roles: BTreeMap<String, Value>,
}
impl Source {
    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        let mut roles: BTreeMap<String, Value> =
            toml::from_str(text).map_err(|e| format!("invalid manifest 'spore.toml': {e}"))?;
        let Some(header) = roles.remove("package") else {
            return Ok(None);
        };
        if header.get("type").is_some() {
            return Ok(None);
        }
        let package: Identity = decode(&header)?;
        registry::validate_name(&package.name)?;
        if !package.version.build.is_empty() || roles.is_empty() {
            return Err("expected a version and at least one target".into());
        }
        let mut dirs: Vec<String> = vec![];
        for (role, target) in &roles {
            let dir = format!("{}/", registry::archive::directory(role, target)?);
            if dirs
                .iter()
                .any(|d| d.starts_with(&dir) || dir.starts_with(d))
            {
                return Err("shared target directory".into());
            }
            dirs.push(dir);
            validate_descriptor(&package.name, role, target)?;
            if role == "tool"
                && target["platform"]["name"] == package.name
                && !roles.contains_key("platform")
            {
                return Err("undeclared sibling platform".into());
            }
        }
        Ok(Some(Self { package, roles }))
    }

    pub fn committed_digest(
        &self,
        root: &Path,
        source: &git::Package,
        rev: &str,
        verify_clean: bool,
    ) -> Result<String, String> {
        let mut inputs = BTreeMap::from([("spore.toml".into(), source.manifest.clone())]);
        for (kind, target) in &self.roles {
            let dir = registry::archive::directory(kind, target)?;
            if verify_clean
                && !publish::run(
                    root,
                    &[
                        "--no-optional-locks",
                        "status",
                        "--porcelain",
                        "--untracked-files=all",
                        "--",
                        dir,
                    ],
                )?
                .is_empty()
            {
                return Err(format!("commit {dir} before publishing"));
            }
            let tree = git::git(&source.root, &["ls-tree", "-z", &format!("{rev}:{dir}")])?;
            let mut modules = vec![];
            for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
                let raw = std::str::from_utf8(entry).map_err(|e| e.to_string())?;
                let (object, file) = raw.split_once('\t').ok_or("invalid module tree")?;
                let Some(module) = file.strip_suffix(".sp") else {
                    continue;
                };
                modules.push((module.to_owned(), git::blob(&source.root, object, file)?));
            }
            let has = |name: &str| modules.iter().any(|(n, _)| n == name);
            if kind == "tool"
                && !target["entry"]
                    .as_str()
                    .and_then(|n| n.rsplit('/').next())
                    .and_then(|n| n.strip_suffix(".sp"))
                    .is_some_and(has)
            {
                return Err("missing tool entry".into());
            }
            if let Some(exposes) = target.get("exposes")
                && decode::<Vec<String>>(exposes)?.iter().any(|n| !has(n))
            {
                return Err("invalid target export".into());
            }
            if kind == "platform" {
                platform_fields(target)?.validate(&self.package.name, has)?;
            }
            let hash = registry::archive::logical(kind, target, &modules, source.lock.as_deref())?;
            inputs.insert(kind.to_owned(), hash);
        }
        if let Some(tool) = self.roles.get("tool") {
            let lock: Lock = toml::from_str(
                source
                    .lock
                    .as_deref()
                    .ok_or("missing committed tool lock")?,
            )
            .map_err(|e| e.to_string())?;
            if lock.format != "0.2" || lock.roots.keys().any(|role| !self.roles.contains_key(role))
            {
                return Err("unexpected lock root".into());
            }
            let root = lock.roots.get("tool").ok_or("missing tool root")?;
            let mut expected = Root::default();
            for role in ["library", "platform"] {
                if role == "platform" && tool["platform"]["name"] != self.package.name {
                    continue;
                }
                if let Some(hash) = inputs.get(role) {
                    expected.add(
                        &self.package.name,
                        &self.package.version,
                        role == "platform",
                        format!("sha256:{hash}"),
                    )?;
                }
            }
            if root.packages.get(&self.package.name) != expected.packages.get(&self.package.name) {
                return Err("stale same-release tool pin; run `spore sync`".into());
            }
            let pf: String = decode(&tool["platform"]["name"])?;
            let req: String = decode(&tool["platform"]["version"])?;
            let pin = root.packages.get(&pf).ok_or("missing platform pin")?;
            if pin.platform.is_none() || !registry::requirement(&pf, &req)?.matches(&pin.version) {
                return Err("incorrect platform pin".into());
            }
        }
        Ok(registry::archive::checksum("spore-release-v0.2", inputs))
    }
}

impl Root {
    fn add(
        &mut self,
        name: &str,
        version: &Version,
        platform: bool,
        digest: String,
    ) -> Result<(), String> {
        let pin = self.packages.entry(name.into()).or_insert_with(|| Pin {
            version: version.clone(),
            library: None,
            platform: None,
        });
        let role = if platform {
            &mut pin.platform
        } else {
            &mut pin.library
        };
        if &pin.version != version || role.replace(digest).is_some() {
            return Err(format!("inconsistent target pin for {name}"));
        }
        Ok(())
    }
}

impl Source {
    fn files(&self, root: &Path, text: &str, role: &str) -> Result<git::Package, String> {
        let dir = registry::archive::directory(role, &self.roles[role])?;
        let sources = sources_in(&root.join(dir))?
            .into_iter()
            .map(|(name, file)| (name, file.contents().to_owned()))
            .collect();
        Ok(git::Package {
            root: root.to_owned(),
            manifest: text.to_owned(),
            lock: None,
            sources,
        })
    }

    // Local siblings are read from the working tree. Only their content hashes
    // enter the upstream lock. They cannot be substituted with a registry pin.
    pub(super) fn local(
        &self,
        root: &Path,
        text: String,
        command: Option<Packages<'_>>,
    ) -> Result<Snapshot, String> {
        use sha2::{Digest, Sha256};
        use std::io::Write;
        let name = &self.package.name;
        let version = &self.package.version;
        if matches!(command, Some(Packages::Add(_) | Packages::Remove(_))) {
            return Err("edit the target dependencies in spore.toml and run `spore sync`".into());
        }
        let Some(tool) = self.roles.get("tool") else {
            if let Some(pf_data) = self.roles.get("platform") {
                if !dependencies(pf_data)?.is_empty() {
                    return Err(
                        "standalone multi-target platform packages with dependencies require a tool target"
                            .into(),
                    );
                }
                let mut graph = Graph::new();
                let pkg = self.files(root, &text, "platform")?;
                graph.insert(
                    name.clone(),
                    library_or_platform(name, version, Kind::Platform, pf_data, pkg)?,
                );
                return assemble(graph, name.clone(), &registry::Releases::new());
            }
            return Err("a runnable package requires a tool target".into());
        };
        let app = app(
            name,
            version,
            self.roles.contains_key("library"),
            tool,
            self.files(root, &text, "tool")?,
        )?;
        let platform = &app
            .manifest
            .project
            .as_ref()
            .ok_or("missing tool platform")?
            .platform;
        let pf_name = platform.strip_prefix("#platform-").unwrap_or(platform);
        let mut siblings = Graph::new();
        let mut local = Root::default();
        for (role, kind, key) in [
            ("library", Kind::Package, name),
            ("platform", Kind::Platform, platform),
        ] {
            if role == "platform" && pf_name != name {
                continue;
            }
            let Some(data) = self.roles.get(role) else {
                if role == "platform" {
                    return Err("undeclared sibling platform".into());
                }
                continue;
            };
            let pkg = self.files(root, &text, role)?;
            let digest = registry::archive::logical(role, data, &pkg.sources, None)?;
            local.add(
                name,
                version,
                kind == Kind::Platform,
                format!("sha256:{digest}"),
            )?;
            let mut files = library_or_platform(name, version, kind, data, pkg)?;
            files.manifest.package.name = key.clone();
            siblings.insert(key.clone(), files);
        }
        let path = root.join("spore.lock");
        let original = lock::existing(&path)?;
        let mut lock = match &original {
            Some(s) => toml::from_str::<Lock>(s).map_err(|e| e.to_string())?,
            None => Lock {
                format: "0.2".into(),
                roots: BTreeMap::new(),
            },
        };
        if lock.format != "0.2" || lock.roots.keys().any(|role| !self.roles.contains_key(role)) {
            return Err("invalid format 0.2 tool lock".into());
        }
        let prior = lock.roots.remove("tool");
        let strict = matches!(command, None | Some(Packages::Fetch { locked: true }))
            || (matches!(command, Some(Packages::Fetch { .. })) && prior.is_some());
        let fetch = command.is_some();
        let receipt = |pins: &Root| -> Result<PathBuf, String> {
            let bytes = serde_json::to_vec(pins).map_err(|e| e.to_string())?;
            Ok(git::home()?
                .join("registry/roots")
                .join(registry::hex(Sha256::digest(bytes))))
        };
        let mut index = if fetch {
            registry::catalog(registry::Tools::Skip, None)?.0.packages
        } else {
            let cache = receipt(
                prior
                    .as_ref()
                    .ok_or("missing spore.lock; run `spore sync`")?,
            )?;
            serde_json::from_str::<Index>(
                &read(&cache).map_err(|_| "missing target metadata; run `spore sync --locked`")?,
            )
            .map_err(|e| e.to_string())?
        };
        let mut selected = if strict {
            prior.ok_or("missing locked tool root")?
        } else {
            let needs = requirements(&app, &siblings)?;
            if let Some(versions) = index.get(pf_name) {
                index.insert(platform.clone(), versions.clone());
            }
            for (key, versions) in &mut index {
                let pf = key == platform;
                versions.retain(|r| r.supports(if pf { "platform" } else { "library" }));
                if siblings.contains_key(key) {
                    continue;
                }
                // Graph keys distinguish roles. The lock has one pin per package.
                let package = if pf { pf_name } else { key };
                let Some(pin) = prior.as_ref().and_then(|r| r.packages.get(package)) else {
                    continue;
                };
                if !matches!(command, Some(Packages::Update)) {
                    versions.sort_by_key(|r| r.version != pin.version);
                }
                let digest = if pf { &pin.platform } else { &pin.library };
                if let Some(digest) = digest
                    && versions
                        .iter()
                        .any(|r| r.version == pin.version && r.role_digest() != *digest)
                {
                    return Err(format!("registry changed immutable target {package}"));
                }
            }
            let mut chosen = Root::default();
            for (key, r) in registry::solve(
                &needs,
                &siblings.keys().map(String::as_str).collect(),
                &index,
            )? {
                let pf = key == *platform;
                chosen.add(
                    if pf { pf_name } else { &key },
                    &r.version,
                    pf,
                    r.role_digest(),
                )?;
            }
            if let Some(versions) = index.remove(platform) {
                index.entry(pf_name.into()).or_default().extend(versions);
            }
            chosen
        };
        let own = local.packages.remove(name);
        if strict && selected.packages.remove(name) != own {
            return Err("changed same-release target; run `spore sync`".into());
        }
        let (snapshot, saved) = assemble_tool(
            app,
            siblings,
            &selected,
            &index,
            fetch,
            "spore sync --locked",
        )?;
        if fetch {
            if let Some(pin) = own {
                selected.packages.insert(name.clone(), pin);
            }
            let cache = receipt(&selected)?;
            let parent = cache.parent().unwrap();
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
            tmp.write_all(&serde_json::to_vec(&saved).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            tmp.persist(&cache).map_err(|e| e.to_string())?;
            if !strict {
                lock.roots.insert("tool".into(), selected);
                let data = toml::to_string(&lock).map_err(|e| e.to_string())?;
                if original.as_deref() != Some(&data) {
                    lock::publish_tool(path, original, data)?;
                }
            }
        }
        Ok(snapshot)
    }
}

impl Release {
    fn role_digest(&self) -> String {
        let prefix = if self.archive.is_some() {
            "sha256:"
        } else {
            "spore-package-v1:sha256:"
        };
        format!("{prefix}{}", self.sha256)
    }
}
