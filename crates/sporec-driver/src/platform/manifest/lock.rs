use super::*;
use std::io::{self, Write};
use tempfile::NamedTempFile;
use toml_edit::{DocumentMut, Item, Table, value};

type Dependencies = BTreeMap<String, Dependency>;

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Lock {
    format: u32,
    root: Dependencies,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    inputs: BTreeMap<String, Dependencies>,
    packages: registry::Releases,
}

pub(super) fn existing(path: &Path) -> Result<Option<String>, String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => read(path).map(Some),
        Ok(_) => Err(format!("expected a regular file: {}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot inspect '{}': {e}", path.display())),
    }
}

fn load(text: &str, name: &str) -> Result<Lock, String> {
    let lock: Lock = toml::from_str(text).map_err(|e| format!("invalid {name}: {e}"))?;
    if lock.format != 1 {
        return Err(format!("unsupported {name} format {}", lock.format));
    }
    Ok(lock)
}

pub(super) fn pinned(
    name: &str,
    pin: &registry::Release,
    package: git::Package,
) -> Result<PackageFiles, String> {
    if let Some(a) = &pin.archive {
        pin.validate(name, false)?;
        return targets::projected(name, pin, &a.descriptor, package);
    }
    let expected = pin.directory.is_none().then_some(name);
    let manifest = parse(&package.root, &package.manifest, expected)?;
    if manifest.package.name != name || manifest.package.version != pin.version.to_string()
        || manifest.dependencies.len() != pin.dependencies.len()
        || manifest.dependencies.iter().any(|(dep, spec)| {
            !matches!(spec, Dependency::Registry(req) if pin.dependencies.get(dep) == Some(req))
        })
    {
        return Err(format!("registry metadata does not match '{name}@{}'", pin.version));
    }
    Ok(PackageFiles {
        root: package.root,
        manifest,
        inputs: vec![package.manifest],
        modules: modules(&pin.source(), package.sources)?,
    })
}

pub(super) fn install(
    graph: &mut Graph,
    pins: &registry::Releases,
    fetch: bool,
    restore: &str,
) -> Result<(), String> {
    for (name, pin) in pins {
        graph.insert(name.clone(), pinned(name, pin, pin.load(fetch, restore)?)?);
    }
    Ok(())
}

pub(in super::super) fn tool(
    name: &str,
    pin: &registry::Release,
    index: Option<&registry::Index>,
) -> Result<Snapshot, String> {
    let restore = format!("spore install {name}@{}", pin.version);
    let package = pin.load(index.is_some(), &restore)?;
    let lock = load(
        package.lock.as_deref().ok_or("missing tool lock")?,
        "spore.lock",
    )?;
    let app = pinned(name, pin, package)?;
    let mut pins = tool_pins(name, &app.manifest, lock, index)?;
    let mut graph = Graph::from([(name.to_owned(), app)]);
    install(&mut graph, &pins, index.is_some(), &restore)?;
    pins.insert(name.to_owned(), pin.clone());
    assemble(graph, name.to_owned(), &pins)
}

pub(super) fn check_tool_lock(
    manifest: &Manifest,
    text: &str,
    index: &registry::Index,
) -> Result<(), String> {
    tool_pins(
        &manifest.package.name,
        manifest,
        load(text, "spore.lock")?,
        Some(index),
    )?;
    Ok(())
}

fn tool_pins(
    name: &str,
    manifest: &Manifest,
    lock: Lock,
    index: Option<&registry::Index>,
) -> Result<registry::Releases, String> {
    if lock.root != manifest.dependencies || !lock.inputs.is_empty() || manifest.entries.len() != 1
    {
        return Err("expected one tool entry and a matching registry-only lock".into());
    }
    let needs = lock
        .root
        .iter()
        .map(|(dep, spec)| {
            let Dependency::Registry(req) = spec else {
                return Err("expected a registry-only tool lock".into());
            };
            Ok((dep.clone(), vec![registry::requirement(dep, req)?]))
        })
        .collect::<Result<_, String>>()?;
    let pins = registry::locked(
        &needs,
        &BTreeSet::from([name]),
        &lock.packages,
        "spore.lock",
    )?;
    if let Some(index) = index {
        for (dep, release) in &pins {
            if !index
                .get(dep)
                .is_some_and(|versions| versions.contains(release))
            {
                return Err(format!(
                    "tool pin '{dep}@{}' is not an active registry release",
                    release.version
                ));
            }
        }
    }
    Ok(pins)
}

fn edit_dependency(
    app: &mut PackageFiles,
    name: &str,
    requirement: Option<String>,
) -> Result<(String, String), String> {
    let source = app.inputs.first().ok_or("missing spore.toml")?;
    let mut doc: DocumentMut = source
        .parse()
        .map_err(|e| format!("invalid spore.toml: {e}"))?;
    if !doc.contains_key("dependencies") {
        doc["dependencies"] = Item::Table(Table::new());
    }
    let table = doc["dependencies"]
        .as_table_like_mut()
        .ok_or("expected a dependencies table")?;
    match requirement {
        Some(req) => table.insert(name, value(req)),
        None => table.remove(name),
    };
    let updated = doc.to_string();
    app.manifest = parse(&app.root, &updated, None)?;
    Ok((source.clone(), updated))
}

pub(super) fn plan(
    graph: &mut Graph,
    app: &str,
    command: Option<Packages<'_>>,
    script: Option<&Path>,
) -> Result<(registry::Releases, Option<Edit>), String> {
    let lock_path = script.map_or_else(
        || graph[app].root.join("spore.lock"),
        |path| path.with_added_extension("lock"),
    );
    let lock_name = lock_path.file_name().unwrap().to_string_lossy();
    let suffix = if script.is_some() {
        " --script FILE.sp"
    } else {
        ""
    };
    let original = existing(&lock_path)?;
    let prior = original
        .as_deref()
        .map(|text| load(text, &lock_name))
        .transpose()?;
    let mut needs = registry::Requirements::new();
    let mut inputs = BTreeMap::new();
    for (owner, pkg) in graph.iter() {
        let deps = &pkg.manifest.dependencies;
        if owner != app {
            inputs.insert(owner.clone(), deps.clone());
        }
        for (name, dep) in deps {
            if let Dependency::Registry(req) = dep {
                needs
                    .entry(name.clone())
                    .or_default()
                    .push(registry::requirement(name, req)?);
            }
        }
    }
    let add = if let Some(Packages::Add(arg)) = command {
        let (name, req) = arg
            .split_once('@')
            .map_or((arg, None), |(n, req)| (n, Some(req)));
        if graph[app].manifest.dependencies.contains_key(name) {
            return Err(format!("'{name}' is already a direct dependency"));
        }
        needs
            .entry(name.to_owned())
            .or_default()
            .push(registry::requirement(name, req.unwrap_or("*"))?);
        Some((name, req))
    } else {
        None
    };
    let needs_lock = !needs.is_empty() || prior.is_some();
    if !needs_lock && !matches!(command, Some(Packages::Remove(_))) {
        return Ok((registry::Releases::new(), None));
    }
    // A broken pin in an unchanged graph is an error, not permission to re-resolve.
    let inputs_match = prior
        .as_ref()
        .is_some_and(|lock| lock.root == graph[app].manifest.dependencies && lock.inputs == inputs);
    let locked = match command {
        None => true,
        Some(Packages::Fetch { locked }) => locked || prior.is_some(),
        Some(Packages::Sync | Packages::Remove(_)) => inputs_match,
        Some(Packages::Update | Packages::Add(_)) => false,
    };
    let repair = if inputs_match { "update" } else { "sync" };
    let fixed = graph.keys().map(String::as_str).collect();
    let pins = prior.as_ref().map(|lock| &lock.packages);
    let packages = if needs.is_empty() {
        registry::Releases::new()
    } else if locked {
        let pins = pins.ok_or_else(|| format!("missing {lock_name}; run `spore fetch{suffix}`"))?;
        registry::locked(&needs, &fixed, pins, &lock_name)
            .map_err(|e| format!("{e}; run `spore {repair}{suffix}`"))?
    } else {
        let prefer_locked = matches!(
            command,
            Some(Packages::Sync | Packages::Add(_) | Packages::Remove(_))
        );
        registry::resolve(
            &needs,
            &fixed,
            pins,
            prefer_locked,
            graph[app]
                .manifest
                .project
                .as_ref()
                .map(|p| p.platform.as_str()),
        )?
    };
    let application = graph.get_mut(app).unwrap();
    let manifest = if let Some((name, req)) = add {
        let req = req.map_or_else(|| packages[name].version.to_string(), str::to_owned);
        Some(edit_dependency(application, name, Some(req))?)
    } else if let Some(Packages::Remove(name)) = command {
        Some(edit_dependency(application, name, None)?)
    } else {
        None
    };
    let lock = Lock {
        format: 1,
        root: application.manifest.dependencies.clone(),
        inputs,
        packages,
    };
    let changed = needs_lock && prior.as_ref() != Some(&lock);
    if locked && changed {
        return Err(format!(
            "{lock_name} does not match dependencies; run `spore {repair}{suffix}`"
        ));
    }
    if manifest.is_none() && !changed {
        application.inputs.extend(original);
        return Ok((lock.packages, None));
    }
    let text = changed
        .then(|| toml::to_string(&lock))
        .transpose()
        .map_err(|e| e.to_string())?;
    let before = prior.map(|p| p.packages).unwrap_or_default();
    Ok((
        lock.packages,
        Some(Edit {
            lock_path,
            original,
            text,
            manifest,
            before,
        }),
    ))
}

pub(super) struct Edit {
    pub before: registry::Releases,
    lock_path: PathBuf,
    original: Option<String>,
    text: Option<String>,
    manifest: Option<(String, String)>,
}

fn check_original(path: &Path, original: Option<&str>) -> io::Result<()> {
    if existing(path).map_err(io::Error::other)?.as_deref() != original {
        return Err(io::Error::other(format!(
            "{} changed during resolution",
            path.display()
        )));
    }
    Ok(())
}

fn stage(path: &Path, original: Option<&str>, text: &str) -> io::Result<NamedTempFile> {
    check_original(path, original)?;
    let mut file = NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(text.as_bytes())?;
    if original.is_some() {
        file.as_file()
            .set_permissions(path.metadata()?.permissions())?;
    }
    Ok(file)
}

impl Edit {
    pub(super) fn publish(self) -> Result<(), String> {
        self.write()
            .map_err(|e| format!("cannot update project: {e}"))
    }

    fn write(self) -> io::Result<()> {
        let path = self.lock_path;
        let manifest = path.with_file_name("spore.toml");
        let Some(text) = self.text else {
            check_original(&path, self.original.as_deref())?;
            let (before, after) = self.manifest.unwrap();
            stage(&manifest, Some(&before), &after)?.persist(manifest)?;
            return Ok(());
        };
        let lock = stage(&path, self.original.as_deref(), &text)?;
        let mut rollback = None;
        if let Some((before, after)) = self.manifest {
            let updated = stage(&manifest, Some(&before), &after)?;
            rollback = Some(stage(&manifest, Some(&before), &before)?);
            updated.persist(&manifest)?;
        }
        let publish = if self.original.is_some() {
            lock.persist(path)
        } else {
            lock.persist_noclobber(path)
        };
        if let Err(e) = publish {
            if let Some(before) = rollback {
                before.persist(manifest)?;
            }
            return Err(e.into());
        }
        Ok(())
    }
}
pub(super) fn publish_tool(
    lock_path: PathBuf,
    original: Option<String>,
    data: String,
) -> Result<(), String> {
    Edit {
        lock_path,
        original,
        text: Some(data),
        manifest: None,
        before: registry::Releases::new(),
    }
    .publish()
}
