//! Explicit, content-addressed text workers. A registry record cannot select
//! executable code. Only a caller-supplied digest authorizes a particular bundle.
use super::{Abi, Bindings, DataValue, Origin, Signature, git, registry};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::PermissionsExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    task::Poll,
    time::{Duration, Instant},
};

type R<T> = Result<T, String>;
const LIMIT: usize = 1 << 20;
const COMPRESSED: u64 = 64 << 20;
const EXPANDED: u64 = 256 << 20;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    package: String,
    version: String,
    archive: String,
    protocol: String,
    os: String,
    arch: String,
    read: String,
    write: String,
    executable: String,
    args: Vec<String>,
    runtime: String,
    libraries: Vec<String>,
}

pub struct Bundle {
    spec: Descriptor,
    bytes: Vec<u8>,
    hash: String,
}

fn digest(bytes: &[u8]) -> String {
    registry::hex(Sha256::digest(bytes))
}
fn valid(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
}
fn safe_path(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 1024
        && name.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        })
}

fn inspect(bytes: &[u8], output: Option<&Path>) -> R<Descriptor> {
    if bytes.len() as u64 > COMPRESSED {
        return Err("worker archive too large".into());
    }
    let mut gz = GzDecoder::new(bytes).take(EXPANDED + 1);
    let mut seen = BTreeSet::new();
    let mut executables = BTreeSet::new();
    let mut desc = None;
    let mut tar = tar::Archive::new(&mut gz);
    for item in tar.entries().map_err(|e| e.to_string())? {
        let mut item = item.map_err(|e| e.to_string())?;
        if !item.header().entry_type().is_file() || seen.len() >= 8192 || item.size() > EXPANDED {
            return Err("invalid worker archive member".into());
        }
        let name = String::from_utf8(item.path_bytes().to_vec()).map_err(|e| e.to_string())?;
        if !safe_path(&name) || !seen.insert(name.clone()) {
            return Err("unsafe or duplicate worker path".into());
        }
        let executable = item.header().mode().map_err(|e| e.to_string())? & 0o111 != 0;
        if executable {
            executables.insert(name.clone());
        }
        let mut data = Vec::new();
        item.read_to_end(&mut data).map_err(|e| e.to_string())?;
        if name == "worker.json" {
            if data.len() > 65536 {
                return Err("oversized worker descriptor".into());
            }
            desc = Some(serde_json::from_slice::<Descriptor>(&data).map_err(|e| e.to_string())?);
        }
        if let Some(root) = output {
            let path = root.join(&name);
            fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            let mut f = fs::File::create_new(path).map_err(|e| e.to_string())?;
            f.write_all(&data).map_err(|e| e.to_string())?;
            f.set_permissions(fs::Permissions::from_mode(if executable {
                0o700
            } else {
                0o600
            }))
            .map_err(|e| e.to_string())?;
        }
    }
    let mut end = Vec::new();
    gz.read_to_end(&mut end).map_err(|e| e.to_string())?;
    if gz.limit() == 0 || end.iter().any(|b| *b != 0) || !gz.into_inner().into_inner().is_empty() {
        return Err("invalid worker archive length".into());
    }
    let d = desc.ok_or("worker.json required")?;
    registry::validate_name(&d.package)?;
    if d.arch != std::env::consts::ARCH
        || d.os != std::env::consts::OS
        || !valid(&d.archive)
        || d.protocol.is_empty()
        || !d.protocol.bytes().all(|b| b.is_ascii_graphic())
        || !super::manifest::identifier(&d.read)
        || !super::manifest::identifier(&d.write)
        || d.read == d.write
        || !executables.contains(&d.executable)
        || !d.libraries.iter().all(|p| seen.contains(p))
        || d.runtime.is_empty()
        || semver::Version::parse(&d.version).is_err()
    {
        return Err("incompatible worker descriptor or missing executable or library".into());
    }
    Ok(d)
}

fn location(hash: &str) -> R<PathBuf> {
    if !valid(hash) {
        return Err("expected a lowercase SHA-256 digest".into());
    }
    Ok(git::home()?.join("hosts").join(format!("{hash}.tar.gz")))
}

pub fn install(source: &str, hash: &str) -> R<String> {
    let path = location(hash)?;
    let bytes = if source.starts_with("https://") {
        let output = Command::new("curl")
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
                "--max-time",
                "120",
                "--max-filesize",
                &COMPRESSED.to_string(),
                source,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err("cannot download trusted host".into());
        }
        output.stdout
    } else {
        read(Path::new(source))?
    };
    let bundle = Bundle::verified(bytes, hash)?;
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(&bundle.bytes).map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(bundle.description())
}

fn read(path: &Path) -> R<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(COMPRESSED + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read worker bundle: {e}"))?;
    Ok(bytes)
}

pub fn pack(dir: &Path, path: &Path) -> R<String> {
    fn collect(root: &Path, dir: &Path, files: &mut BTreeSet<PathBuf>, size: &mut u64) -> R<()> {
        for item in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let item = item.map_err(|e| e.to_string())?;
            let path = item.path();
            let name = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_str()
                .ok_or("invalid worker path")?;
            if !safe_path(name) || name.split('/').count() > 64 {
                return Err("unsafe worker path".into());
            }
            let ty = item.file_type().map_err(|e| e.to_string())?;
            if ty.is_dir() {
                collect(root, &path, files, size)?;
            } else if ty.is_file() {
                *size = size.saturating_add(item.metadata().map_err(|e| e.to_string())?.len());
                if files.len() >= 8192 || *size > EXPANDED {
                    return Err("worker inputs too large".into());
                }
                files.insert(path);
            } else {
                return Err("links and special files cannot enter a worker archive".into());
            }
        }
        Ok(())
    }
    let mut files = BTreeSet::new();
    if dir.is_symlink() {
        return Err("worker root must not be a symlink".into());
    }
    collect(dir, dir, &mut files, &mut 0)?;
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    tar.mode(tar::HeaderMode::Deterministic);
    tar.follow_symlinks(false);
    for file in files {
        let relative = file.strip_prefix(dir).map_err(|e| e.to_string())?;
        tar.append_path_with_name(&file, relative)
            .map_err(|e| e.to_string())?;
    }
    let bytes = tar
        .into_inner()
        .and_then(|gz| gz.finish())
        .map_err(|e| e.to_string())?;
    inspect(&bytes, None)?;
    let mut out = fs::File::create_new(path).map_err(|e| e.to_string())?;
    out.write_all(&bytes).map_err(|e| e.to_string())?;
    Ok(digest(&bytes))
}

impl Bundle {
    fn verified(bytes: Vec<u8>, hash: &str) -> R<Self> {
        if digest(&bytes) != hash {
            return Err("worker SHA-256 mismatch".into());
        }
        let spec = inspect(&bytes, None)?;
        Ok(Self {
            spec,
            bytes,
            hash: hash.to_owned(),
        })
    }
    pub(super) fn select(hash: &str, origin: &Origin, archive: Option<&str>) -> R<Self> {
        let bundle = Self::verified(read(&location(hash)?)?, hash)?;
        let d = &bundle.spec;
        if d.package != origin.package
            || d.version != origin.version
            || d.protocol != origin.target
            || Some(d.archive.as_str()) != archive
        {
            return Err("worker does not match the selected platform archive".into());
        }
        Ok(bundle)
    }
    pub fn description(&self) -> String {
        let d = &self.spec;
        format!(
            "{}@{} ({}) sha256:{}",
            d.package, d.version, d.runtime, self.hash
        )
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn bindings(&self) -> R<Bindings<Worker>> {
        bindings(&self.spec)
    }
}

pub struct Worker {
    child: Child,
    stream: UnixStream,
    _dir: tempfile::TempDir,
}
impl Worker {
    pub fn start(bytes: &[u8]) -> R<(Bindings<Worker>, Worker)> {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = temp.path();
        let entry = inspect(bytes, Some(dir))?;
        let table = bindings(&entry)?;
        let hello = format!(
            "pf-worker/1 {} {}:()->Str {}:Str->Bool",
            entry.protocol, entry.read, entry.write
        );
        let mut cmd = Command::new(dir.join(&entry.executable));
        cmd.args(&entry.args);
        let (stream, side) = UnixStream::pair().map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        cmd.env_clear()
            .current_dir(dir)
            .stdin(Stdio::from(OwnedFd::from(side)));
        let child = cmd.spawn().map_err(|e| format!("worker launch: {e}"))?;
        drop(cmd);
        let mut w = Self {
            child,
            stream,
            _dir: temp,
        };
        if w.read().map_err(|e| format!("provider handshake: {e}"))? != hello.as_bytes() {
            return Err("incompatible provider handshake".into());
        }
        w.stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        Ok((table, w))
    }
    fn read(&mut self) -> R<Vec<u8>> {
        let mut size = [0; 4];
        self.stream
            .read_exact(&mut size)
            .map_err(|e| format!("worker frame: {e}"))?;
        let n = u32::from_be_bytes(size) as usize;
        if n > LIMIT {
            return Err("oversized worker response".into());
        }
        let mut data = vec![0; n];
        self.stream
            .read_exact(&mut data)
            .map_err(|e| format!("incomplete worker frame: {e}"))?;
        Ok(data)
    }
    fn send(&mut self, op: u8, bytes: &[u8]) -> R<()> {
        if bytes.len() >= LIMIT {
            return Err("oversized worker request".into());
        }
        self.stream
            .write_all(&((bytes.len() + 1) as u32).to_be_bytes())
            .and_then(|_| self.stream.write_all(&[op]))
            .and_then(|_| self.stream.write_all(bytes))
            .map_err(|e| e.to_string())
    }
    pub fn close(&mut self) -> R<()> {
        self.send(b'Q', &[])?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if let Some(status) = self.child.try_wait().map_err(|e| e.to_string())? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("worker exit: {status}"))
                };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("worker did not exit".into())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn bindings(spec: &Descriptor) -> R<Bindings<Worker>> {
    let mut b = Bindings::<Worker>::new();
    b.export("run", Signature::runtime([], Abi::Int))?;
    b.operation(
        &spec.read,
        Signature::runtime([], Abi::Str),
        |worker, _, _| {
            worker.send(b'G', &[])?;
            let text = String::from_utf8(worker.read()?).map_err(|e| e.to_string())?;
            Ok(Poll::Ready(DataValue::Str(text)))
        },
    )?;
    b.operation(
        &spec.write,
        Signature::runtime([Abi::Str], Abi::Bool),
        |worker, args, _| {
            let [DataValue::Str(text)] = args.as_slice() else {
                return Err("expected Str".into());
            };
            worker.send(b'W', text.as_bytes())?;
            let ok = match worker.read()?.as_slice() {
                [0] => false,
                [1] => true,
                _ => return Err("invalid Bool".into()),
            };
            Ok(Poll::Ready(DataValue::Bool(ok)))
        },
    )?;
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn worker(dir: &Path, hello: &str) {
        fs::write(
            dir.join("worker.json"),
            serde_json::json!({
                "package": "test-host", "version":"1.0.0", "protocol":"test",
                "archive": "0".repeat(64), "read":"greeting", "write":"write",
                "arch":std::env::consts::ARCH, "os":std::env::consts::OS,
                "executable":"worker", "runtime":"sh", "args":[], "libraries":[]
            })
            .to_string(),
        )
        .unwrap();
        let exe = dir.join("worker");
        let script = format!(
            "#!/bin/sh\nprintf '\\000\\000\\000\\{:03o}{}' >&0\n/bin/dd bs=1 count=5 of=/dev/null 2>/dev/null\n",
            hello.len(),
            hello
        );
        fs::write(&exe, script).unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn verify_before_launch_and_close_the_worker() {
        let input = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        worker(
            input.path(),
            "pf-worker/1 test greeting:()->Str write:Str->Bool",
        );
        let path = out.path().join("first");
        let hash = pack(input.path(), &path).unwrap();
        assert_eq!(
            pack(input.path(), &out.path().join("second")).unwrap(),
            hash
        );
        let bytes = read(&path).unwrap();
        assert!(Bundle::verified(bytes.clone(), &"0".repeat(64)).is_err());
        let bundle = Bundle::verified(bytes, &hash).unwrap();
        let (_, mut child) = Worker::start(bundle.bytes()).unwrap();
        child.close().unwrap();
        let mut corrupt = bundle.bytes().to_owned();
        corrupt.push(1);
        assert!(inspect(&corrupt, None).is_err());
    }

    #[test]
    fn reject_links_incomplete_bundles_and_unexpected_handshakes() {
        let input = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("test");
        assert!(pack(input.path(), &path).is_err());
        worker(input.path(), "other protocol");
        let link = input.path().join("link");
        symlink("worker", &link).unwrap();
        assert!(pack(input.path(), &path).is_err());
        assert!(!path.exists());
        fs::remove_file(link).unwrap();
        pack(input.path(), &path).unwrap();
        assert!(Worker::start(&read(&path).unwrap()).is_err());
    }
}
