//! Manage standalone Spore installations (`spore self info|update|uninstall`).
//!
//! Standalone installs are identified by `.spore-receipt.json` beside the
//! installed binaries. Package-manager and source-checkout installs have no
//! receipt and are never overwritten in place.

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
use tar::Archive;

pub const RECEIPT_FILE: &str = ".spore-receipt.json";
pub const MANAGED_BINARIES: [&str; 7] =
    ["spore", "sp", "sporec", "spc", "sporex", "spx", "spore-lsp"];

const DEFAULT_REPO: &str = "spore-lang/spore";
const DEFAULT_VERSION_URL: &str = "https://spore-lang.dev/install.sh";
const CACHE_SUBDIRS: [&str; 2] = ["spore-check-v1", "spore-native-v1"];
const MAX_MANIFEST_BYTES: u64 = 1 << 20;
const MAX_ARCHIVE_BYTES: u64 = 128 << 20;
const MAX_BINARY_BYTES: u64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallSource {
    Standalone,
    Python,
    Homebrew,
    Mise,
    Cargo,
    Unmanaged,
}

impl InstallSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::Python => "python",
            Self::Homebrew => "homebrew",
            Self::Mise => "mise",
            Self::Cargo => "cargo",
            Self::Unmanaged => "unmanaged",
        }
    }

    pub fn upgrade_hint(self) -> &'static str {
        match self {
            Self::Standalone => "spore self update",
            Self::Python => "uv tool upgrade spore-lang (or pip install --upgrade spore-lang)",
            Self::Homebrew => "brew upgrade spore",
            Self::Mise => "mise upgrade spore",
            Self::Cargo => "rebuild from the Spore source checkout",
            Self::Unmanaged => "reinstall with: curl -fsSL https://spore-lang.dev/install.sh | sh",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub schema_version: u32,
    pub installer: String,
    pub version: String,
    pub target: String,
    pub repository: String,
    pub binaries: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfInfo {
    pub version: String,
    pub target: Option<String>,
    pub executable: String,
    pub install_dir: String,
    pub source: InstallSource,
    pub managed: bool,
    pub upgrade_hint: String,
    pub binaries: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReport {
    pub status: &'static str,
    pub current_version: String,
    pub target_version: String,
    pub update_available: bool,
    pub source: InstallSource,
    pub managed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub binaries: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallReport {
    pub status: &'static str,
    pub version: String,
    pub install_dir: String,
    pub removed_binaries: Vec<String>,
    pub removed_receipt: bool,
    pub purged_caches: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseManifest {
    schema_version: u32,
    version: String,
    tag: String,
    repository: String,
    native: Vec<NativeAsset>,
}

#[derive(Debug, Deserialize)]
struct NativeAsset {
    target: String,
    asset: String,
    sha256: String,
    size: u64,
}

pub fn host_target() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("aarch64-apple-darwin")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("x86_64-unknown-linux-musl")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("aarch64-unknown-linux-musl")
    } else {
        None
    }
}

pub fn normalize_version(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let parsed =
        semver::Version::parse(stripped).map_err(|_| format!("invalid Spore version: {raw}"))?;
    if !parsed.build.is_empty() {
        return Err(format!("invalid Spore version: {raw}"));
    }
    Ok(parsed.to_string())
}

fn validate_repo(repo: &str) -> Result<(), String> {
    let valid = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    if repo
        .split_once('/')
        .is_some_and(|(owner, name)| valid(owner) && valid(name))
    {
        Ok(())
    } else {
        Err(format!("invalid repository name in receipt: {repo}"))
    }
}

fn validate_receipt(receipt: &Receipt) -> Result<(), String> {
    if receipt.schema_version != 1 {
        return Err(format!(
            "unsupported receipt schemaVersion {}",
            receipt.schema_version
        ));
    }
    if receipt.installer != "standalone" {
        return Err(format!(
            "unsupported receipt installer {:?}",
            receipt.installer
        ));
    }
    normalize_version(&receipt.version)?;
    validate_repo(&receipt.repository)?;
    if receipt.target.is_empty()
        || !receipt
            .target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(format!("invalid target in receipt: {}", receipt.target));
    }
    let mut seen = BTreeSet::new();
    for name in &receipt.binaries {
        if !MANAGED_BINARIES.contains(&name.as_str()) {
            return Err(format!("unexpected binary {name:?} in standalone receipt"));
        }
        if !seen.insert(name.as_str()) {
            return Err(format!("duplicate binary {name:?} in standalone receipt"));
        }
    }
    if !seen.contains("spore") {
        return Err("standalone receipt must list the 'spore' binary".into());
    }
    Ok(())
}

fn current_installation() -> Result<(PathBuf, PathBuf), String> {
    let exe = env::current_exe()
        .map_err(|e| format!("cannot locate current executable: {e}"))?
        .canonicalize()
        .map_err(|e| format!("cannot resolve current executable: {e}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| format!("executable has no parent directory: {}", exe.display()))?
        .to_path_buf();
    Ok((exe, dir))
}

fn read_receipt(install_dir: &Path) -> Result<Option<(PathBuf, Receipt)>, String> {
    let path = install_dir.join(RECEIPT_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let receipt: Receipt =
        serde_json::from_str(&text).map_err(|err| format!("invalid {}: {err}", path.display()))?;
    validate_receipt(&receipt)?;
    Ok(Some((path, receipt)))
}

fn infer_unmanaged_source(exe: &Path, install_dir: &Path) -> InstallSource {
    let raw = exe.to_string_lossy();
    if install_dir
        .parent()
        .is_some_and(|parent| parent.join("pyvenv.cfg").is_file())
        || raw.contains("/uv/tools/")
        || raw.contains("site-packages")
    {
        return InstallSource::Python;
    }
    if raw.contains("/Cellar/") || raw.contains("/homebrew/") || raw.contains("/linuxbrew/") {
        return InstallSource::Homebrew;
    }
    if raw.contains("/mise/installs/") {
        return InstallSource::Mise;
    }
    let dir_name = install_dir.file_name().and_then(|n| n.to_str());
    let parent_name = install_dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());
    let grand_name = install_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());
    if (matches!(dir_name, Some("debug" | "release"))
        && (parent_name == Some("target")
            || grand_name == Some("target")
            || install_dir.join(".cargo-lock").is_file()))
        || raw.contains("/.cargo/bin/")
    {
        return InstallSource::Cargo;
    }
    InstallSource::Unmanaged
}

fn resolved_home() -> Option<PathBuf> {
    env::var_os("SPORE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|h| h.join(".spore")))
        .filter(|p| p.is_absolute())
}

fn resolved_cache_dir() -> Option<PathBuf> {
    #[derive(Default, Deserialize)]
    struct UserCacheConfig {
        #[serde(default)]
        cache: CacheSection,
    }

    #[derive(Default, Deserialize)]
    struct CacheSection {
        dir: Option<PathBuf>,
    }

    let home = env::home_dir().filter(|p| p.is_absolute());
    if let Some(dir) = env::var_os("SPORE_CACHE_DIR").map(PathBuf::from) {
        return dir.is_absolute().then_some(dir);
    }
    if let Some(home) = &home {
        let cfg = home.join(".config/spore/config.toml");
        if let Ok(text) = fs::read_to_string(&cfg)
            && let Ok(parsed) = toml::from_str::<UserCacheConfig>(&text)
            && let Some(dir) = parsed.cache.dir
        {
            return dir.is_absolute().then_some(dir);
        }
    }
    home.map(|h| h.join(".cache/spore"))
}

fn present_binaries(install_dir: &Path) -> Vec<String> {
    MANAGED_BINARIES
        .iter()
        .filter(|name| {
            install_dir
                .join(format!("{name}{}", env::consts::EXE_SUFFIX))
                .is_file()
        })
        .map(|name| (*name).to_owned())
        .collect()
}

pub fn info(current_version: &str) -> Result<SelfInfo, String> {
    let (exe, install_dir) = current_installation()?;
    let (source, receipt_path, binaries) = match read_receipt(&install_dir)? {
        Some((path, receipt)) => (
            InstallSource::Standalone,
            Some(path.display().to_string()),
            receipt.binaries,
        ),
        None => (
            infer_unmanaged_source(&exe, &install_dir),
            None,
            present_binaries(&install_dir),
        ),
    };
    Ok(SelfInfo {
        version: current_version.to_owned(),
        target: host_target().map(str::to_owned),
        executable: exe.display().to_string(),
        install_dir: install_dir.display().to_string(),
        source,
        managed: source == InstallSource::Standalone,
        upgrade_hint: source.upgrade_hint().to_owned(),
        binaries,
        receipt: receipt_path,
        home: resolved_home().map(|p| p.display().to_string()),
        cache_dir: resolved_cache_dir().map(|p| p.display().to_string()),
    })
}

fn read_local_file(dir: &Path, filename: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    if !dir.is_absolute() {
        return Err(format!(
            "expected an absolute file:// directory: {}",
            dir.display()
        ));
    }
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename == "."
        || filename == ".."
    {
        return Err(format!("invalid release artifact filename: {filename}"));
    }
    let path = dir.join(filename);
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|f| f.take(max_bytes + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!(
            "{} exceeds maximum allowed size ({max_bytes} bytes)",
            path.display()
        ));
    }
    Ok(bytes)
}

fn curl_download(url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err(format!("refusing non-HTTPS release URL: {url}"));
    }
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--retry",
            "2",
            "--max-time",
            "120",
            "--max-filesize",
            &max_bytes.to_string(),
            url,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    let stdout = child.stdout.take().ok_or("missing curl stdout pipe")?;
    let stderr = child.stderr.take().ok_or("missing curl stderr pipe")?;
    let err_handle = std::thread::spawn(move || {
        let mut err_buf = Vec::new();
        let mut limited = stderr.take(64 * 1024);
        let _ = limited.read_to_end(&mut err_buf);
        let _ = io::copy(&mut limited.into_inner(), &mut io::sink());
        err_buf
    });
    let mut buf = Vec::new();
    stdout
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("cannot read download stream from {url}: {e}"))?;
    if buf.len() as u64 > max_bytes {
        let _ = child.kill();
        let _ = child.wait();
        let _ = err_handle.join();
        return Err(format!(
            "downloaded file from {url} exceeds maximum allowed size ({max_bytes} bytes)"
        ));
    }
    let status = child
        .wait()
        .map_err(|e| format!("cannot wait on curl: {e}"))?;
    let stderr_bytes = err_handle.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes);
        return Err(format!("download failed for {url}: {}", stderr.trim()));
    }
    Ok(buf)
}

fn parse_version_header(headers: &str) -> Option<String> {
    let mut current = None;
    for line in headers.lines() {
        if line
            .trim_start()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("HTTP/"))
        {
            current = None;
        } else if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("x-spore-version")
        {
            current = Some(value.trim().to_owned());
        }
    }
    current
}

fn discover_latest_version(base_override: Option<&str>) -> Result<String, String> {
    if let Some(base) = base_override
        && let Some(dir) = base.strip_prefix("file://")
    {
        let raw = read_local_file(Path::new(dir), "release-manifest.json", MAX_MANIFEST_BYTES)?;
        let manifest: ReleaseManifest = serde_json::from_slice(&raw)
            .map_err(|e| format!("invalid release-manifest.json: {e}"))?;
        return normalize_version(&manifest.version);
    }
    let url = env::var("SPORE_SELF_UPDATE_VERSION_URL")
        .unwrap_or_else(|_| DEFAULT_VERSION_URL.to_owned());
    if let Some(path) = url.strip_prefix("file://") {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("cannot read version file {path}: {e}"))?;
        return normalize_version(&text);
    }
    if !url.starts_with("https://") {
        return Err(format!("refusing non-HTTPS version check URL: {url}"));
    }
    let output = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--head",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "30",
            &url,
        ])
        .output()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "cannot check latest Spore version from {url}: {}",
            stderr.trim()
        ));
    }
    let headers = String::from_utf8_lossy(&output.stdout);
    let raw = parse_version_header(&headers)
        .ok_or_else(|| format!("missing X-Spore-Version header from {url}"))?;
    normalize_version(&raw)
}

fn fetch_release_artifact(
    base_override: Option<&str>,
    repo: &str,
    tag: &str,
    filename: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    if let Some(base) = base_override {
        if let Some(dir) = base.strip_prefix("file://") {
            return read_local_file(Path::new(dir), filename, max_bytes);
        }
        let trimmed = base.trim_end_matches('/');
        return curl_download(&format!("{trimmed}/{filename}"), max_bytes);
    }
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{filename}");
    curl_download(&url, max_bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn valid_sha256(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn unpack_binaries(
    archive_bytes: &[u8],
    version: &str,
    target: &str,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let prefix = format!("spore-{version}-{target}/bin/");
    let decoder = GzDecoder::new(Cursor::new(archive_bytes));
    let mut archive = Archive::new(decoder);
    let mut extracted = BTreeMap::new();
    let entries = archive
        .entries()
        .map_err(|e| format!("cannot read release archive: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("corrupt release archive entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("invalid path in release archive: {e}"))?
            .to_string_lossy()
            .into_owned();
        let Some(name) = path.strip_prefix(&prefix) else {
            continue;
        };
        if name.is_empty() && entry.header().entry_type().is_dir() {
            continue;
        }
        if !MANAGED_BINARIES.contains(&name) {
            return Err(format!("unexpected binary in release archive: {path}"));
        }
        if !entry.header().entry_type().is_file() {
            return Err(format!("expected regular file for archive member: {path}"));
        }
        if extracted.contains_key(name) {
            return Err(format!("duplicate binary in release archive: {path}"));
        }
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(MAX_BINARY_BYTES + 1)
            .read_to_end(&mut data)
            .map_err(|e| format!("cannot read {path} from release archive: {e}"))?;
        if data.is_empty() || data.len() as u64 > MAX_BINARY_BYTES {
            return Err(format!("invalid binary size for {path}"));
        }
        extracted.insert(name.to_owned(), data);
    }
    for required in MANAGED_BINARIES {
        if !extracted.contains_key(required) {
            return Err(format!(
                "release archive missing required binary {prefix}{required}"
            ));
        }
    }
    Ok(extracted)
}

fn write_mode(file: &fs::File, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|e| format!("cannot set file permissions: {e}"))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (file, mode);
    }
    Ok(())
}

fn backup_existing(install_dir: &Path, dest: &Path) -> Result<Option<tempfile::TempPath>, String> {
    let meta = match fs::symlink_metadata(dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot inspect {}: {e}", dest.display())),
        Ok(meta) => meta,
    };
    if !meta.is_file() {
        return Ok(None);
    }
    let mut src = fs::File::open(dest)
        .map_err(|e| format!("cannot read {} for backup: {e}", dest.display()))?;
    let mut bak = tempfile::NamedTempFile::new_in(install_dir)
        .map_err(|e| format!("cannot allocate backup in {}: {e}", install_dir.display()))?;
    io::copy(&mut src, &mut bak)
        .and_then(|_| bak.as_file().flush())
        .map_err(|e| format!("cannot copy {} to backup: {e}", dest.display()))?;
    fs::set_permissions(bak.path(), meta.permissions())
        .map_err(|e| format!("cannot set backup permissions for {}: {e}", dest.display()))?;
    Ok(Some(bak.into_temp_path()))
}

fn rollback_install(replaced: Vec<(PathBuf, Option<tempfile::TempPath>)>) {
    for (dest, backup) in replaced.into_iter().rev() {
        match backup {
            Some(bak) => {
                let _ = bak.persist(&dest);
            }
            None => {
                let _ = fs::remove_file(&dest);
            }
        }
    }
}

fn stage_and_install(
    install_dir: &Path,
    binaries: &BTreeMap<String, Vec<u8>>,
    receipt: &Receipt,
) -> Result<(), String> {
    // Stage every binary and the receipt in the target directory first so
    // permission or disk errors leave the existing installation untouched.
    let mut staged = Vec::with_capacity(MANAGED_BINARIES.len() + 1);
    for name in MANAGED_BINARIES {
        let bytes = binaries
            .get(name)
            .ok_or_else(|| format!("missing binary {name}"))?;
        let mut tmp = tempfile::NamedTempFile::new_in(install_dir)
            .map_err(|e| format!("cannot write to {}: {e}", install_dir.display()))?;
        tmp.write_all(bytes)
            .and_then(|()| tmp.flush())
            .map_err(|e| format!("cannot stage {name}: {e}"))?;
        write_mode(tmp.as_file(), 0o755)?;
        let dest = install_dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
        staged.push((dest, tmp));
    }

    let receipt_bytes = serde_json::to_string_pretty(receipt)
        .map_err(|e| format!("cannot serialize receipt: {e}"))?
        + "\n";
    let mut staged_receipt = tempfile::NamedTempFile::new_in(install_dir)
        .map_err(|e| format!("cannot stage receipt in {}: {e}", install_dir.display()))?;
    staged_receipt
        .write_all(receipt_bytes.as_bytes())
        .and_then(|()| staged_receipt.flush())
        .map_err(|e| format!("cannot stage receipt: {e}"))?;
    write_mode(staged_receipt.as_file(), 0o644)?;
    staged.push((install_dir.join(RECEIPT_FILE), staged_receipt));

    let mut replaced = Vec::with_capacity(staged.len());
    for (dest, tmp) in staged {
        let backup = match backup_existing(install_dir, &dest) {
            Ok(b) => b,
            Err(err) => {
                rollback_install(replaced);
                return Err(err);
            }
        };
        if let Err(err) = tmp.persist(&dest) {
            rollback_install(replaced);
            return Err(format!("cannot replace {}: {}", dest.display(), err.error));
        }
        replaced.push((dest, backup));
    }
    Ok(())
}

fn should_update(current: &semver::Version, target: &semver::Version, explicit: bool) -> bool {
    if explicit {
        target != current
    } else {
        target > current
    }
}

pub fn update(
    current_version: &str,
    requested_version: Option<&str>,
    check_only: bool,
) -> Result<UpdateReport, String> {
    let (exe, install_dir) = current_installation()?;
    let receipt_opt = read_receipt(&install_dir)?;
    let (source, existing_receipt) = match receipt_opt {
        Some((_, receipt)) => (InstallSource::Standalone, Some(receipt)),
        None => (infer_unmanaged_source(&exe, &install_dir), None),
    };
    let managed = source == InstallSource::Standalone;

    if !check_only && !managed {
        return Err(format!(
            "cannot self-update a {} installation ({}); {}",
            source.as_str(),
            exe.display(),
            source.upgrade_hint()
        ));
    }

    let base_override = env::var("SPORE_SELF_UPDATE_BASE_URL").ok();
    let target_version = match requested_version {
        Some(raw) => normalize_version(raw)?,
        None => discover_latest_version(base_override.as_deref())?,
    };
    let current_norm = normalize_version(current_version)?;
    let current_semver = semver::Version::parse(&current_norm)
        .map_err(|e| format!("invalid current version {current_norm}: {e}"))?;
    let target_semver = semver::Version::parse(&target_version)
        .map_err(|e| format!("invalid target version {target_version}: {e}"))?;
    let update_available =
        should_update(&current_semver, &target_semver, requested_version.is_some());

    if check_only {
        return Ok(UpdateReport {
            status: if update_available {
                "update_available"
            } else {
                "up_to_date"
            },
            current_version: current_norm,
            target_version,
            update_available,
            source,
            managed,
            install_dir: Some(install_dir.display().to_string()),
            target: host_target().map(str::to_owned),
            sha256: None,
            binaries: Vec::new(),
            hint: (!managed).then(|| source.upgrade_hint().to_owned()),
        });
    }

    if !update_available {
        return Ok(UpdateReport {
            status: "up_to_date",
            current_version: current_norm,
            target_version,
            update_available: false,
            source,
            managed: true,
            install_dir: Some(install_dir.display().to_string()),
            target: host_target().map(str::to_owned),
            sha256: None,
            binaries: Vec::new(),
            hint: None,
        });
    }

    let target = host_target()
        .ok_or_else(|| "unsupported platform for standalone Spore releases".to_owned())?;
    let repo = existing_receipt
        .as_ref()
        .map(|r| r.repository.as_str())
        .unwrap_or(DEFAULT_REPO);
    validate_repo(repo)?;
    let tag = format!("v{target_version}");

    let manifest_bytes = fetch_release_artifact(
        base_override.as_deref(),
        repo,
        &tag,
        "release-manifest.json",
        MAX_MANIFEST_BYTES,
    )?;
    let manifest: ReleaseManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("invalid release-manifest.json for {tag}: {e}"))?;
    if manifest.schema_version != 1 {
        return Err(format!(
            "unsupported release-manifest schemaVersion {}",
            manifest.schema_version
        ));
    }
    if manifest.version != target_version || manifest.tag != tag {
        return Err(format!(
            "release manifest version mismatch: got {} ({}), expected {} ({})",
            manifest.version, manifest.tag, target_version, tag
        ));
    }
    if manifest.repository != repo {
        return Err(format!(
            "release manifest repository mismatch: got {}, expected {}",
            manifest.repository, repo
        ));
    }

    let expected_asset = format!("spore-{target_version}-{target}.tar.gz");
    let asset = manifest
        .native
        .iter()
        .find(|entry| entry.target == target)
        .ok_or_else(|| format!("release {tag} has no native archive for {target}"))?;
    if asset.asset != expected_asset {
        return Err(format!(
            "unexpected archive name {} in manifest (expected {expected_asset})",
            asset.asset
        ));
    }
    if !valid_sha256(&asset.sha256) {
        return Err(format!(
            "invalid SHA-256 digest in manifest for {}",
            asset.asset
        ));
    }
    if asset.size == 0 || asset.size > MAX_ARCHIVE_BYTES {
        return Err(format!(
            "archive {} size {} exceeds bounds",
            asset.asset, asset.size
        ));
    }

    let archive_bytes = fetch_release_artifact(
        base_override.as_deref(),
        repo,
        &tag,
        &asset.asset,
        asset.size,
    )?;
    if archive_bytes.len() as u64 != asset.size {
        return Err(format!(
            "size mismatch for {}: got {} bytes, expected {}",
            asset.asset,
            archive_bytes.len(),
            asset.size
        ));
    }
    let actual_sha = sha256_hex(&archive_bytes);
    if actual_sha != asset.sha256 {
        return Err(format!(
            "SHA-256 mismatch for {}: expected {}, got {}",
            asset.asset, asset.sha256, actual_sha
        ));
    }

    let extracted = unpack_binaries(&archive_bytes, &target_version, target)?;
    let new_receipt = Receipt {
        schema_version: 1,
        installer: "standalone".to_owned(),
        version: target_version.clone(),
        target: target.to_owned(),
        repository: repo.to_owned(),
        binaries: MANAGED_BINARIES.iter().map(|s| (*s).to_owned()).collect(),
    };
    stage_and_install(&install_dir, &extracted, &new_receipt)?;

    Ok(UpdateReport {
        status: "updated",
        current_version: current_norm,
        target_version,
        update_available: true,
        source: InstallSource::Standalone,
        managed: true,
        install_dir: Some(install_dir.display().to_string()),
        target: Some(target.to_owned()),
        sha256: Some(actual_sha),
        binaries: new_receipt.binaries,
        hint: None,
    })
}

pub fn uninstall(current_version: &str, purge_cache: bool) -> Result<UninstallReport, String> {
    let (exe, install_dir) = current_installation()?;
    let Some((receipt_path, receipt)) = read_receipt(&install_dir)? else {
        let source = infer_unmanaged_source(&exe, &install_dir);
        return Err(format!(
            "cannot self-uninstall a {} installation ({}); no {} found in {}",
            source.as_str(),
            exe.display(),
            RECEIPT_FILE,
            install_dir.display()
        ));
    };

    let mut removed_binaries = Vec::new();
    for name in &receipt.binaries {
        let path = install_dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
        match fs::remove_file(&path) {
            Ok(()) => removed_binaries.push(name.clone()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => (),
            Err(err) => return Err(format!("cannot remove {}: {err}", path.display())),
        }
    }
    let removed_receipt = match fs::remove_file(&receipt_path) {
        Ok(()) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(format!("cannot remove {}: {err}", receipt_path.display())),
    };

    let mut purged_caches = Vec::new();
    if purge_cache && let Some(cache_root) = resolved_cache_dir() {
        let home_dir = env::home_dir();
        if Some(&cache_root) == home_dir.as_ref() || cache_root.parent().is_none() {
            return Err(format!(
                "refusing to purge unsafe cache root: {}",
                cache_root.display()
            ));
        }
        match fs::symlink_metadata(&cache_root) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => (),
            Err(err) => {
                return Err(format!(
                    "cannot inspect cache root {}: {err}",
                    cache_root.display()
                ));
            }
            Ok(root_meta) => {
                if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
                    return Err(format!(
                        "refusing to purge non-directory or symlink cache root: {}",
                        cache_root.display()
                    ));
                }
                for sub in CACHE_SUBDIRS {
                    let dir = cache_root.join(sub);
                    let meta = match fs::symlink_metadata(&dir) {
                        Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                        Err(err) => {
                            return Err(format!("cannot inspect cache {}: {err}", dir.display()));
                        }
                        Ok(meta) => meta,
                    };
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(format!(
                            "refusing to purge non-directory or symlink cache path: {}",
                            dir.display()
                        ));
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        if (meta.mode() & 0o022) != 0 {
                            return Err(format!(
                                "refusing to purge group- or world-writable cache {}",
                                dir.display()
                            ));
                        }
                        if let Some(home_meta) =
                            home_dir.as_ref().and_then(|h| fs::symlink_metadata(h).ok())
                            && meta.uid() != home_meta.uid()
                        {
                            return Err(format!(
                                "refusing to purge cache not owned by current home owner: {}",
                                dir.display()
                            ));
                        }
                    }
                    fs::remove_dir_all(&dir)
                        .map_err(|e| format!("cannot remove cache {}: {e}", dir.display()))?;
                    purged_caches.push(dir.display().to_string());
                }
            }
        }
    }

    Ok(UninstallReport {
        status: "uninstalled",
        version: current_version.to_owned(),
        install_dir: install_dir.display().to_string(),
        removed_binaries,
        removed_receipt,
        purged_caches,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_version_header_handles_case_crlf_and_redirects() {
        let headers = "HTTP/2 200\r\nCache-Control: public\r\nX-Spore-Version: 0.0.1-alpha.6\r\n";
        assert_eq!(
            parse_version_header(headers).as_deref(),
            Some("0.0.1-alpha.6")
        );
        let redirect_chain = "HTTP/1.1 302 Found\r\nX-Spore-Version: 0.0.1-alpha.5\r\n\r\nHTTP/2 200\r\nX-Spore-Version: 0.0.1-alpha.7\r\n";
        assert_eq!(
            parse_version_header(redirect_chain).as_deref(),
            Some("0.0.1-alpha.7")
        );
        let redirect_then_missing =
            "HTTP/1.1 302 Found\r\nX-Spore-Version: 0.0.1-alpha.5\r\n\r\nHTTP/2 200\r\n\r\n";
        assert_eq!(parse_version_header(redirect_then_missing), None);
        assert_eq!(parse_version_header("HTTP/2 200\r\n"), None);
    }

    #[test]
    fn should_update_prevents_silent_downgrade_unless_explicit() {
        let v1 = semver::Version::parse("0.0.1-alpha.6").unwrap();
        let v2 = semver::Version::parse("0.0.1-alpha.7").unwrap();
        assert!(should_update(&v1, &v2, false));
        assert!(!should_update(&v2, &v1, false));
        assert!(!should_update(&v2, &v2, false));
        assert!(should_update(&v2, &v1, true));
        assert!(!should_update(&v2, &v2, true));
    }

    #[test]
    fn stage_and_install_rolls_back_replaced_binaries_on_mid_loop_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut bins = BTreeMap::new();
        for name in MANAGED_BINARIES {
            let dest = dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
            if name == "spc" {
                // Force persist() to fail after `spore`, `sp`, and `sporec` have been replaced.
                fs::create_dir_all(&dest).unwrap();
            } else {
                fs::write(&dest, format!("old-{name}")).unwrap();
            }
            bins.insert(name.to_owned(), format!("new-{name}").into_bytes());
        }
        let receipt = Receipt {
            schema_version: 1,
            installer: "standalone".into(),
            version: "9.9.9".into(),
            target: "aarch64-apple-darwin".into(),
            repository: DEFAULT_REPO.into(),
            binaries: MANAGED_BINARIES.iter().map(|s| (*s).to_owned()).collect(),
        };
        let err = stage_and_install(dir, &bins, &receipt).unwrap_err();
        assert!(err.contains("cannot replace"), "{err}");
        for name in MANAGED_BINARIES {
            let dest = dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
            if name == "spc" {
                assert!(dest.is_dir());
            } else {
                assert_eq!(fs::read_to_string(&dest).unwrap(), format!("old-{name}"));
            }
        }
        assert!(!dir.join(RECEIPT_FILE).exists());
    }

    #[test]
    fn normalize_version_accepts_optional_v_and_rejects_build_or_traversal() {
        assert_eq!(
            normalize_version("v0.0.1-alpha.6").unwrap(),
            "0.0.1-alpha.6"
        );
        assert_eq!(normalize_version("1.2.3").unwrap(), "1.2.3");
        assert!(normalize_version("1.2.3+build.1").is_err());
        assert!(normalize_version("../1.2.3").is_err());
        assert!(normalize_version("").is_err());
    }

    #[test]
    fn validate_receipt_rejects_unlisted_or_duplicate_binaries() {
        let mut r = Receipt {
            schema_version: 1,
            installer: "standalone".into(),
            version: "0.0.1-alpha.6".into(),
            target: "aarch64-apple-darwin".into(),
            repository: DEFAULT_REPO.into(),
            binaries: MANAGED_BINARIES.iter().map(|s| (*s).to_owned()).collect(),
        };
        assert!(validate_receipt(&r).is_ok());
        r.binaries.push("git".into());
        assert!(validate_receipt(&r).is_err());
        r.binaries.pop();
        r.binaries.push("spore".into());
        assert!(validate_receipt(&r).is_err());
        r.binaries.retain(|b| b != "spore");
        assert!(validate_receipt(&r).is_err());
    }

    #[test]
    fn infer_unmanaged_source_recognizes_custom_cargo_target_dirs_and_cargo_bin() {
        let tmp = tempfile::tempdir().unwrap();
        let mbx_debug = tmp.path().join("cache/v1/debug");
        fs::create_dir_all(&mbx_debug).unwrap();
        fs::write(mbx_debug.join(".cargo-lock"), b"").unwrap();
        assert_eq!(
            infer_unmanaged_source(&mbx_debug.join("spore"), &mbx_debug),
            InstallSource::Cargo
        );

        let cargo_bin = Path::new("/Users/tester/.cargo/bin");
        assert_eq!(
            infer_unmanaged_source(&cargo_bin.join("spore"), cargo_bin),
            InstallSource::Cargo
        );

        let plain_bin = Path::new("/usr/local/bin");
        assert_eq!(
            infer_unmanaged_source(&plain_bin.join("spore"), plain_bin),
            InstallSource::Unmanaged
        );
    }
}
