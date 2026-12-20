use super::*;
use sporec_parser::parse::documentation::{self, Declaration};

#[derive(Serialize)]
pub(super) struct Entry {
    pub name: String,
    pub kind: &'static str,
    pub module: String,
    pub file: String,
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub docstring: String,
    pub tokens: Vec<String>,
    pub definition: bool,
    pub signature: String,
    pub visibility: &'static str,
    pub origin: Option<&'static str>,
    pub target: Option<String>,
    pub group: Option<String>,
    pub group_id: Option<String>,
    pub doc_offsets: Vec<usize>,
    pub since: Option<String>,
    pub deprecated: Option<String>,
    pub examples: Vec<String>,
}

impl Entry {
    pub fn id(&self) -> String {
        format!("{}:{}", self.kind, self.name)
    }
    pub fn parent(&self) -> &str {
        self.name.rsplit_once('.').map_or("", |(parent, _)| parent)
    }
    pub fn container(&self) -> bool {
        matches!(self.kind, "module" | "case" | "type")
    }
    fn instance(&self) -> bool {
        matches!(self.kind, "field" | "property" | "method")
    }

    fn new(module: &str, file: &str, d: Declaration<'_>) -> Self {
        let tokens = d
            .tokens
            .into_iter()
            .map(|s| {
                if s.starts_with("\"\"\"") {
                    json!(sporec_parser::block_string(s, |_| {})).to_string()
                } else {
                    s.to_owned()
                }
            })
            .collect();
        Self {
            name: d.name,
            kind: d.kind,
            module: module.into(),
            file: file.into(),
            line: d.line,
            start: d.span.start,
            end: d.span.end,
            docstring: d.text,
            tokens,
            definition: d.definition,
            signature: d.signature.into(),
            visibility: "pub",
            origin: d.origin,
            target: None,
            group: None,
            group_id: None,
            doc_offsets: d.offsets,
            since: d.since,
            deprecated: d.deprecated,
            examples: d.examples,
        }
    }

    fn merge(&mut self, mut other: Self) -> Result<()> {
        if self.kind != other.kind
            || !matches!(self.kind, "fn" | "static")
            || self.origin.is_some()
            || other.origin.is_some()
            || self.definition == other.definition
            || self.tokens != other.tokens
        {
            return Err(format!(
                "duplicate public name: {} at lines {}, {}",
                self.name, self.line, other.line
            )
            .into());
        }
        if self.definition {
            std::mem::swap(self, &mut other);
        }
        let duplicate = if !self.docstring.is_empty() && !other.docstring.is_empty() {
            Some("docstring")
        } else if self.since.is_some() && other.since.is_some() {
            Some("since")
        } else if self.deprecated.is_some() && other.deprecated.is_some() {
            Some("deprecated")
        } else if !self.examples.is_empty() && !other.examples.is_empty() {
            Some("examples")
        } else {
            None
        };
        if let Some(field) = duplicate {
            return Err(format!(
                "duplicate {field}: {} at lines {}, {}",
                self.name, self.line, other.line
            )
            .into());
        }
        if self.docstring.is_empty() {
            self.docstring = other.docstring;
            self.doc_offsets = other.doc_offsets;
        }
        self.since = self.since.take().or(other.since);
        self.deprecated = self.deprecated.take().or(other.deprecated);
        self.examples.extend(other.examples);
        self.definition = true;
        Ok(())
    }
}

#[derive(Serialize, Default)]
pub(super) struct Reference {
    pub entries: IndexMap<String, Entry>,
    pub examples: IndexMap<String, Example>,
    version: u8,
    pub translations: Vec<String>,
    pub source_language: String,
    pub groups: IndexMap<String, String>,
    pub order: IndexMap<String, usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    format: u8,
    source_language: Option<String>,
    #[serde(default)]
    translations: Vec<String>,
    #[serde(default)]
    groups: IndexMap<String, Group>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    title: String,
    members: Vec<String>,
}

fn modules(root: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    for item in fs::read_dir(root)? {
        let item = item?;
        if item.file_type()?.is_dir() && item.file_name() != "locales" {
            modules(&item.path(), paths)?;
        } else if item.file_type()?.is_file()
            && item.path().extension().is_some_and(|ext| ext == "sp")
        {
            paths.push(item.path());
        }
    }
    Ok(())
}

impl Reference {
    pub fn read(directory: Option<&Path>) -> Result<Self> {
        let mut r = Self {
            version: 1,
            source_language: "und".into(),
            ..Self::default()
        };
        if let Some(root) = directory {
            let mut paths = Vec::new();
            modules(root, &mut paths)?;
            paths.sort();
            if paths.is_empty() {
                return Err(format!("no .sp modules in {}", root.display()).into());
            }
            for path in paths {
                let module = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty() && !s.contains(['.', ':']))
                    .ok_or("invalid module name")?;
                let file = path
                    .strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                r.add(
                    module,
                    &format!("stdlib/{file}"),
                    &fs::read_to_string(&path)?,
                )?;
            }
            let path = root.join("docs.toml");
            if path.try_exists()? {
                r.configure(&fs::read_to_string(path)?)?;
            }
        } else {
            for module in sporec_stdlib::all() {
                r.add(
                    module.logical_name,
                    &format!("stdlib/{}", module.file_name),
                    module.source,
                )?;
            }
            r.configure(include_str!("../../../../../stdlib/docs.toml"))?;
        }
        Ok(r)
    }

    fn add(&mut self, module: &str, file: &str, source: &str) -> Result<()> {
        let docs = documentation::extract(module, source).map_err(|e| format!("{file}: {e}"))?;
        let mut errors: Vec<_> = docs.errors.iter().map(ToString::to_string).collect();
        let mut names: IndexMap<String, Vec<Entry>> = IndexMap::new();
        let mut merged = BTreeSet::new();
        for d in docs.declarations {
            let item = Entry::new(module, file, d);
            let slots = names.entry(item.name.clone()).or_default();
            if let Some(existing) = slots.iter_mut().find(|e| e.instance() == item.instance()) {
                if !merged.insert(item.id()) {
                    return Err(format!("duplicate public name: {}", item.name).into());
                }
                existing.merge(item)?;
            } else {
                slots.push(item);
            }
        }
        for (name, slots) in names {
            let qualified = slots.len() > 1;
            for item in slots {
                let key = if qualified { item.id() } else { name.clone() };
                if item.docstring.trim().is_empty() {
                    errors.push(format!("missing docstring at byte {}: {key}", item.start));
                }
                if let Err(error) = markdown::check_fences(&item) {
                    errors.push(error.to_string());
                }
                if self.entries.insert(key.clone(), item).is_some() {
                    errors.push(format!("duplicate public name: {key}"));
                }
            }
        }
        if !errors.is_empty() {
            return Err(format!("{file}: {}", errors.join("\n")).into());
        }
        Ok(())
    }

    fn configure(&mut self, text: &str) -> Result<()> {
        let config: Config = toml::from_str(text).map_err(|e| format!("docs.toml: {e}"))?;
        if config.format != 1 {
            return Err("invalid docs.toml catalog".into());
        }
        self.source_language =
            library::language_tag(config.source_language.as_deref().unwrap_or("und"))?;
        if !config.translations.is_empty() && matches!(self.source_language.as_str(), "zh" | "und")
        {
            return Err("translations require an unambiguous source language".into());
        }
        for tag in config.translations {
            let tag = library::language_tag(&tag)?;
            if tag == self.source_language
                || self.translations.contains(&tag)
                || matches!(tag.as_str(), "zh" | "und")
            {
                return Err(format!("duplicate or ambiguous language: {tag}").into());
            }
            self.translations.push(tag);
        }
        for (id, group) in config.groups {
            if !id.starts_with(|c: char| c.is_ascii_lowercase())
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                || group.title.trim().is_empty()
            {
                return Err(format!("invalid group: {id}").into());
            }
            self.groups.insert(id.clone(), group.title);
            for key in group.members {
                let item = self
                    .entries
                    .get_mut(&key)
                    .ok_or_else(|| format!("unknown public group member: {key}"))?;
                if item.group_id.replace(id.clone()).is_some() {
                    return Err(format!("duplicate group member: {key}").into());
                }
                self.order.insert(key, self.order.len());
            }
        }
        let mut inherited = BTreeMap::new();
        for item in self.entries.values_mut() {
            if item.group_id.is_none() {
                item.group_id = inherited.get(item.parent()).cloned();
            }
            if let Some(id) = &item.group_id {
                item.group = Some(self.groups[id].clone());
                if item.container() {
                    inherited.insert(item.name.clone(), id.clone());
                }
            }
        }
        Ok(())
    }

    pub fn lookup(&self, query: &str) -> Result<&str> {
        if let Some((key, _)) = self.entries.get_key_value(query) {
            return Ok(key);
        }
        let (kind, suffix) = query.rsplit_once(':').unwrap_or(("", query));
        if let Some((key, item)) = self.entries.get_key_value(suffix)
            && item.kind == kind
        {
            return Ok(key);
        }
        let tail = format!(".{suffix}");
        let matches: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, e)| {
                (kind.is_empty() || e.kind == kind) && (e.name == suffix || e.name.ends_with(&tail))
            })
            .map(|(k, _)| k.as_str())
            .collect();
        match matches.as_slice() {
            [one] => Ok(one),
            [] => Err(format!("unknown public name: {query}").into()),
            _ => Err(format!("ambiguous name {query}: {}", matches.join(", ")).into()),
        }
    }

    pub fn members(&self, name: &str) -> Vec<(&str, &Entry)> {
        let mut members: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, e)| e.parent() == name)
            .map(|(k, e)| (k.as_str(), e))
            .collect();
        members.sort_by_key(|(k, _)| self.order.get(*k).copied().unwrap_or(self.order.len()));
        members
    }
}
