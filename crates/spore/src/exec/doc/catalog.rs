use super::*;
use library::{Material, digest};

type Fields = BTreeMap<String, String>;

pub(super) struct Record {
    pub status: &'static str,
    pub fields: Fields,
    pub based_on: String,
    pub reason: String,
}

impl Record {
    fn new(status: &'static str) -> Self {
        Self {
            status,
            fields: Fields::new(),
            based_on: String::new(),
            reason: String::new(),
        }
    }

    fn validate(item: &Material, row: &toml::Table) -> Result<Self> {
        let keys: &[_] = if item.source["kind"] == "group" {
            &["title"]
        } else {
            &["text", "deprecated"]
        };
        if row.keys().any(|k| {
            !matches!(k.as_str(), "name" | "kind" | "based_on") && !keys.contains(&k.as_str())
        }) {
            return Err("unauthorized fields".into());
        }
        let revision = row
            .get("based_on")
            .and_then(toml::Value::as_str)
            .unwrap_or_default();
        if !revision.strip_prefix("v1:sha256:").is_some_and(|sha| {
            sha.len() == 64
                && sha
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err("invalid revision".into());
        }
        let mut record = Self::new("outdated");
        record.based_on = revision.into();
        if item.based_on != revision {
            return Ok(record);
        }
        for &key in keys {
            let source = item.source[key].as_str();
            if source.is_none() && !row.contains_key(key) {
                continue;
            }
            let value = row
                .get(key)
                .and_then(toml::Value::as_str)
                .filter(|s| !s.trim().is_empty());
            let (Some(source), Some(value)) = (source, value) else {
                return Err(format!("missing or unexpected {key}").into());
            };
            if key == "title" && value.contains('\n') {
                return Err("invalid text".into());
            }
            record
                .fields
                .insert(key.into(), markdown::translate(source, value)?);
        }
        record.status = "current";
        Ok(record)
    }

    pub fn revision(&self, tag: &str) -> String {
        digest(&json!([tag, self.fields]))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    format: u8,
    language: String,
    module: String,
    #[serde(default)]
    entry: Vec<toml::Table>,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub records: BTreeMap<String, Record>,
    pub errors: Vec<String>,
}

const LIMIT: u64 = 1 << 20;

impl Catalog {
    pub fn missing(items: &IndexMap<String, Material>) -> Self {
        let records = items
            .keys()
            .map(|k| (k.clone(), Record::new("missing")))
            .collect();
        Self {
            records,
            errors: vec![],
        }
    }

    pub fn read(root: Option<&Path>, language: &str, items: &IndexMap<String, Material>) -> Self {
        let mut catalog = Self::default();
        if let Some(root) = root {
            if let Err(error) = catalog.directory(&root.join("locales"), language, items) {
                catalog.errors.push(error.to_string());
            }
        } else if language == "zh-Hans" {
            macro_rules! bundled {
                ($($name:literal),*) => { $(catalog.add($name, language, items, include_str!(concat!("../../../../../stdlib/locales/zh-Hans/", $name, ".toml")));)* };
            }
            bundled!("builtin", "bytes", "groups", "numeric", "os", "task");
        }
        for key in items.keys() {
            catalog
                .records
                .entry(key.clone())
                .or_insert_with(|| Record::new("missing"));
        }
        catalog
    }

    fn directory(
        &mut self,
        root: &Path,
        language: &str,
        items: &IndexMap<String, Material>,
    ) -> Result<()> {
        let dir = root.join(language);
        if root.is_symlink() || dir.is_symlink() {
            return Err("unsafe locales directory".into());
        }
        if !root.try_exists()? {
            return Ok(());
        }
        for file in fs::read_dir(root)? {
            let name = file?.file_name();
            if name.eq_ignore_ascii_case(language) && name != language {
                return Err("ambiguous locale directory or wrong case".into());
            }
        }
        if !dir.try_exists()? {
            return Ok(());
        }
        let mut paths = fs::read_dir(dir)?
            .map(|f| f.map(|e| e.path()))
            .collect::<io::Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
            let filename = path.file_name().unwrap().to_string_lossy();
            let Some(module) = filename.strip_suffix(".toml") else {
                self.errors.push(format!("unexpected resource: {filename}"));
                continue;
            };
            match path.symlink_metadata() {
                Ok(m) if m.is_file() && m.len() <= LIMIT => match fs::read_to_string(&path) {
                    Ok(text) => self.add(module, language, items, &text),
                    Err(error) => self.errors.push(format!("{filename}: {error}")),
                },
                _ => self
                    .errors
                    .push(format!("{filename}: unsafe or oversized file")),
            }
        }
        Ok(())
    }

    fn add(
        &mut self,
        module: &str,
        language: &str,
        items: &IndexMap<String, Material>,
        text: &str,
    ) {
        let resource = match toml::from_str::<Resource>(text) {
            Ok(data) if data.format == 1 && data.language == language && data.module == module => {
                data
            }
            _ => {
                self.errors.push(format!(
                    "{module}.toml: invalid TOML, format, language or module"
                ));
                return;
            }
        };
        for row in resource.entry {
            let identity = |key: &str| {
                row.get(key)
                    .and_then(toml::Value::as_str)
                    .filter(|s| !s.is_empty())
            };
            let (Some(kind), Some(name)) = (identity("kind"), identity("name")) else {
                self.errors.push(format!("{module}.toml: missing identity"));
                continue;
            };
            let key = format!("{kind}:{name}");
            let record = if self.records.contains_key(&key) {
                Err("duplicate translation".into())
            } else if let Some(item) = items.get(&key) {
                if item.module == module {
                    Record::validate(item, &row)
                } else {
                    Err("wrong module".into())
                }
            } else {
                Ok(Record::new("orphaned"))
            };
            self.records.insert(
                key,
                record.unwrap_or_else(|error| Record {
                    reason: error.to_string(),
                    ..Record::new("invalid")
                }),
            );
        }
    }

    pub fn summary(&self, tag: &str, items: &IndexMap<String, Material>) -> Value {
        let mut counts = BTreeMap::from([("invalid", self.errors.len())]);
        let mut entries = BTreeMap::new();
        let mut reasons = BTreeMap::new();
        for (key, record) in &self.records {
            *counts.entry(record.status).or_default() += 1;
            entries.insert(key, record.status);
            if !record.reason.is_empty() {
                reasons.insert(key, &record.reason);
            }
        }
        let mut coverage = json!({});
        for kind in ["module", "group", "declaration"] {
            let mut total = 0;
            let mut current = 0;
            for (key, item) in items {
                let category = item.source["kind"]
                    .as_str()
                    .filter(|k| matches!(*k, "module" | "group"))
                    .unwrap_or("declaration");
                if category == kind {
                    total += 1;
                    if self.records[key].status == "current" {
                        current += 1;
                    }
                }
            }
            coverage[kind] = json!({"total":total, "current":current});
        }
        json!({"language":tag, "counts":counts, "errors": self.errors, "entries":entries, "reasons":reasons, "coverage":coverage})
    }
}
