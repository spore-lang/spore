//! Consume one content-addressed target in memory. No member becomes a filesystem path.
use super::*;
use flate2::bufread::GzDecoder;
use std::io::{Read, Write};
use std::process::Command;

const MAX_BYTES: u64 = 32 << 20;

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct Archive {
    pub name: String,
    pub role: String,
    pub sha256: String,
    pub size: u64,
    pub sibling: bool,
    pub descriptor: serde_json::Value,
}

fn canonical(value: &impl Serialize) -> Result<String, String> {
    let mut value = serde_json::to_value(value).map_err(|e| e.to_string())?;
    value.sort_all_objects();
    Ok(value.to_string())
}

pub(in super::super) fn checksum(domain: &str, files: BTreeMap<String, String>) -> String {
    let mut hash = Sha256::new();
    hash.update(domain.as_bytes());
    hash.update([0]);
    for (path, data) in files {
        for s in [path, data] {
            hash.update((s.len() as u64).to_be_bytes());
            hash.update(s.as_bytes());
        }
    }
    hex(hash.finalize())
}

pub(in super::super) fn directory<'a>(
    kind: &str,
    data: &'a serde_json::Value,
) -> Result<&'a str, String> {
    let dir = match kind {
        "library" | "platform" => data["path"].as_str(),
        "tool" => data["entry"]
            .as_str()
            .and_then(|s| s.rsplit_once('/'))
            .map(|(p, _)| p),
        _ => None,
    }
    .ok_or("missing target path")?;
    if dir.split('/').any(|seg| {
        seg.is_empty()
            || !seg
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    }) {
        return Err("invalid target path".into());
    }
    Ok(dir)
}

pub(in super::super) fn logical(
    kind: &str,
    data: &serde_json::Value,
    modules: &[(String, String)],
    lock: Option<&str>,
) -> Result<String, String> {
    let dir = directory(kind, data)?;
    if modules.is_empty() {
        return Err("empty target".into());
    }
    let mut files = BTreeMap::new();
    for (name, text) in modules {
        if !super::super::manifest::module_name(name) {
            return Err("invalid target module".into());
        }
        files.insert(format!("{dir}/{name}.sp"), text.clone());
    }
    files.insert("target.json".into(), canonical(data)?);
    if kind == "tool" {
        let lock: serde_json::Value =
            toml::from_str(lock.ok_or("missing tool lock")?).map_err(|e| e.to_string())?;
        if lock["format"] != "0.2" || !lock["roots"]["tool"]["packages"].is_object() {
            return Err("invalid format 0.2 tool lock".into());
        }
        files.insert("tool.lock.json".into(), canonical(&lock["roots"]["tool"])?);
    }
    Ok(checksum(&format!("spore-{kind}-v0.2"), files))
}

fn download(relative: &str, size: u64) -> Result<Vec<u8>, String> {
    if let Some(root) = env::var_os("SPORE_REGISTRY") {
        let base = PathBuf::from(root);
        if !base.is_absolute() {
            return Err("expected absolute SPORE_REGISTRY".into());
        }
        let mut bytes = Vec::new();
        fs::File::open(base.join(relative))
            .and_then(|f| f.take(size + 1).read_to_end(&mut bytes))
            .map_err(|e| format!("cannot read {relative}: {e}"))?;
        return Ok(bytes);
    }
    let out = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--retry",
            "2",
            "--max-time",
            "60",
            "--max-filesize",
            &size.to_string(),
            &format!("https://registry.spore-lang.dev/{relative}"),
        ])
        .output()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "archive download failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(out.stdout)
}

impl Archive {
    pub(super) fn validate(&self, name: &str, tool: bool) -> Result<(), String> {
        validate_name(&self.name)?;
        directory(&self.role, &self.descriptor)?;
        super::super::manifest::targets::validate_descriptor(name, &self.role, &self.descriptor)?;
        if self.name != name
            || tool != (self.role == "tool")
            || (self.sibling && !tool)
            || self.size == 0
            || self.size > MAX_BYTES
            || self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("invalid archive identity, size or digest".into());
        }
        Ok(())
    }

    fn decode(
        &self,
        pin: &Release,
        root: PathBuf,
        bytes: &[u8],
        stem: &str,
    ) -> Result<Package, String> {
        if bytes.len() as u64 != self.size || hex(Sha256::digest(bytes)) != self.sha256 {
            return Err("archive SHA-256 or length mismatch".into());
        }
        let mut stream = GzDecoder::new(bytes).take(MAX_BYTES + 1);
        let mut files = BTreeMap::new();
        let mut tar = tar::Archive::new(&mut stream);
        for entry in tar.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            if !entry.header().entry_type().is_file()
                || entry.size() > MAX_BYTES
                || files.len() >= 4096
            {
                return Err("unexpected archive member".into());
            }
            let path = entry.path_bytes();
            let path = std::str::from_utf8(&path)
                .map_err(|e| e.to_string())?
                .strip_prefix(&format!("{stem}/"))
                .ok_or("unexpected archive prefix")?
                .to_owned();
            let mut text = String::new();
            entry.read_to_string(&mut text).map_err(|e| e.to_string())?;
            if files.insert(path, text).is_some() {
                return Err("duplicate archive member".into());
            }
        }
        let mut end = Vec::new();
        stream.read_to_end(&mut end).map_err(|e| e.to_string())?;
        if stream.limit() == 0
            || end.iter().any(|&b| b != 0)
            || !stream.into_inner().into_inner().is_empty()
        {
            return Err("oversize or trailing archive data".into());
        }
        let manifest = files
            .remove("spore.toml")
            .ok_or("missing projected manifest")?;
        let doc: serde_json::Value = toml::from_str(&manifest).map_err(|e| e.to_string())?;
        if doc
            != serde_json::json!({"package":{"name":self.name,"version":pin.version},(self.role.clone()):self.descriptor})
        {
            return Err("archive manifest disagrees with index".into());
        }
        let lock = if self.role == "tool" {
            Some(files.remove("spore.lock").ok_or("missing tool lock")?)
        } else {
            None
        };
        let prefix = format!("{}/", directory(&self.role, &self.descriptor)?);
        let mut sources = Vec::new();
        for (path, text) in files {
            let module = path
                .strip_prefix(&prefix)
                .and_then(|name| name.strip_suffix(".sp"))
                .ok_or("unexpected target member")?;
            sources.push((module.to_owned(), text));
        }
        if logical(&self.role, &self.descriptor, &sources, lock.as_deref())? != pin.sha256 {
            return Err("target logical SHA-256 mismatch".into());
        }
        Ok(Package {
            root,
            manifest,
            lock,
            sources,
        })
    }

    pub(super) fn load(
        &self,
        pin: &Release,
        fetch: bool,
        restore: &str,
    ) -> Result<Package, String> {
        pin.validate(&self.name, self.role == "tool")?;
        let stem = format!("{}-{}-{}", self.name, pin.version, self.role);
        let root = git::home()?.join("registry/archives").join(&self.sha256);
        let path = root.join("target.tar.gz");
        let decode = |bytes: &[u8]| self.decode(pin, root.clone(), bytes, &stem);
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.is_file()
            && meta.len() == self.size
            && let Ok(bytes) = fs::read(&path)
            && let Ok(package) = decode(&bytes)
        {
            return Ok(package);
        }
        if !fetch {
            return Err(format!("missing or corrupt {stem}; run `{restore}`"));
        }
        let bytes = download(
            &format!("v0.2/archives/{}/{stem}.tar.gz", self.sha256),
            self.size,
        )?;
        let pkg = decode(&bytes)?;
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes).map_err(|e| e.to_string())?;
        tmp.persist(&path).map_err(|e| e.to_string())?;
        Ok(pkg)
    }
}

impl Release {
    pub(in super::super) fn supports(&self, role: &str) -> bool {
        self.archive.as_ref().is_none_or(|a| a.role == role)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: String,
    git: String,
    rev: String,
    version: Version,
    sha256: String,
    #[serde(default)]
    yanked: bool,
    targets: BTreeMap<String, serde_json::Value>,
}

pub(super) fn insert(
    catalog: &mut Catalog,
    name: &str,
    file: &str,
    source: &str,
) -> Result<(), String> {
    let rec: Record = toml::from_str(source).map_err(|e| e.to_string())?;
    if rec.format != "0.2"
        || file != format!("{}.toml", rec.version)
        || rec.targets.is_empty()
        || rec.sha256.len() != 64
        || !rec
            .sha256
            .bytes()
            .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
    {
        return Err("invalid release record".into());
    }
    let sibling = rec.targets.contains_key("library");
    for (role, mut descriptor) in rec.targets {
        let map = descriptor
            .as_object_mut()
            .ok_or("expected a target table")?;
        let sha256 = map
            .remove("sha256")
            .and_then(|v| v.as_str().map(String::from))
            .ok_or("missing target digest")?;
        let digest = map
            .remove("archive-sha256")
            .and_then(|v| v.as_str().map(String::from))
            .ok_or("missing archive digest")?;
        let size = map
            .remove("archive-size")
            .and_then(|v| v.as_u64())
            .ok_or("missing archive size")?;
        let dependencies = map
            .get("dependencies")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let tool = role == "tool";
        let archive = Archive {
            name: name.into(),
            role,
            sha256: digest,
            size,
            sibling: tool && sibling,
            descriptor,
        };
        let pin = Release {
            git: rec.git.clone(),
            rev: rec.rev.clone(),
            version: rec.version.clone(),
            sha256,
            directory: None,
            archive: Some(archive),
            dependencies,
            yanked: rec.yanked,
        };
        pin.validate(name, tool)?;
        let index = if tool {
            &mut catalog.tools
        } else {
            &mut catalog.packages
        };
        index.entry(name.into()).or_default().push(pin);
    }
    catalog.aggregates.insert(
        (name.into(), rec.version.clone()),
        Release {
            archive: None,
            version: rec.version,
            git: rec.git,
            rev: rec.rev,
            sha256: rec.sha256,
            directory: None,
            dependencies: BTreeMap::new(),
            yanked: rec.yanked,
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};

    // Logical digest produced independently by spore-registry's v0.2 publisher.
    const LIB: &str = "50d1260a9f18e42c83dbff130415b1b9f986e1f572c6eee0345e60859c6d09b1";
    const MANIFEST: &str = "[package]\nname = \"greeting\"\nversion = \"1.0.0\"\n[library]\npath = \"src\"\nexposes = [\"greeting\"]\n";
    const SOURCE: &str = "pub fn exit_code(ok: Bool) -> Int {\n    if ok { 0 } else { 1 }\n}\n";
    const STEM: &str = "greeting-1.0.0-library";

    fn tarball(files: &[(&str, &str)]) -> Vec<u8> {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
        for &(name, text) in files {
            let mut header = tar::Header::new_ustar();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, format!("{STEM}/{name}"), text.as_bytes())
                .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }
    fn record(bytes: &[u8]) -> Release {
        let mut catalog = Catalog::default();
        let text = format!(
            r#"format="0.2"
version='1.0.0'
git='https://github.com/example/greeting'
rev='a5c0016710a6c9d81ffd0e9f735b492f6f252b89'
sha256='308cf36e0703b53558ee3316688751544fa04627eb138c5b54d96a0966dfc861'
[targets.library]
path='src'
exposes=['greeting']
sha256='{LIB}'
archive-sha256='{}'
archive-size={}"#,
            hex(Sha256::digest(bytes)),
            bytes.len()
        );
        insert(&mut catalog, "greeting", "1.0.0.toml", &text).unwrap();
        catalog.packages["greeting"][0].clone()
    }
    #[test]
    fn compressed_bytes_and_logical_contents_are_independently_verified() {
        let manifest = ("spore.toml", MANIFEST);
        let source = ("src/greeting.sp", SOURCE);
        let mut bytes = tarball(&[manifest, source]);
        let pin = record(&bytes);
        let archive = pin.archive.as_ref().unwrap();
        let pkg = archive.decode(&pin, PathBuf::new(), &bytes, STEM).unwrap();
        assert_eq!(pkg.sources, [("greeting".to_owned(), SOURCE.to_owned())]);
        assert!(pkg.lock.is_none());
        bytes[0] ^= 1;
        assert!(archive.decode(&pin, PathBuf::new(), &bytes, STEM).is_err());
        for invalid in [
            vec![manifest, ("src/greeting.sp", "different")],
            vec![manifest, source, source],
            vec![manifest, source, ("spore.lock", "format=\"0.2\"")],
            vec![manifest, source, ("src/private/other.sp", "")],
            vec![("spore.toml", "[package]\nname='other'"), source],
        ] {
            let bytes = tarball(&invalid);
            let pin = record(&bytes);
            assert!(
                pin.archive
                    .as_ref()
                    .unwrap()
                    .decode(&pin, PathBuf::new(), &bytes, STEM)
                    .is_err()
            );
        }
    }
}
