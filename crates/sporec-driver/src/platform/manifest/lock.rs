use super::*;
use registry::Policy;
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

fn existing(path: &Path) -> Result<Option<String>, String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => read(path).map(Some),
        Ok(_) => Err(format!("expected a regular file: {}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot inspect '{}': {e}", path.display())),
    }
}

fn load(text: &str) -> Result<Lock, String> {
    let lock: Lock = toml::from_str(text).map_err(|e| format!("invalid spore.lock: {e}"))?;
    if lock.format != 1 {
        return Err(format!("unsupported spore.lock format {}", lock.format));
    }
    Ok(lock)
}

fn install(
    graph: &mut Graph,
    name: &str,
    pin: &registry::Release,
    fetch: bool,
) -> Result<(), String> {
    let package = pin.load(fetch)?;
    let manifest = parse(&package.root, &package.manifest, Some(name))?;
    if manifest.package.version != pin.version.to_string()
        || manifest.dependencies.len() != pin.dependencies.len()
        || manifest.dependencies.iter().any(|(dep, spec)| {
            !matches!(spec, Dependency::Registry(req) if pin.dependencies.get(dep) == Some(req))
        })
    {
        return Err(format!("registry metadata does not match '{name}@{}'", pin.version));
    }
    graph.insert(
        name.to_owned(),
        PackageFiles {
            root: package.root,
            manifest,
            modules: modules(&pin.git, &pin.rev, package.sources)?,
        },
    );
    Ok(())
}

pub(super) fn complete(
    graph: &mut Graph,
    app: &str,
    command: Option<Packages<'_>>,
) -> Result<Option<Edit>, String> {
    let root = graph[app].root.clone();
    let lock_path = root.join("spore.lock");
    let original = existing(&lock_path)?;
    let prior = original.as_deref().map(load).transpose()?;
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
    if needs.is_empty() && prior.is_none() {
        return Ok(None);
    }
    let policy = match command {
        Some(Packages::Update) => Policy::Latest,
        Some(Packages::Add(_)) => Policy::PreferLocked,
        Some(Packages::Fetch { locked: false }) if prior.is_none() => Policy::Latest,
        _ => Policy::Locked,
    };
    let packages = if needs.is_empty() {
        registry::Releases::new()
    } else {
        registry::resolve(
            &needs,
            &graph.keys().map(String::as_str).collect(),
            prior.as_ref().map(|lock| &lock.packages),
            policy,
        )?
    };
    let manifest = if let Some((name, req)) = add {
        let req = req.map_or_else(|| packages[name].version.to_string(), str::to_owned);
        let path = root.join("spore.toml");
        let source = existing(&path)?.ok_or("missing spore.toml")?;
        if parse(&root, &source, None)?.dependencies != graph[app].manifest.dependencies {
            return Err("spore.toml changed during resolution".into());
        }
        let mut doc: DocumentMut = source
            .parse()
            .map_err(|e| format!("invalid spore.toml: {e}"))?;
        if !doc.contains_key("dependencies") {
            doc["dependencies"] = Item::Table(Table::new());
        }
        let table = doc["dependencies"]
            .as_table_like_mut()
            .ok_or("expected a dependencies table")?;
        if table.insert(name, value(req)).is_some() {
            return Err("spore.toml changed during resolution".into());
        }
        let updated = doc.to_string();
        graph.get_mut(app).unwrap().manifest = parse(&root, &updated, None)?;
        Some((source, updated))
    } else {
        None
    };
    let lock = Lock {
        format: 1,
        root: graph[app].manifest.dependencies.clone(),
        inputs,
        packages,
    };
    if policy == Policy::Locked && prior.as_ref() != Some(&lock) {
        return Err("spore.lock does not match dependencies; run `spore update`".into());
    }
    for (name, pin) in &lock.packages {
        install(graph, name, pin, command.is_some())?;
    }
    if manifest.is_none() && prior.as_ref() == Some(&lock) {
        return Ok(None);
    }
    let text = toml::to_string(&lock).map_err(|e| e.to_string())?;
    Ok(Some(Edit {
        root,
        original,
        text,
        manifest,
    }))
}

pub(super) struct Edit {
    root: PathBuf,
    original: Option<String>,
    text: String,
    manifest: Option<(String, String)>,
}

fn stage(path: &Path, original: Option<&str>, text: &str) -> io::Result<NamedTempFile> {
    if existing(path).map_err(io::Error::other)?.as_deref() != original {
        return Err(io::Error::other(format!(
            "{} changed during resolution",
            path.display()
        )));
    }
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
        let path = self.root.join("spore.lock");
        let lock = stage(&path, self.original.as_deref(), &self.text)?;
        let manifest = self.root.join("spore.toml");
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
