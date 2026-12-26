use super::*;
use sporec_parser::parse::documentation::bindings;
use std::process::{Command, Stdio};

#[derive(Deserialize, Serialize)]
struct Expected {
    #[serde(rename = "type")]
    ty: Option<String>,
    value: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Case {
    file: String,
    source: String,
    stop: String,
    rules: Vec<String>,
    bindings: BTreeMap<String, Expected>,
}

#[derive(Deserialize)]
pub(super) struct Examples {
    cases: BTreeMap<String, Case>,
    credits: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize)]
pub(super) struct Example {
    pub file: String,
    pub source: String,
    pub stop: String,
    pub rules: Vec<String>,
    pub snippet: String,
    #[serde(rename = "type")]
    pub ty: Option<String>,
    pub value: Option<String>,
    pub verified_by: Vec<String>,
}

impl Examples {
    pub fn load(
        repo: Option<&Path>,
        directory: Option<&Path>,
        entries: &IndexMap<String, Entry>,
    ) -> Result<Self> {
        let Some(repo) = repo else {
            let cases = if let Some(dir) = directory
                && dir.join("examples.json").try_exists()?
            {
                serde_json::from_slice(&fs::read(dir.join("examples.json"))?)?
            } else {
                serde_json::from_str(include_str!("../../../../../stdlib/examples.json"))?
            };
            return Ok(Self {
                cases,
                credits: BTreeMap::new(),
            });
        };
        // Only an explicit, trusted checkout may supply executable verifier code.
        let repo = repo.canonicalize()?;
        if !repo.join("src/spore_spec/catalog.py").is_file() {
            return Err(format!("not a spore-spec checkout: {}", repo.display()).into());
        }
        let ids: BTreeSet<_> = entries
            .values()
            .flat_map(|entry| &entry.examples)
            .map(|key| key.split('#').next().unwrap())
            .collect();
        let mut child = Command::new("python3")
            .args(["-I", "-S", "-c", include_str!("examples.py")])
            .arg(repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("--spec-repo requires Python 3.12+: {e}"))?;
        let input = serde_json::to_writer(child.stdin.take().unwrap(), &ids);
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err("spore-spec example verification failed".into());
        }
        input?;
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    pub fn bundle(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(&serde_json::to_value(
            &self.cases,
        )?)?)
    }

    pub fn select(
        &self,
        entries: &IndexMap<String, Entry>,
        directory: Option<&Path>,
    ) -> Result<IndexMap<String, Example>> {
        // Library examples have no spec verdict and must not enter the exported spec bundle.
        let local: BTreeMap<String, Case> = if let Some(dir) = directory {
            let path = dir.join("local-examples.toml");
            if path.try_exists()? {
                toml::from_str(&fs::read_to_string(path)?)?
            } else {
                BTreeMap::new()
            }
        } else {
            toml::from_str(include_str!("../../../../../stdlib/local-examples.toml"))?
        };
        for (id, case) in &local {
            if self.cases.contains_key(id) {
                return Err(format!("{id}: example defined by both library and spec").into());
            }
            if case.file != "stdlib/local-examples.toml" || !case.rules.is_empty() {
                return Err(format!("{id}: invalid local example file or rules").into());
            }
        }
        let mut result = IndexMap::new();
        let mut parsed = BTreeMap::new();
        for key in entries.values().flat_map(|entry| &entry.examples) {
            if result.contains_key(key) {
                continue;
            }
            let (id, binding) = key
                .split_once('#')
                .map_or((key.as_str(), None), |(id, b)| (id, Some(b)));
            let case = self
                .cases
                .get(id)
                .or_else(|| local.get(id))
                .filter(|case| {
                    matches!(
                        case.stop.as_str(),
                        "static/accept" | "static/reject" | "dynamic/ok"
                    )
                })
                .ok_or_else(|| format!("{key}: unknown or unsupported example"))?;
            if let std::collections::btree_map::Entry::Vacant(slot) = parsed.entry(id) {
                slot.insert(bindings(&case.source).map_err(|e| format!("{id}: {e}"))?);
            }
            let mut example = Example {
                file: case.file.clone(),
                source: case.source.clone(),
                stop: case.stop.clone(),
                rules: case.rules.clone(),
                snippet: String::new(),
                ty: None,
                value: None,
                verified_by: self.credits.get(key).cloned().unwrap_or_default(),
            };
            if binding.is_some() || !case.bindings.is_empty() {
                let name = binding.unwrap_or_default();
                let mut matches = parsed[id].iter().filter(|decl| decl.node == name);
                let (Some(expected), Some(decl), None) =
                    (case.bindings.get(name), matches.next(), matches.next())
                else {
                    return Err(format!("{key}: expected #binding in both case and source").into());
                };
                example.snippet = case.source[decl.span.start..decl.span.end].to_owned();
                example.ty.clone_from(&expected.ty);
                example.value.clone_from(&expected.value);
            }
            result.insert(key.clone(), example);
        }
        Ok(result)
    }
}
