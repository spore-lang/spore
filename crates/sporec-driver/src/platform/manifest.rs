//! Assemble a closed source graph. Package metadata never supplies native bindings.
mod lock;
mod publish;
mod script;
pub(super) mod targets;
pub(super) use lock::tool;
pub use publish::{Publication, Publish, publish};
pub use script::{
    CheckedScript, ResolvedScript, is_inline_script, preview_script, script_packages, why_script,
};

use super::*;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    rc::Rc,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    package: Package,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    exports: Option<Vec<String>>,
    project: Option<Project>,
    platform: Option<Platform>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    build: Option<BuildConfig>,
    #[serde(default)]
    dependencies: BTreeMap<String, Dependency>,
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Package {
    name: String,
    version: String,
    #[serde(rename = "type")]
    kind: Kind,
    requires_spore: Option<VersionReq>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Application,
    Package,
    Platform,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Project {
    platform: String,
    default_entry: Option<String>,
    #[serde(default)]
    platform_packages: BTreeSet<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    binding: String,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Dependency {
    Local { path: PathBuf },
    Git { git: String, rev: String },
    Registry(String),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct PlatformCAbi {
    prefix: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum BuildTarget {
    Executable,
    CAbi,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct CAbiBuildConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    out_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    header: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sdk_header: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pkg_config: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct BuildConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<BuildTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    c_abi: Option<CAbiBuildConfig>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Platform {
    contract_module: String,
    adapter_function: String,
    host_module: String,
    target: String,
    exposes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    c_abi: Option<PlatformCAbi>,
}

struct PackageFiles {
    root: PathBuf,
    manifest: Manifest,
    inputs: Vec<String>,
    modules: BTreeMap<String, SourceFile>,
}

type Graph = BTreeMap<String, PackageFiles>;

pub(super) fn identifier(s: &str) -> bool {
    s.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(super) fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("cannot resolve '{}': {e}", path.display()))
}

pub(super) fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("cannot read '{}': {e}", path.display()))
}

pub(super) fn module_name(name: &str) -> bool {
    identifier(name) && !matches!(name, "builtin" | "os" | "task")
}

fn sources(root: &Path) -> Result<BTreeMap<String, SourceFile>, String> {
    sources_in(&root.join("src"))
}

fn sources_in(dir: &Path) -> Result<BTreeMap<String, SourceFile>, String> {
    let mut modules = BTreeMap::new();
    for file in fs::read_dir(dir).map_err(|e| format!("cannot read '{}': {e}", dir.display()))? {
        let path = file.map_err(|e| e.to_string())?.path();
        if path.extension().is_none_or(|e| e != "sp") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if !module_name(name) || canonical(&path)? != path {
            return Err(format!(
                "invalid or reserved platform project module '{}'",
                path.display()
            ));
        }
        modules.insert(
            name.to_owned(),
            crate::source_file(path.display().to_string(), read(&path)?),
        );
    }
    Ok(modules)
}

fn modules(
    source: &str,
    sources: Vec<(String, String)>,
) -> Result<BTreeMap<String, SourceFile>, String> {
    let mut modules = BTreeMap::new();
    for (name, text) in sources {
        if !module_name(&name) {
            return Err(format!("invalid Git module name: {name}"));
        }
        let file = crate::source_file(format!("{source}/src/{name}.sp"), text);
        modules.insert(name, file);
    }
    Ok(modules)
}

fn visit(
    graph: &mut Graph,
    ancestry: &mut Vec<String>,
    parent: &Path,
    spec: &Dependency,
    expected: Option<&str>,
    fetch: bool,
    remove: Option<&str>,
) -> Result<String, String> {
    let (root, contents, pinned) = match spec {
        Dependency::Local { path } => {
            let root = canonical(&parent.join(path))?;
            let contents = read(&root.join("spore.toml"))?;
            (root, contents, None)
        }
        Dependency::Git { git, rev } => {
            let package = git::load(git, rev, fetch)?;
            (
                package.root,
                package.manifest,
                Some(modules(&format!("{git}@{rev}"), package.sources)?),
            )
        }
        Dependency::Registry(_) => unreachable!("registry requirements are solved together"),
    };
    let mut manifest = parse(&root, &contents, expected)?;
    // Drop the root edge before visiting paths or fetching Git sources it alone needs.
    if let Some(dep) = remove
        && manifest.dependencies.remove(dep).is_none()
    {
        return Err(format!("'{dep}' is not a direct dependency"));
    }
    let name = manifest.package.name.clone();
    if ancestry.contains(&name) {
        return Err(format!(
            "cyclic dependency {} -> {name}",
            ancestry.join(" -> ")
        ));
    }
    if let Some(previous) = graph.get(&name) {
        if previous.root != root {
            return Err(format!(
                "conflicting sources for '{name}': '{}' and '{}'",
                previous.root.display(),
                root.display()
            ));
        }
        return Ok(name);
    }
    visit_dependencies(graph, ancestry, &root, &manifest, pinned.is_some(), fetch)?;
    let modules = match pinned {
        Some(modules) => modules,
        None => sources(&root)?,
    };
    graph.insert(
        name.clone(),
        PackageFiles {
            root,
            manifest,
            inputs: vec![contents],
            modules,
        },
    );
    Ok(name)
}

fn visit_dependencies(
    graph: &mut Graph,
    ancestry: &mut Vec<String>,
    root: &Path,
    manifest: &Manifest,
    pinned: bool,
    fetch: bool,
) -> Result<(), String> {
    let name = &manifest.package.name;
    ancestry.push(name.clone());
    for (dep, spec) in &manifest.dependencies {
        if matches!(spec, Dependency::Registry(_)) {
            continue;
        }
        if pinned && matches!(spec, Dependency::Local { .. }) {
            return Err(format!(
                "Git package '{name}' cannot access local dependency '{dep}'"
            ));
        }
        visit(graph, ancestry, root, spec, Some(dep), fetch, None)?;
    }
    ancestry.pop();
    Ok(())
}

fn check_requires_spore(req: Option<&VersionReq>, subject: &str) -> Result<(), String> {
    if let Some(req) = req {
        let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        if !req.matches(&current) {
            return Err(format!("{subject} requires Spore {req}, running {current}"));
        }
    }
    Ok(())
}

fn parse(root: &Path, contents: &str, expected: Option<&str>) -> Result<Manifest, String> {
    let path = root.join("spore.toml");
    let manifest: Manifest = toml::from_str(contents)
        .map_err(|e| format!("invalid manifest '{}': {e}", path.display()))?;
    let name = &manifest.package.name;
    if expected.is_some_and(|e| e != name)
        || name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || manifest.package.version.is_empty()
    {
        return Err(format!(
            "invalid package identity '{name}' at '{}', expected {expected:?}",
            root.display()
        ));
    }
    check_requires_spore(
        manifest.package.requires_spore.as_ref(),
        &format!("package '{name}'"),
    )?;
    let valid_role = if expected.is_none() {
        matches!(manifest.package.kind, Kind::Application | Kind::Platform)
    } else {
        manifest.package.kind != Kind::Application
    };
    if !valid_role
        || (manifest.package.kind == Kind::Platform) != manifest.platform.is_some()
        || (manifest.platform.is_some() && manifest.project.is_some())
        || (manifest.package.kind != Kind::Application && !manifest.entries.is_empty())
    {
        return Err(format!("invalid package role at '{}'", path.display()));
    }
    if let Some(build) = &manifest.build {
        if manifest.package.kind == Kind::Package {
            return Err(format!(
                "library package at '{}' cannot declare [build]",
                path.display()
            ));
        }
        if manifest.package.kind == Kind::Platform && build.target == Some(BuildTarget::Executable)
        {
            return Err(format!(
                "platform package at '{}' cannot use build target 'executable'",
                path.display()
            ));
        }
        if build.target == Some(BuildTarget::Executable) && build.c_abi.is_some() {
            return Err(format!(
                "build target 'executable' at '{}' cannot configure [build.c-abi]",
                path.display()
            ));
        }
        if let Some(cabi) = &build.c_abi {
            if let Some(prefix) = &cabi.prefix
                && !cabi::is_c_ident(prefix)
            {
                return Err(format!(
                    "invalid C header prefix '{prefix}' at '{}', expected [A-Za-z_][A-Za-z0-9_]*",
                    path.display()
                ));
            }
            if let Some(header) = &cabi.header {
                cabi::validate_header_name(header)
                    .map_err(|e| format!("at '{}': {e}", path.display()))?;
            }
            if let Some(out_dir) = &cabi.out_dir {
                cabi::validate_relative_out_dir(out_dir)
                    .map_err(|e| format!("at '{}': {e}", path.display()))?;
            }
        }
    }
    Ok(manifest)
}

fn qualified(package: &str, module: &str) -> String {
    format!("{package}::{module}")
}

fn imports(
    graph: &Graph,
    package: &PackageFiles,
    project: Option<&Project>,
) -> Result<BTreeMap<String, String>, String> {
    let manifest = &package.manifest;
    let owner = &manifest.package.name;
    let mut visible = BTreeMap::new();
    let mut add = |dep: &str, module: &str| {
        let id = qualified(dep, module);
        if let Some(previous) = visible.insert(module.to_owned(), id.clone()) {
            return Err(format!(
                "ambiguous module in '{owner}': '{previous}' and '{id}'"
            ));
        }
        Ok(())
    };
    // The script itself is not a sibling import: cli.sp can import the platform's cli.
    let entry = (owner == script::APP).then(|| &manifest.entries["app"].path);
    for name in package.modules.keys() {
        if entry.and_then(|path| path.strip_suffix(".sp")) != Some(name) {
            add(owner, name)?;
        }
    }
    for dep in manifest.dependencies.keys() {
        let dependency = &graph[dep];
        if let Some(platform) = &dependency.manifest.platform {
            let Some(project) = project else {
                return Err(format!(
                    "standalone platform '{owner}' cannot depend on platform '{dep}'"
                ));
            };
            if dep != &project.platform {
                return Err(format!(
                    "second platform via '{owner}' -> '{dep}', selected '{}'",
                    project.platform
                ));
            }
            if manifest.project.as_ref().is_none_or(|p| &p.platform != dep)
                || (manifest.package.kind != Kind::Application
                    && !project.platform_packages.contains(owner))
            {
                return Err(format!(
                    "platform access not granted for '{owner}' -> '{dep}'"
                ));
            }
            for name in &platform.exposes {
                add(dep, name)?;
            }
        } else {
            if project.is_none() && dependency.manifest.project.is_some() {
                return Err(format!(
                    "standalone platform '{owner}' cannot depend on platform-specific package '{dep}'"
                ));
            }
            for name in dependency.modules.keys() {
                if dependency
                    .manifest
                    .exports
                    .as_ref()
                    .is_none_or(|e| e.contains(name))
                {
                    add(dep, name)?;
                }
            }
        }
    }
    if let Some(project) = project
        && let Some(requirement) = &manifest.project
        && (!manifest.dependencies.contains_key(&requirement.platform)
            || requirement.platform != project.platform)
    {
        return Err(format!(
            "'{owner}' requires a direct dependency on the selected platform '{}'",
            project.platform
        ));
    }
    Ok(visible)
}

fn local(root: &Path, fetch: bool) -> Result<(Graph, String), String> {
    project(root, fetch, None)
}

fn project(root: &Path, fetch: bool, remove: Option<&str>) -> Result<(Graph, String), String> {
    let mut graph = Graph::new();
    let name = visit(
        &mut graph,
        &mut vec![],
        root,
        &Dependency::Local { path: ".".into() },
        None,
        fetch,
        remove,
    )?;
    Ok((graph, name))
}

pub(super) fn resolve(root: &Path, command: Option<Packages<'_>>) -> Result<Snapshot, String> {
    let path = root.join("spore.toml");
    if path.is_file() {
        let text = read(&path)?;
        if let Some(doc) = targets::Source::parse(&text)? {
            return doc.local(&canonical(root)?, text, command);
        }
    }
    let (graph, name) = match command {
        Some(Packages::Remove(dep)) => project(root, true, Some(dep))?,
        _ => local(root, command.is_some())?,
    };
    resolve_graph(graph, name, command, None)
}

fn resolve_graph(
    mut graph: Graph,
    name: String,
    command: Option<Packages<'_>>,
    script: Option<&Path>,
) -> Result<Snapshot, String> {
    let fetch = command.is_some();
    let (pins, pending) = lock::plan(&mut graph, &name, command, script)?;
    let restore = if script.is_some() {
        "spore fetch --script FILE.sp"
    } else {
        "spore fetch"
    };
    lock::install(&mut graph, &pins, fetch, restore)?;
    let snapshot = assemble(graph, name, &pins)?;
    if let Some(edit) = pending {
        edit.publish()?;
    }
    Ok(snapshot)
}

pub fn preview(root: &Path) -> Result<UpdatePlan, String> {
    Resolution::Update.preview(root)
}

impl Resolution {
    pub fn preview(self, root: &Path) -> Result<UpdatePlan, String> {
        let (graph, name) = local(root, false)?;
        preview_graph(graph, &name, self, None)
    }
}

fn preview_graph(
    mut graph: Graph,
    name: &str,
    mode: Resolution,
    script: Option<&Path>,
) -> Result<UpdatePlan, String> {
    let (after, edit) = lock::plan(&mut graph, name, Some(mode.command()), script)?;
    let Some(edit) = edit else {
        return Ok(UpdatePlan::default());
    };
    let before = edit.before;
    let changes = before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|name| {
            let from = before.get(name).map(|r| r.version.to_string());
            let to = after.get(name).map(|r| r.version.to_string());
            (from != to).then(|| VersionChange {
                name: name.clone(),
                from,
                to,
            })
        })
        .collect();
    Ok(UpdatePlan {
        lock_changed: true,
        changes,
    })
}

pub fn why(root: &Path, name: &str) -> Result<Explanation, String> {
    let (graph, app) = local(root, false)?;
    why_graph(graph, &app, name, None)
}

fn why_graph(
    mut graph: Graph,
    app: &str,
    name: &str,
    script: Option<&Path>,
) -> Result<Explanation, String> {
    let (pins, _) = lock::plan(&mut graph, app, None, script)?;
    let selected = graph
        .get(name)
        .map(|p| p.manifest.package.version.clone())
        .or_else(|| pins.get(name).map(|p| p.version.to_string()))
        .filter(|_| name != app)
        .ok_or_else(|| format!("'{name}' is not a dependency of '{app}'"))?;
    let mut parents = BTreeMap::<&str, Vec<(&str, String)>>::new();
    for (from, package) in &graph {
        for (to, spec) in &package.manifest.dependencies {
            let via = match spec {
                Dependency::Local { path } => format!("path {}", path.display()),
                Dependency::Git { git, rev } => format!("{git}@{rev}"),
                Dependency::Registry(req) => req.clone(),
            };
            parents.entry(to).or_default().push((from, via));
        }
    }
    for (from, pin) in &pins {
        for (to, req) in &pin.dependencies {
            parents.entry(to).or_default().push((from, req.clone()));
        }
    }
    // Visit each reverse edge once, even in a diamond with many distinct paths.
    let mut edges = Vec::new();
    let mut pending = vec![name];
    while let Some(to) = pending.pop() {
        for (from, requirement) in parents.remove(to).unwrap_or_default() {
            edges.push(DependencyEdge {
                from: from.to_owned(),
                to: to.to_owned(),
                requirement,
            });
            pending.push(from);
        }
    }
    Ok(Explanation {
        name: name.to_owned(),
        version: selected,
        edges,
    })
}

impl Platform {
    fn validate(&self, name: &str, has_module: impl Fn(&str) -> bool) -> Result<(), String> {
        if !has_module(&self.contract_module)
            || !has_module(&self.host_module)
            || self.contract_module == self.host_module
            || !identifier(&self.adapter_function)
            || self.target.is_empty()
        {
            return Err(format!(
                "invalid contract, host module or target for '{name}'"
            ));
        }
        if let Some(cabi) = &self.c_abi
            && !cabi::is_c_ident(&cabi.prefix)
        {
            return Err(format!(
                "invalid [platform.c-abi] prefix '{}' for '{name}', expected [A-Za-z_][A-Za-z0-9_]*",
                cabi.prefix
            ));
        }
        for exposed in &self.exposes {
            if !has_module(exposed) || exposed == &self.host_module {
                return Err(format!("invalid exposed module '{name}::{exposed}'"));
            }
        }
        Ok(())
    }
}

fn resolve_cabi_build(
    project_root: &Path,
    kind: Kind,
    platform: &Platform,
    platform_package: &str,
    build: Option<&BuildConfig>,
) -> Result<Option<cabi::CAbiBuild>, String> {
    let active = match kind {
        Kind::Application => {
            if build.is_some_and(|b| b.target == Some(BuildTarget::Executable)) {
                return Ok(None);
            }
            platform.c_abi.is_some()
                || build.is_some_and(|b| b.target == Some(BuildTarget::CAbi) || b.c_abi.is_some())
        }
        Kind::Platform => {
            platform.c_abi.is_some()
                || build.is_some_and(|b| b.target == Some(BuildTarget::CAbi) || b.c_abi.is_some())
        }
        Kind::Package => false,
    };
    if !active {
        return Ok(None);
    }
    let c_abi = build.and_then(|b| b.c_abi.as_ref());
    let prefix = match c_abi.and_then(|c| c.prefix.as_deref()) {
        Some(prefix) => {
            if !cabi::is_c_ident(prefix) {
                return Err(format!(
                    "invalid C header prefix '{prefix}', expected [A-Za-z_][A-Za-z0-9_]*"
                ));
            }
            prefix.to_owned()
        }
        None => match &platform.c_abi {
            Some(p) => p.prefix.clone(),
            None => cabi::default_prefix_for(platform_package)?,
        },
    };
    let header = match c_abi.and_then(|c| c.header.as_deref()) {
        Some(header) => {
            cabi::validate_header_name(header)?;
            header.to_owned()
        }
        None => {
            let default_header = format!("{prefix}_host.h");
            cabi::validate_header_name(&default_header)?;
            default_header
        }
    };
    let out_dir = match c_abi.and_then(|c| c.out_dir.as_ref()) {
        Some(dir) => {
            cabi::validate_relative_out_dir(dir)?;
            dir.clone()
        }
        None => PathBuf::from(cabi::DEFAULT_OUT_DIR),
    };
    Ok(Some(cabi::CAbiBuild {
        project_root: project_root.to_owned(),
        out_dir,
        prefix,
        header,
        sdk_header: c_abi.and_then(|c| c.sdk_header).unwrap_or(true),
        pkg_config: c_abi.and_then(|c| c.pkg_config).unwrap_or(true),
    }))
}

impl Manifest {
    fn entry(&self, has_module: impl Fn(&str) -> bool) -> Result<(&str, &str), String> {
        let entry = self
            .project
            .as_ref()
            .and_then(|project| project.default_entry.as_ref())
            .and_then(|key| self.entries.get(key))
            .ok_or("missing default application entry")?;
        let stem = entry
            .path
            .strip_suffix(".sp")
            .filter(|n| has_module(n) && identifier(&entry.binding))
            .ok_or("expected an application entry file under src and a binding name")?;
        Ok((stem, &entry.binding))
    }
}

fn assemble(graph: Graph, name: String, pins: &registry::Releases) -> Result<Snapshot, String> {
    let root_pkg = &graph[&name];
    // These are the inputs to imports(), entry selection and provider resolution.
    // Exclude checkout paths, but not the selected sources in the lock.
    #[cfg(feature = "native")]
    let manifest_key = {
        let packages: Vec<_> = graph.values().map(|p| &p.manifest).collect();
        let mut hash = blake3::Hasher::new();
        serde_json::to_writer(&mut hash, &(&name, packages, pins)).map_err(|e| e.to_string())?;
        hash.finalize()
    };
    #[cfg(not(feature = "native"))]
    let _ = pins;

    let (project_opt, origin, assembly, cabi_build) = match root_pkg.manifest.package.kind {
        Kind::Application => {
            let project = root_pkg
                .manifest
                .project
                .as_ref()
                .ok_or("the final application must select one platform")?;
            let dep = &project.platform;
            let platform = graph
                .get(dep)
                .filter(|_| root_pkg.manifest.dependencies.contains_key(dep))
                .ok_or_else(|| {
                    format!("platform '{dep}' must be a direct dependency of '{name}'")
                })?;
            let config = platform
                .manifest
                .platform
                .as_ref()
                .ok_or_else(|| format!("'{dep}' is not a platform"))?;
            for pkg in &project.platform_packages {
                if !graph.get(pkg).is_some_and(|p| {
                    p.manifest.package.kind == Kind::Package && p.manifest.project.is_some()
                }) {
                    return Err(format!("unknown platform-specific package '{pkg}'"));
                }
            }
            config.validate(dep, |module| platform.modules.contains_key(module))?;
            let (stem, binding) = root_pkg
                .manifest
                .entry(|module| root_pkg.modules.contains_key(module))?;
            let cabi_build = resolve_cabi_build(
                &root_pkg.root,
                Kind::Application,
                config,
                dep,
                root_pkg.manifest.build.as_ref(),
            )?;
            let origin = Origin {
                root: platform.root.clone(),
                package: dep.clone(),
                version: platform.manifest.package.version.clone(),
                module: config.host_module.clone(),
                target: config.target.clone(),
            };
            let assembly = Assembly {
                entry: Some(format!(
                    "{}.{binding}",
                    qualified(&root_pkg.manifest.package.name, stem)
                )),
                adapter: format!(
                    "{}.{}",
                    qualified(dep, &config.contract_module),
                    config.adapter_function
                ),
                host: qualified(dep, &config.host_module),
                imports: vec![],
            };
            (Some(project), origin, assembly, cabi_build)
        }
        Kind::Platform => {
            let config = root_pkg
                .manifest
                .platform
                .as_ref()
                .ok_or_else(|| format!("'{name}' is not a platform"))?;
            config.validate(&name, |module| root_pkg.modules.contains_key(module))?;
            let cabi_build = resolve_cabi_build(
                &root_pkg.root,
                Kind::Platform,
                config,
                &name,
                root_pkg.manifest.build.as_ref(),
            )?;
            let origin = Origin {
                root: root_pkg.root.clone(),
                package: name.clone(),
                version: root_pkg.manifest.package.version.clone(),
                module: config.host_module.clone(),
                target: config.target.clone(),
            };
            let assembly = Assembly {
                entry: None,
                adapter: format!(
                    "{}.{}",
                    qualified(&name, &config.contract_module),
                    config.adapter_function
                ),
                host: qualified(&name, &config.host_module),
                imports: vec![],
            };
            (None, origin, assembly, cabi_build)
        }
        Kind::Package => {
            return Err(format!("library package '{name}' cannot be built directly"));
        }
    };

    let mut snapshot = Snapshot {
        name,
        provider: None,
        cabi_build: cabi_build.map(Box::new),
        #[cfg(unix)]
        worker: None,
        #[cfg(unix)]
        platform_archive: project_opt
            .and_then(|project| pins.get(&project.platform))
            .and_then(|r| r.archive.as_ref())
            .map(|a| a.sha256.clone()),
        #[cfg(feature = "native")]
        manifest_key,
        origin: Box::new(origin),
        names: vec![],
        sources: vec![],
        manifests: vec![],
        assembly: Box::new(assembly),
    };
    for (owner, package) in &graph {
        let visible = Rc::new(imports(&graph, package, project_opt)?);
        for (module, file) in &package.modules {
            snapshot.names.push(qualified(owner, module));
            snapshot.sources.push(file.clone());
            snapshot.assembly.imports.push(visible.clone());
        }
    }
    snapshot.manifests = graph.into_values().flat_map(|p| p.inputs).collect();
    Ok(snapshot)
}
