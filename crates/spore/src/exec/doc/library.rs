use super::*;
use catalog::Catalog;
use icu_locale::{Locale, LocaleCanonicalizer, LocaleExpander};
use sha2::{Digest, Sha256};

const INTERFACES: [&str; 2] = ["en", "zh-Hans"];

fn locale(tag: &str) -> Result<Locale> {
    let mut locale: Locale = tag
        .parse()
        .map_err(|_| format!("invalid language tag: {tag}"))?;
    if tag.contains('_') {
        return Err(format!("invalid language tag: {tag}").into());
    }
    LocaleCanonicalizer::new_extended().canonicalize(&mut locale);
    Ok(locale)
}

pub(super) fn language_tag(tag: &str) -> Result<String> {
    Ok(locale(tag)?.to_string())
}

fn candidates(tag: &str) -> Result<Vec<String>> {
    let locale = locale(tag)?;
    let tag = locale.to_string();
    let base = locale.id.language.to_string();
    if base == "und" {
        return Ok(vec![tag]);
    }
    let expander = LocaleExpander::new_extended();
    let mut expanded = locale.id.clone();
    expander.maximize(&mut expanded);
    let mut default = base.parse()?;
    expander.maximize(&mut default);
    let mut result = Vec::new();
    let mut value = tag.as_str();
    while let Some((parent, _)) = value.rsplit_once('-') {
        result.push(value.to_owned());
        value = parent;
        if let Some((parent, singleton)) = value.rsplit_once('-')
            && singleton.len() == 1
        {
            value = parent;
        }
    }
    if (base == "zh" || expanded.script != default.script)
        && let Some(script) = expanded.script
    {
        if locale.id.script.is_none()
            && let Some(region) = locale.id.region
        {
            result.push(format!("{base}-{script}-{region}"));
        }
        result.push(format!("{base}-{script}"));
    } else {
        result.push(base);
    }
    result.dedup();
    Ok(result)
}

pub(super) fn digest(data: &Value) -> String {
    // v1 hashes sorted, compact UTF-8 JSON, not the order used for presentation.
    let mut sorted = data.clone();
    sorted.sort_all_objects();
    let bytes = Sha256::digest(sorted.to_string());
    use std::fmt::Write;
    let mut result = String::from("v1:sha256:");
    for b in bytes {
        write!(result, "{b:02x}").unwrap();
    }
    result
}

pub(super) struct Material {
    pub module: String,
    pub source: Value,
    pub based_on: String,
}

impl Material {
    fn new(module: &str, source: Value) -> Self {
        Self {
            module: module.into(),
            based_on: digest(&source),
            source,
        }
    }
}

fn materials(reference: &Reference) -> Result<IndexMap<String, Material>> {
    let mut items = IndexMap::new();
    let mut containers = BTreeMap::new();
    for entry in reference.entries.values() {
        let mut interface: Vec<Value> = if entry.parent().is_empty() {
            vec![]
        } else {
            containers
                .get(entry.parent())
                .cloned()
                .ok_or_else(|| format!("unresolved container of {}", entry.name))?
        };
        interface.push(json!({"kind":entry.kind, "name":entry.name, "origin":entry.origin, "visibility":entry.visibility, "tokens":entry.tokens}));
        if entry.container() {
            containers.insert(&entry.name[..], interface.clone());
        }
        let examples: Vec<_> = entry.examples.iter().map(|key| {
            let example = &reference.examples[key];
            json!({"key":key, "source":example.source.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}'], "\n"),
                "stop":example.stop,"type":example.ty, "value":example.value})
        }).collect();
        let source = json!({"format":1, "package":"stdlib", "source_language":reference.source_language,
            "name":entry.name, "kind":entry.kind, "text":entry.docstring, "deprecated":entry.deprecated,
            "interface":interface, "examples":examples, "target":null});
        items.insert(entry.id(), Material::new(&entry.module, source));
    }
    for (id, title) in &reference.groups {
        items.insert(format!("group:{id}"), Material::new("groups", json!({"format":1, "package":"stdlib",
            "source_language": reference.source_language, "kind":"group", "name":id, "title":title})));
    }
    Ok(items)
}

#[derive(Serialize)]
pub(super) struct Choice {
    pub resolved_language: String,
    pub selection: &'static str,
    skipped: Vec<Value>,
    fields: BTreeMap<String, String>,
    revision: String,
}

pub(super) struct Reading {
    pub requested: Vec<String>,
    pub ui: String,
    pub choices: IndexMap<String, Choice>,
    groups: IndexMap<String, Choice>,
}

impl Reading {
    pub fn text<'a>(&'a self, key: &str, entry: &'a Entry) -> &'a str {
        self.choices[key]
            .fields
            .get("text")
            .unwrap_or(&entry.docstring)
    }
    pub fn deprecated<'a>(&'a self, key: &str, entry: &'a Entry) -> Option<&'a str> {
        self.choices[key]
            .fields
            .get("deprecated")
            .or(entry.deprecated.as_ref())
            .map(String::as_str)
    }
    pub fn group<'a>(&'a self, entry: &'a Entry) -> Option<&'a str> {
        let id = entry.group_id.as_ref()?;
        self.groups[id]
            .fields
            .get("title")
            .or(entry.group.as_ref())
            .map(String::as_str)
    }
}

pub(super) struct Library<'a> {
    pub reference: &'a Reference,
    items: IndexMap<String, Material>,
    catalogs: BTreeMap<String, Catalog>,
}

impl<'a> Library<'a> {
    pub fn new(reference: &'a Reference, directory: Option<&Path>) -> Result<Self> {
        let items = materials(reference)?;
        let catalogs = reference
            .translations
            .iter()
            .map(|lang| (lang.clone(), Catalog::read(directory, lang, &items)))
            .collect();
        Ok(Self {
            reference,
            items,
            catalogs,
        })
    }

    fn choose(&self, key: &str, preferences: &[Vec<String>]) -> Choice {
        let source = &self.reference.source_language;
        let mut choice = Choice {
            resolved_language: source.clone(),
            selection: if preferences.is_empty() {
                "original"
            } else {
                "fallback"
            },
            skipped: vec![],
            fields: BTreeMap::new(),
            revision: self.items[key].based_on.clone(),
        };
        let mut seen = BTreeSet::new();
        for (p, tags) in preferences.iter().enumerate() {
            for (i, lang) in tags.iter().enumerate() {
                if !seen.insert(lang) {
                    continue;
                }
                if lang != source {
                    let row = self.catalogs.get(lang).map(|c| &c.records[key]);
                    let status = row.map_or("missing", |r| r.status);
                    if status != "current" {
                        choice
                            .skipped
                            .push(json!({"language":lang, "reason":status}));
                        continue;
                    }
                    let row = row.unwrap();
                    choice.fields.clone_from(&row.fields);
                    choice.revision = row.revision(lang);
                }
                choice.resolved_language.clone_from(lang);
                choice.selection = if p > 0 {
                    "next_preference"
                } else if i > 0 {
                    "parent"
                } else {
                    "exact"
                };
                return choice;
            }
        }
        choice
    }

    pub fn read(&self, languages: &[String], ui: Option<&str>) -> Result<Reading> {
        let requested = languages
            .iter()
            .map(|t| language_tag(t))
            .collect::<Result<Vec<_>>>()?;
        let preferences: Vec<_> = requested
            .iter()
            .map(|t| candidates(t))
            .collect::<Result<_>>()?;
        let interface = if let Some(tag) = ui {
            candidates(tag)?
        } else {
            preferences.iter().flatten().cloned().collect()
        };
        let ui = interface
            .into_iter()
            .chain([self.reference.source_language.clone()])
            .find(|s| INTERFACES.contains(&s.as_str()))
            .unwrap_or_else(|| "en".into());
        let choices = self
            .reference
            .entries
            .iter()
            .map(|(key, e)| (key.clone(), self.choose(&e.id(), &preferences)))
            .collect();
        let groups = self
            .reference
            .groups
            .keys()
            .map(|id| {
                (
                    id.clone(),
                    self.choose(&format!("group:{id}"), &preferences),
                )
            })
            .collect();
        Ok(Reading {
            requested,
            ui,
            choices,
            groups,
        })
    }

    pub fn check(&self) -> Result<()> {
        let mut errors = Vec::new();
        for (lang, catalog) in &self.catalogs {
            errors.extend(
                catalog
                    .errors
                    .iter()
                    .map(|error| format!("{lang}: {error}")),
            );
            for (key, row) in &catalog.records {
                if row.status == "invalid" {
                    errors.push(format!("{lang}: {key}: {}", row.reason));
                }
            }
        }
        if !errors.is_empty() {
            return Err(errors.join("\n").into());
        }
        Ok(())
    }

    pub fn report(&self, languages: &[String]) -> Result<IndexMap<String, Value>> {
        let mut report = IndexMap::new();
        let languages = if languages.is_empty() {
            &self.reference.translations
        } else {
            languages
        };
        for tag in languages {
            if tag == &self.reference.source_language {
                continue;
            }
            let missing;
            let catalog = if let Some(catalog) = self.catalogs.get(tag) {
                catalog
            } else {
                missing = Catalog::missing(&self.items);
                &missing
            };
            let mut info = catalog.summary(tag, &self.items);
            let ui = INTERFACES.contains(&tag.as_str());
            let parents = self
                .read(std::slice::from_ref(tag), None)?
                .choices
                .values()
                .filter(|c| c.selection == "parent")
                .count();
            info["ui"] = json!(ui);
            info["parents"] = json!(parents);
            info["complete"] = json!(
                ui && catalog.errors.is_empty()
                    && catalog.records.values().all(|r| r.status == "current")
            );
            report.insert(tag.clone(), info);
        }
        Ok(report)
    }

    pub fn export(&self, view: &Reading, selected: Option<&str>) -> Value {
        let r = self.reference;
        let mut entries = json!({});
        let mut examples = json!({});
        for (key, item) in &r.entries {
            if selected.is_some_and(|k| k != key) {
                continue;
            }
            let mut entry = json!(item);
            let fields = entry.as_object_mut().unwrap();
            fields.remove("tokens");
            fields.remove("definition");
            if !view.requested.is_empty() {
                let choice = &view.choices[key];
                entry["resolved_language"] = json!(choice.resolved_language);
                entry["selection"] = json!(choice.selection);
                entry["skipped"] = json!(choice.skipped);
                entry["revision"] = json!(choice.revision);
                entry["based_on"] = json!(self.items[&item.id()].based_on);
                entry["localized"] = json!({"text":view.text(key, item), "deprecated":view.deprecated(key, item), "group":view.group(item)});
            }
            entries[key] = entry;
            for id in &item.examples {
                examples[id] = json!(r.examples[id]);
            }
        }
        if view.requested.is_empty() {
            return json!({"version":1, "source_language":r.source_language, "groups":r.groups, "order":r.order, "entries":entries, "examples":examples});
        }
        let mut groups = json!({});
        for (id, choice) in &view.groups {
            if selected.is_some_and(|key| r.entries[key].group_id.as_ref() != Some(id)) {
                continue;
            }
            groups[id] = json!(choice);
            groups[id]["title"] = json!(choice.fields.get("title").unwrap_or(&r.groups[id]));
        }
        json!({"version":2, "package":"stdlib", "snapshot":digest(&json!(r)), "source_language":r.source_language,
            "requested":view.requested, "ui":view.ui, "entries":entries, "examples":examples, "groups":groups})
    }

    pub fn review(&self, path: Option<&Path>) -> Result<Value> {
        let mut previous = serde_json::Map::new();
        if let Some(path) = path {
            let mut baseline: Value = serde_json::from_slice(&fs::read(path)?)?;
            if baseline["version"] != 1
                || baseline["package"] != "stdlib"
                || !baseline["items"]
                    .as_object()
                    .is_some_and(|items| items.values().all(|row| row["source"].is_object()))
            {
                return Err("invalid review baseline".into());
            }
            previous = std::mem::take(baseline["items"].as_object_mut().unwrap());
        }
        let mut items = json!({});
        for (key, item) in &self.items {
            let source = &item.source;
            let (template, slots) = markdown::slots(
                source["text"]
                    .as_str()
                    .or_else(|| source["title"].as_str())
                    .unwrap(),
            );
            let mut translations = json!({});
            for (lang, catalog) in &self.catalogs {
                let row = &catalog.records[key];
                translations[lang] = json!({"status":row.status, "based_on":row.based_on});
            }
            let mut row = json!({"module":item.module, "source":source, "based_on":item.based_on, "template":template, "slots":slots, "translations":translations});
            if source["kind"] != "group" {
                let e = &self.reference.entries[self.reference.lookup(key)?];
                row["signature"] = json!(e.signature);
                row["location"] = json!(format!("{}:{}", e.file, e.line));
            }
            if path.is_some() {
                let old = previous.remove(key).unwrap_or_default();
                let mut changes = json!({});
                for (field, value) in source.as_object().unwrap() {
                    let before = &old["source"][field];
                    if before != value {
                        changes[field] = json!({"before":before, "after":value});
                    }
                }
                row["changes"] = changes;
            }
            items[key] = row;
        }
        let removed: BTreeSet<_> = previous.keys().collect();
        Ok(json!({"version":1, "package":"stdlib", "items":items, "removed":removed}))
    }
}
