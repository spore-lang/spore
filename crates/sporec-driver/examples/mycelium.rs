//! Capability-bounded host for the Spore-written `mycelium` repository tool.
use serde_json::Value;
use sha2::{Digest, Sha256};
use sporec_driver::platform::{
    Abi, BigInt, Bindings, Checked, DataValue, Origin, Packages, Program, Signature,
};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::{Command, ExitCode},
    sync::Mutex,
    task::Poll,
};

struct VerifySandbox {
    _tmp: tempfile::TempDir,
    sandbox_dir: PathBuf,
    home_dir: PathBuf,
    empty_bin_dir: PathBuf,
    no_home_dir: PathBuf,
    no_cargo_dir: PathBuf,
}

enum Sink {
    Stdio,
    #[cfg(test)]
    Capture {
        stdout: Vec<String>,
        stderr: Vec<String>,
    },
}

struct HostState {
    repo_root: PathBuf,
    argv: Vec<String>,
    sink: Sink,
    snippet_dir: Option<tempfile::TempDir>,
    verify_sandbox: Option<VerifySandbox>,
}

impl HostState {
    fn new(repo_root: PathBuf, argv: Vec<String>, sink: Sink) -> Result<Self, String> {
        let canonical = repo_root
            .canonicalize()
            .map_err(|e| format!("cannot canonicalize repo root {}: {e}", repo_root.display()))?;
        Ok(Self {
            repo_root: canonical,
            argv,
            sink,
            snippet_dir: None,
            verify_sandbox: None,
        })
    }

    fn write_out(&mut self, line: &str) {
        match &mut self.sink {
            Sink::Stdio => println!("{line}"),
            #[cfg(test)]
            Sink::Capture { stdout, .. } => stdout.push(line.to_owned()),
        }
    }

    fn write_err(&mut self, line: &str) {
        match &mut self.sink {
            Sink::Stdio => eprintln!("{line}"),
            #[cfg(test)]
            Sink::Capture { stderr, .. } => stderr.push(line.to_owned()),
        }
    }
}

fn resolve_non_strict(path: &Path) -> io::Result<PathBuf> {
    let mut existing = path.to_path_buf();
    let mut suffix = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        suffix.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut resolved = if existing.exists() {
        existing.canonicalize()?
    } else {
        existing
    };
    for part in suffix.into_iter().rev() {
        for comp in Path::new(&part).components() {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::Normal(c) => resolved.push(c),
                Component::RootDir | Component::Prefix(_) => {}
            }
        }
    }
    // Collapse any lexical `.` or `..` components that remained in `path` before `exists()`.
    let mut normalized = PathBuf::new();
    for comp in resolved.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    Ok(normalized)
}

fn lexical_join(base: &Path, target: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for comp in Path::new(target).components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(c) => out.push(c),
            Component::RootDir | Component::Prefix(_) => {}
        }
    }
    out
}

fn bounded_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(format!("absolute path not permitted: {rel}"));
    }
    let joined = lexical_join(root, rel);
    let resolved = resolve_non_strict(&joined).map_err(|e| e.to_string())?;
    if !resolved.starts_with(root) {
        return Err(format!("path escapes repository root: {rel}"));
    }
    Ok(resolved)
}

fn to_repo_rel(root: &Path, path: &Path) -> Result<String, String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| format!("path {} is outside {}", path.display(), root.display()))?;
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    Ok(parts.join("/"))
}

fn collect_md_recursive(root: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_md_recursive(root, &path, out)?;
        } else if file_type.is_file()
            && path.extension().and_then(|s| s.to_str()) == Some("md")
            && let Ok(rel) = to_repo_rel(root, &path)
        {
            out.push(rel);
        }
    }
    Ok(())
}

fn op_list_dirs(state: &mut HostState, rel_dir: &str) -> Vec<String> {
    let Ok(dir) = bounded_path(&state.repo_root, rel_dir) else {
        return vec!["missing".into()];
    };
    if !dir.is_dir() {
        return vec!["missing".into()];
    }
    let Ok(read_dir) = fs::read_dir(&dir) else {
        return vec!["missing".into()];
    };
    let mut names = Vec::new();
    for entry in read_dir.flatten() {
        if entry.path().is_dir()
            && let Some(name) = entry.file_name().to_str()
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    let mut reply = Vec::with_capacity(names.len() + 1);
    reply.push("ok".into());
    reply.extend(names);
    reply
}

fn op_list_md_files(state: &mut HostState, rel_dir: &str) -> Vec<String> {
    let Ok(dir) = bounded_path(&state.repo_root, rel_dir) else {
        return Vec::new();
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut files = Vec::new();
    if collect_md_recursive(&state.repo_root, &dir, &mut files).is_ok() {
        files.sort();
    }
    files
}

fn op_read_file(state: &mut HostState, rel_path: &str) -> Vec<String> {
    let path = match bounded_path(&state.repo_root, rel_path) {
        Ok(p) => p,
        Err(msg) => return vec!["err".into(), msg],
    };
    if !path.is_file() {
        return vec!["missing".into()];
    }
    match fs::read_to_string(&path) {
        Ok(content) => vec!["ok".into(), content],
        Err(e) => vec!["err".into(), e.to_string()],
    }
}

fn op_resolve_link(
    state: &mut HostState,
    boundary_rel: &str,
    from_md_rel: &str,
    target: &str,
) -> Vec<String> {
    let Ok(boundary) = bounded_path(&state.repo_root, boundary_rel) else {
        return vec!["escape".into()];
    };
    let Ok(from_md) = bounded_path(&state.repo_root, from_md_rel) else {
        return vec!["escape".into()];
    };
    let Some(parent) = from_md.parent() else {
        return vec!["escape".into()];
    };
    let candidate = lexical_join(parent, target);
    let Ok(resolved) = resolve_non_strict(&candidate) else {
        return vec!["escape".into()];
    };
    if !resolved.starts_with(&boundary) {
        return vec!["escape".into()];
    }
    if !resolved.exists() {
        return vec!["missing".into()];
    }
    let Ok(rel) = to_repo_rel(&state.repo_root, &resolved) else {
        return vec!["escape".into()];
    };
    if resolved.is_file() {
        vec!["file".into(), rel]
    } else {
        vec!["dir".into(), rel]
    }
}

fn op_resolve_spore(state: &mut HostState, explicit: &str) -> Vec<String> {
    if !explicit.is_empty() {
        let candidate = Path::new(explicit);
        let abs = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            state.repo_root.join(candidate)
        };
        return match abs.canonicalize() {
            Ok(p) if p.is_file() => vec!["ok".into(), p.to_string_lossy().into_owned()],
            _ => vec![
                "err".into(),
                format!("--spore-bin not found: {}", abs.display()),
            ],
        };
    }
    let output = match Command::new("cargo")
        .args([
            "build",
            "--quiet",
            "--locked",
            "--bin",
            "spore",
            "--message-format=json",
        ])
        .current_dir(&state.repo_root)
        .output()
    {
        Ok(out) => out,
        Err(e) => return vec!["err".into(), format!("failed to run cargo build: {e}")],
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return vec![
            "err".into(),
            format!("failed to build spore binary:\n{stderr}"),
        ];
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let is_artifact = msg.get("reason").and_then(Value::as_str) == Some("compiler-artifact");
        let is_spore = msg
            .get("target")
            .and_then(|t| t.get("name"))
            .and_then(Value::as_str)
            == Some("spore");
        if is_artifact
            && is_spore
            && let Some(exe) = msg.get("executable").and_then(Value::as_str)
        {
            return vec!["ok".into(), exe.to_owned()];
        }
    }
    vec![
        "err".into(),
        "cargo build did not report spore executable path".into(),
    ]
}

fn sanitize_stem(stem: &str) -> String {
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "snippet".into()
    } else {
        clean
    }
}

fn op_run_spore_snippet(
    state: &mut HostState,
    spore_bin: &str,
    mode: &str,
    stem: &str,
    code: &str,
) -> Vec<String> {
    if state.snippet_dir.is_none() {
        match tempfile::Builder::new()
            .prefix("spore-skill-blocks-")
            .tempdir()
        {
            Ok(dir) => state.snippet_dir = Some(dir),
            Err(e) => return vec!["fail".into(), format!("failed to create tempdir: {e}")],
        }
    }
    let dir = state.snippet_dir.as_ref().unwrap().path();
    let sample = dir.join(format!("{}.sp", sanitize_stem(stem)));
    if let Err(e) = fs::write(&sample, code) {
        return vec!["fail".into(), format!("failed to write snippet: {e}")];
    }
    let mut cmd = Command::new(spore_bin);
    match mode {
        "check" => {
            cmd.arg("check").arg(&sample);
        }
        "format" => {
            cmd.args(["format", "--check"]).arg(&sample);
        }
        "test" => {
            cmd.arg("test").arg(&sample);
        }
        other => return vec!["fail".into(), format!("unsupported snippet mode: {other}")],
    }
    match cmd.output() {
        Ok(out) if out.status.success() => vec!["ok".into()],
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            };
            vec!["fail".into(), detail.to_owned()]
        }
        Err(e) => vec!["fail".into(), format!("failed to invoke spore: {e}")],
    }
}

fn op_check_bash_syntax(state: &mut HostState, rel_path: &str) -> Vec<String> {
    let Ok(path) = bounded_path(&state.repo_root, rel_path) else {
        return vec!["missing".into()];
    };
    if !path.is_file() {
        return vec!["missing".into()];
    }
    match Command::new("bash").arg("-n").arg(&path).output() {
        Ok(out) if out.status.success() => vec!["ok".into()],
        Ok(out) => vec![
            "fail".into(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ],
        Err(e) => vec!["fail".into(), format!("failed to run bash -n: {e}")],
    }
}

fn init_verify_sandbox() -> Result<VerifySandbox, String> {
    let tmp = tempfile::Builder::new()
        .prefix("spore-check-sh-")
        .tempdir()
        .map_err(|e| format!("failed to create verify sandbox: {e}"))?;
    let sandbox_dir = tmp.path().join("sandbox");
    let home_dir = tmp.path().join("home");
    let empty_bin_dir = tmp.path().join("empty-bin");
    let no_home_dir = tmp.path().join("no-home");
    let no_cargo_dir = tmp.path().join("no-cargo");
    fs::create_dir_all(&sandbox_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&empty_bin_dir).map_err(|e| e.to_string())?;

    let mut git = Command::new("git");
    git.args(["init", "-q"])
        .current_dir(&sandbox_dir)
        .env_clear();
    for (k, v) in std::env::vars_os() {
        if let Some(name) = k.to_str()
            && !name.starts_with("GIT_")
        {
            git.env(k, v);
        }
    }
    let init = git
        .output()
        .map_err(|e| format!("failed to run git init: {e}"))?;
    if !init.status.success() {
        return Err(format!(
            "git init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        ));
    }

    let fixtures = [
        ("valid_test.sp", "fn test_ok() -> Bool {\n    true\n}\n"),
        ("valid_main.sp", "fn main() -> Int {\n    42\n}\n"),
        ("unformatted.sp", "fn main()->Int{42}\n"),
        ("type_err.sp", "fn bad() -> Int {\n    true\n}\n"),
        ("fail_test.sp", "fn test_bad() -> Bool {\n    false\n}\n"),
        ("no_test.sp", "fn helper(x: Int) -> Int {\n    x\n}\n"),
    ];
    for (name, body) in fixtures {
        fs::write(sandbox_dir.join(name), body).map_err(|e| e.to_string())?;
    }

    Ok(VerifySandbox {
        _tmp: tmp,
        sandbox_dir,
        home_dir,
        empty_bin_dir,
        no_home_dir,
        no_cargo_dir,
    })
}

fn op_run_verify_script(
    state: &mut HostState,
    spore_bin: &str,
    env_mode: &str,
    args: &[String],
) -> Vec<String> {
    let script_path = match bounded_path(
        &state.repo_root,
        "skills/spore-verify/scripts/spore_check.sh",
    ) {
        Ok(p) if p.is_file() => p,
        _ => return vec!["err".into(), "missing helper script".into()],
    };
    if state.verify_sandbox.is_none() {
        match init_verify_sandbox() {
            Ok(sb) => state.verify_sandbox = Some(sb),
            Err(e) => return vec!["err".into(), e],
        }
    }
    let sb = state.verify_sandbox.as_ref().unwrap();
    let expanded: Vec<String> = args
        .iter()
        .map(|arg| {
            if let Some(file) = arg.strip_prefix('@') {
                sb.sandbox_dir.join(file).to_string_lossy().into_owned()
            } else {
                arg.clone()
            }
        })
        .collect();

    let mut cmd = Command::new("bash");
    cmd.arg(&script_path)
        .args(&expanded)
        .current_dir(&sb.sandbox_dir)
        .env_clear();

    match env_mode {
        "unavailable" => {
            cmd.env(
                "PATH",
                format!("{}:/usr/bin:/bin", sb.empty_bin_dir.display()),
            );
            cmd.env("HOME", &sb.no_home_dir);
            cmd.env("CARGO_HOME", &sb.no_cargo_dir);
        }
        "cache_report" => {
            let config = sb.home_dir.join(".config/spore/config.toml");
            if let Some(parent) = config.parent()
                && let Err(e) = fs::create_dir_all(parent)
            {
                return vec!["err".into(), e.to_string()];
            }
            if let Err(e) = fs::write(&config, "[cache]\nenabled = [\"native\"]\nreport = true\n") {
                return vec!["err".into(), e.to_string()];
            }
            let path_env = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
            cmd.env("PATH", path_env);
            cmd.env("HOME", &sb.home_dir);
            cmd.env("SPORE_BIN", spore_bin);
        }
        _ => {
            let path_env = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
            cmd.env("PATH", path_env);
            cmd.env("HOME", &sb.home_dir);
            cmd.env("SPORE_BIN", spore_bin);
        }
    }

    match cmd.output() {
        Ok(out) => {
            let code = out
                .status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-1".into());
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            vec!["ok".into(), code, stdout, stderr]
        }
        Err(e) => vec![
            "err".into(),
            format!("failed to invoke spore_check.sh: {e}"),
        ],
    }
}

fn canonical_dist_dir(dist_dir: &str) -> Result<PathBuf, String> {
    let path = Path::new(dist_dir);
    let canon = path
        .canonicalize()
        .map_err(|e| format!("cannot access release directory {dist_dir}: {e}"))?;
    if !canon.is_dir() {
        return Err(format!("release path is not a directory: {dist_dir}"));
    }
    Ok(canon)
}

fn bounded_dist_file(dist_dir: &str, filename: &str) -> Result<Option<PathBuf>, String> {
    let mut comps = Path::new(filename).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return Err(format!("invalid release filename: {filename}")),
    }
    let dir = canonical_dist_dir(dist_dir)?;
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return Ok(None);
    }
    let canon = candidate
        .canonicalize()
        .map_err(|e| format!("cannot access release file {filename}: {e}"))?;
    if !canon.starts_with(&dir) {
        return Err(format!("release file escapes dist directory: {filename}"));
    }
    if !canon.is_file() {
        return Ok(None);
    }
    Ok(Some(canon))
}

fn sha256_and_size(path: &Path) -> io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok((total, hex))
}

fn op_list_dist_files(dist_dir: &str) -> Vec<String> {
    let dir = match canonical_dist_dir(dist_dir) {
        Ok(d) => d,
        Err(msg) => return vec!["err".into(), msg],
    };
    let read_dir = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) => return vec!["err".into(), format!("failed to read {dist_dir}: {e}")],
    };
    let mut names = Vec::new();
    for entry in read_dir.flatten() {
        if entry.path().is_file()
            && let Some(name) = entry.file_name().to_str()
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    let mut reply = Vec::with_capacity(names.len() + 1);
    reply.push("ok".into());
    reply.extend(names);
    reply
}

fn op_read_dist_text(dist_dir: &str, filename: &str) -> Vec<String> {
    let path = match bounded_dist_file(dist_dir, filename) {
        Ok(Some(p)) => p,
        Ok(None) => return vec!["missing".into()],
        Err(msg) => return vec!["err".into(), msg],
    };
    match fs::read_to_string(&path) {
        Ok(content) => vec!["ok".into(), content],
        Err(e) => vec!["err".into(), format!("failed to read {filename}: {e}")],
    }
}

fn op_stat_dist_file(dist_dir: &str, filename: &str) -> Vec<String> {
    let path = match bounded_dist_file(dist_dir, filename) {
        Ok(Some(p)) => p,
        Ok(None) => return vec!["missing".into()],
        Err(msg) => return vec!["err".into(), msg],
    };
    match sha256_and_size(&path) {
        Ok((size, sha256)) => vec!["ok".into(), size.to_string(), sha256],
        Err(e) => vec!["err".into(), format!("failed to hash {filename}: {e}")],
    }
}

fn app_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/mycelium")
}

fn default_repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

macro_rules! bind_op {
    ($host:expr, $name:literal, [$($abi:expr),* $(,)?] -> $ret:expr, $state:ident ($($pat:pat),* $(,)?) => $body:expr) => {
        $host.operation(
            $name,
            Signature::runtime([$($abi),*], $ret),
            |$state, args, _| {
                let [$($pat),*] = args.as_slice() else {
                    return Err(concat!("invalid arguments for ", $name).into());
                };
                Ok(Poll::Ready($body))
            },
        )?;
    };
}

static FETCH_LOCK: Mutex<()> = Mutex::new(());

fn load_checked() -> Result<Checked, String> {
    let root = app_root();
    match Checked::load(&root) {
        Ok(app) => Ok(app),
        Err(err) => {
            let msg = err.to_string();
            if msg.contains("run `spore fetch`") {
                let _guard = FETCH_LOCK
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Ok(app) = Checked::load(&root) {
                    return Ok(app);
                }
                sporec_driver::platform::packages(&root, Packages::Fetch { locked: true })?;
                Checked::load(&root).map_err(|e| e.to_string())
            } else {
                Err(msg)
            }
        }
    }
}

fn program() -> Result<Program<HostState>, String> {
    let root = app_root();
    let provider = Origin {
        root: root
            .join("platform")
            .canonicalize()
            .map_err(|e| e.to_string())?,
        package: "host".into(),
        version: "0.0.1-alpha.1".into(),
        target: "mycelium-v1".into(),
        module: "native".into(),
    };
    let mut host = Bindings::<HostState>::new();
    host.export("run", Signature::runtime([], Abi::Int))?;

    bind_op!(host, "argv", [] -> Abi::Strings, s() => DataValue::Strings(s.argv.clone()));
    bind_op!(host, "println_out", [Abi::Str] -> Abi::Unit, s(DataValue::Str(t)) => { s.write_out(t); DataValue::Unit });
    bind_op!(host, "println_err", [Abi::Str] -> Abi::Unit, s(DataValue::Str(t)) => { s.write_err(t); DataValue::Unit });
    bind_op!(host, "list_dirs", [Abi::Str] -> Abi::Strings, s(DataValue::Str(d)) => DataValue::Strings(op_list_dirs(s, d)));
    bind_op!(host, "list_md_files", [Abi::Str] -> Abi::Strings, s(DataValue::Str(d)) => DataValue::Strings(op_list_md_files(s, d)));
    bind_op!(host, "read_file", [Abi::Str] -> Abi::Strings, s(DataValue::Str(p)) => DataValue::Strings(op_read_file(s, p)));
    bind_op!(host, "resolve_link", [Abi::Str, Abi::Str, Abi::Str] -> Abi::Strings, s(DataValue::Str(b), DataValue::Str(m), DataValue::Str(t)) => DataValue::Strings(op_resolve_link(s, b, m, t)));
    bind_op!(host, "resolve_spore", [Abi::Str] -> Abi::Strings, s(DataValue::Str(e)) => DataValue::Strings(op_resolve_spore(s, e)));
    bind_op!(host, "run_spore_snippet", [Abi::Str, Abi::Str, Abi::Str, Abi::Str] -> Abi::Strings, s(DataValue::Str(b), DataValue::Str(m), DataValue::Str(st), DataValue::Str(c)) => DataValue::Strings(op_run_spore_snippet(s, b, m, st, c)));
    bind_op!(host, "check_bash_syntax", [Abi::Str] -> Abi::Strings, s(DataValue::Str(r)) => DataValue::Strings(op_check_bash_syntax(s, r)));
    bind_op!(host, "run_verify_script", [Abi::Str, Abi::Str, Abi::Strings] -> Abi::Strings, s(DataValue::Str(b), DataValue::Str(m), DataValue::Strings(a)) => DataValue::Strings(op_run_verify_script(s, b, m, a)));
    bind_op!(host, "list_dist_files", [Abi::Str] -> Abi::Strings, _s(DataValue::Str(d)) => DataValue::Strings(op_list_dist_files(d)));
    bind_op!(host, "read_dist_text", [Abi::Str, Abi::Str] -> Abi::Strings, _s(DataValue::Str(d), DataValue::Str(f)) => DataValue::Strings(op_read_dist_text(d, f)));
    bind_op!(host, "stat_dist_file", [Abi::Str, Abi::Str] -> Abi::Strings, _s(DataValue::Str(d), DataValue::Str(f)) => DataValue::Strings(op_stat_dist_file(d, f)));

    load_checked()?
        .link(&provider, host)
        .map_err(|e| e.to_string())
}

fn run_with_state(
    program: &Program<HostState>,
    state: HostState,
) -> Result<(u8, HostState), String> {
    let mut vm = program.instantiate(state)?;
    let output = vm.run(
        "run",
        Vec::new(),
        |_, _| Err("unexpected suspension".into()),
    )?;
    vm.close()?;
    let DataValue::Int(code) = output else {
        return Err("expected integer exit code".into());
    };
    let status =
        u8::try_from(&code).unwrap_or_else(|_| if code == BigInt::from(0) { 0 } else { 1 });
    let state = std::mem::replace(
        vm.state_mut(),
        HostState {
            repo_root: PathBuf::new(),
            argv: Vec::new(),
            sink: Sink::Stdio,
            snippet_dir: None,
            verify_sandbox: None,
        },
    );
    Ok((status, state))
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let app = match program() {
        Ok(app) => app,
        Err(err) => {
            eprintln!("mycelium failed to load: {err}");
            return ExitCode::from(1);
        }
    };
    let state = match HostState::new(default_repo_root(), argv, Sink::Stdio) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("mycelium host error: {err}");
            return ExitCode::from(1);
        }
    };
    match run_with_state(&app, state) {
        Ok((code, _)) => ExitCode::from(code),
        Err(err) => {
            eprintln!("mycelium execution error: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_captured(
        app: &Program<HostState>,
        repo_root: &Path,
        argv: &[&str],
    ) -> (u8, Vec<String>, Vec<String>) {
        let state = HostState::new(
            repo_root.to_path_buf(),
            argv.iter().map(|s| (*s).to_owned()).collect(),
            Sink::Capture {
                stdout: Vec::new(),
                stderr: Vec::new(),
            },
        )
        .unwrap();
        let (code, final_state) = run_with_state(app, state).unwrap();
        let Sink::Capture { stdout, stderr } = final_state.sink else {
            unreachable!();
        };
        (code, stdout, stderr)
    }

    #[test]
    fn spore_unit_tests_pass() {
        let checked = load_checked().unwrap();
        let results = checked.tests();
        assert!(!results.is_empty(), "expected pure Spore test_* functions");
        for (name, outcome) in results {
            assert_eq!(outcome, Ok(true), "Spore test failed: {name}");
        }
    }

    #[test]
    fn metadata_check_passes_on_repository() {
        let app = program().unwrap();
        let (code, stdout, stderr) = run_captured(
            &app,
            &default_repo_root(),
            &["check-skills", "--metadata-only"],
        );
        assert_eq!(code, 0, "stderr: {stderr:?}");
        assert!(
            stdout.iter().any(|l| l.contains("passed")),
            "stdout: {stdout:?}"
        );
    }

    #[test]
    fn metadata_check_reports_frontmatter_containment_and_anchor_violations() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // Valid maintainer skill with cross-file anchor and duplicate headings.
        let good_dir = root.join(".agents/skills/good-skill");
        fs::create_dir_all(good_dir.join("refs")).unwrap();
        fs::write(
            good_dir.join("SKILL.md"),
            "---\nname: good-skill\ndescription: >-\n  Self-contained skill.\n---\n# Good\n\nSee [ref](refs/doc.md#repeat-1) and [local](#good), ignore `[bad](nope.md)` and ![img](missing.png).\n",
        )
        .unwrap();
        fs::write(good_dir.join("refs/doc.md"), "# Repeat\n\n## Repeat\n").unwrap();

        // User skills with targeted defects.
        fs::create_dir_all(root.join("skills/no-skill-md")).unwrap();

        let bad_fm = root.join("skills/wrong-name");
        fs::create_dir_all(&bad_fm).unwrap();
        fs::write(
            bad_fm.join("SKILL.md"),
            "---\nname: other-name\ndescription: \"\"\n---\n# Title\n",
        )
        .unwrap();

        let bad_links = root.join("skills/bad-links");
        fs::create_dir_all(&bad_links).unwrap();
        fs::write(root.join("outside.md"), "# Outside\n").unwrap();
        fs::write(
            bad_links.join("SKILL.md"),
            "---\nname: bad-links\ndescription: link defect fixture\n---\n# Present\n\n[escape](../../outside.md) [abs](/etc/hosts) [missing](ghost.md) [local](#absent) [cross](sub.md#nope)\n",
        )
        .unwrap();
        fs::write(bad_links.join("sub.md"), "# Exists\n").unwrap();

        let app = program().unwrap();
        let (code, _stdout, stderr) =
            run_captured(&app, root, &["check-skills", "--metadata-only"]);
        assert_eq!(code, 1, "expected failure, stderr: {stderr:?}");
        let joined = stderr.join("\n");
        for expected_fragment in [
            "skills/no-skill-md: missing SKILL.md",
            "frontmatter name 'other-name' != directory 'wrong-name'",
            "empty frontmatter description",
            "escapes skill root skills/bad-links",
            "absolute link not allowed",
            "broken relative link 'ghost.md'",
            "broken local anchor #absent",
            "broken anchor #nope in target 'sub.md'",
        ] {
            assert!(
                joined.contains(expected_fragment),
                "missing expected error {expected_fragment:?} in:\n{joined}"
            );
        }
        assert!(
            !joined.contains("good-skill"),
            "unexpected error for valid skill:\n{joined}"
        );
    }

    #[test]
    fn cli_handles_help_and_usage_errors() {
        let app = program().unwrap();
        let (help_code, help_out, _) = run_captured(&app, &default_repo_root(), &["--help"]);
        assert_eq!(help_code, 0);
        assert!(help_out.iter().any(|l| l.contains("check-skills")));
        assert!(help_out.iter().any(|l| l.contains("check-release")));

        let (bad_code, _, bad_err) =
            run_captured(&app, &default_repo_root(), &["check-skills", "--spore-bin"]);
        assert_eq!(bad_code, 2);
        assert!(!bad_err.is_empty());

        let (missing_tag, _, missing_err) = run_captured(
            &app,
            &default_repo_root(),
            &["check-release", "--dist", "dist/release"],
        );
        assert_eq!(missing_tag, 2);
        assert!(!missing_err.is_empty());
    }

    fn write_sha256sums(dist: &Path) {
        let mut entries: Vec<String> = fs::read_dir(dist)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name != "SHA256SUMS")
            .collect();
        entries.sort();
        let mut out = String::new();
        for name in entries {
            let (_, sha) = sha256_and_size(&dist.join(&name)).unwrap();
            out.push_str(&format!("{sha}  {name}\n"));
        }
        fs::write(dist.join("SHA256SUMS"), out).unwrap();
    }

    fn write_release_bundle(dist: &Path, version: &str, pep440: &str, prerelease: bool) {
        fs::create_dir_all(dist).unwrap();
        let tag = format!("v{version}");
        let targets = [
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-musl",
            "aarch64-apple-darwin",
        ];
        let mut native_json = Vec::new();
        let mut install_lines = vec![
            "#!/bin/sh".to_owned(),
            format!("VERSION='{version}'"),
            format!("TAG='{tag}'"),
        ];
        for target in targets {
            let asset = format!("spore-{version}-{target}.tar.gz");
            fs::write(dist.join(&asset), format!("native-{target}")).unwrap();
            let (size, sha) = sha256_and_size(&dist.join(&asset)).unwrap();
            install_lines.push(format!("ASSET='{asset}'"));
            install_lines.push(format!("SHA256='{sha}'"));
            native_json.push(serde_json::json!({
                "target": target,
                "asset": asset,
                "size": size,
                "sha256": sha,
            }));
        }

        let wheels = [
            (
                "linux-x86_64",
                format!(
                    "spore_lang-{pep440}-py3-none-manylinux_2_17_x86_64.musllinux_1_1_x86_64.whl"
                ),
            ),
            (
                "linux-aarch64",
                format!(
                    "spore_lang-{pep440}-py3-none-manylinux_2_17_aarch64.musllinux_1_1_aarch64.whl"
                ),
            ),
            (
                "macos-arm64",
                format!("spore_lang-{pep440}-py3-none-macosx_11_0_arm64.whl"),
            ),
        ];
        let mut python_json = Vec::new();
        for (platform, asset) in wheels {
            fs::write(dist.join(&asset), platform).unwrap();
            let (size, sha) = sha256_and_size(&dist.join(&asset)).unwrap();
            python_json.push(serde_json::json!({
                "kind": "wheel",
                "platform": platform,
                "asset": asset,
                "size": size,
                "sha256": sha,
            }));
        }
        let sdist = format!("spore_lang-{pep440}.tar.gz");
        fs::write(dist.join(&sdist), "sdist").unwrap();
        let (sdist_size, sdist_sha) = sha256_and_size(&dist.join(&sdist)).unwrap();
        python_json.push(serde_json::json!({
            "kind": "sdist",
            "asset": sdist,
            "size": sdist_size,
            "sha256": sdist_sha,
        }));

        fs::write(dist.join("install.sh"), install_lines.join("\n") + "\n").unwrap();
        let (inst_size, inst_sha) = sha256_and_size(&dist.join("install.sh")).unwrap();

        let manifest = serde_json::json!({
            "schemaVersion": 1,
            "repository": "spore-lang/spore",
            "version": version,
            "pep440Version": pep440,
            "tag": tag,
            "prerelease": prerelease,
            "gitSha": "abc123",
            "native": native_json,
            "python": python_json,
            "installer": {
                "asset": "install.sh",
                "size": inst_size,
                "sha256": inst_sha,
            },
        });
        fs::write(
            dist.join("release-manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap() + "\n",
        )
        .unwrap();
        write_sha256sums(dist);
    }

    fn copy_dir_files(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            if entry.path().is_file() {
                fs::copy(entry.path(), dst.join(entry.file_name())).unwrap();
            }
        }
    }

    #[test]
    fn check_release_accepts_valid_stable_and_prerelease_bundles() {
        let app = program().unwrap();
        for (version, pep440, prerelease) in [
            ("1.2.3", "1.2.3", false),
            ("0.0.1-alpha.6", "0.0.1a6", true),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let dist = tmp.path().join("dist");
            write_release_bundle(&dist, version, pep440, prerelease);
            let tag = format!("v{version}");
            let dist_str = dist.to_string_lossy().into_owned();
            let (code, stdout, stderr) = run_captured(
                &app,
                &default_repo_root(),
                &[
                    "check-release",
                    "--dist",
                    &dist_str,
                    "--tag",
                    &tag,
                    "--commit",
                    "abc123",
                    "--repo",
                    "spore-lang/spore",
                ],
            );
            assert_eq!(code, 0, "version={version} stderr={stderr:?}");
            let summary: Value = serde_json::from_str(&stdout.join("")).unwrap();
            assert_eq!(summary["tag"], tag);
            assert_eq!(summary["version"], version);
            assert_eq!(summary["pep440Version"], pep440);
            assert_eq!(summary["assets"], 9);
        }
    }

    #[test]
    fn check_release_rejects_self_consistent_bad_python_matrices() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        write_release_bundle(&base, "1.2.3", "1.2.3", false);
        let app = program().unwrap();

        let cases = [
            (Some("linux-x86_64"), "platform", "macos-arm64"),
            (
                Some("linux-x86_64"),
                "asset",
                "spore_lang-1.2.3-py3-none-manylinux_2_17_x86_64.whl",
            ),
            (
                Some("macos-arm64"),
                "asset",
                "spore_lang-1.2.3-py2-none-manylinux_2_17_aarch64.musllinux_1_1_aarch64.whl",
            ),
            (
                Some("macos-arm64"),
                "asset",
                "spore_lang-1.2.30-py3-none-macosx_11_0_arm64.whl",
            ),
            (None, "asset", "spore_lang-1.2.30.tar.gz"),
        ];

        for (idx, (platform, field, value)) in cases.into_iter().enumerate() {
            let changed = tmp.path().join(format!("case-{idx}"));
            copy_dir_files(&base, &changed);
            let manifest_path = changed.join("release-manifest.json");
            let mut manifest: Value =
                serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
            let entry = manifest["python"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|e| e.get("platform").and_then(Value::as_str) == platform)
                .unwrap();
            if field == "asset" {
                let old_name = entry["asset"].as_str().unwrap().to_owned();
                fs::rename(changed.join(&old_name), changed.join(value)).unwrap();
            }
            entry[field] = Value::String(value.to_owned());
            fs::write(&manifest_path, serde_json::to_string(&manifest).unwrap()).unwrap();
            write_sha256sums(&changed);

            let dist_str = changed.to_string_lossy().into_owned();
            let (code, _, stderr) = run_captured(
                &app,
                &default_repo_root(),
                &["check-release", "--dist", &dist_str, "--tag", "v1.2.3"],
            );
            assert_eq!(code, 1, "expected failure for case {value}");
            assert!(
                stderr.first().is_some_and(|l| l.starts_with("error:")),
                "unexpected stderr for {value}: {stderr:?}"
            );
        }
    }

    #[test]
    fn check_release_rejects_tampered_files_pins_and_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        write_release_bundle(&base, "1.2.3", "1.2.3", false);
        let app = program().unwrap();

        // 1. Tampered archive byte -> SHA-256 mismatch.
        let tampered = tmp.path().join("tampered");
        copy_dir_files(&base, &tampered);
        fs::write(
            tampered.join("spore-1.2.3-aarch64-apple-darwin.tar.gz"),
            "tampered-bytes",
        )
        .unwrap();
        let (code, _, stderr) = run_captured(
            &app,
            &default_repo_root(),
            &[
                "check-release",
                "--dist",
                &tampered.to_string_lossy(),
                "--tag",
                "v1.2.3",
            ],
        );
        assert_eq!(code, 1);
        assert!(stderr.join("\n").contains("mismatch"), "{stderr:?}");

        // 2. Extra stray file included in SHA256SUMS -> unexpected file in release directory.
        let extra = tmp.path().join("extra");
        copy_dir_files(&base, &extra);
        fs::write(extra.join("stray.txt"), "extra").unwrap();
        write_sha256sums(&extra);
        let (code, _, stderr) = run_captured(
            &app,
            &default_repo_root(),
            &[
                "check-release",
                "--dist",
                &extra.to_string_lossy(),
                "--tag",
                "v1.2.3",
            ],
        );
        assert_eq!(code, 1);
        assert!(stderr.join("\n").contains("Unexpected files"), "{stderr:?}");

        // 3. Missing SHA256 pin inside install.sh (even with re-hashed manifest + SHA256SUMS).
        let unpinned = tmp.path().join("unpinned");
        copy_dir_files(&base, &unpinned);
        fs::write(
            unpinned.join("install.sh"),
            "#!/bin/sh\nVERSION='1.2.3'\nTAG='v1.2.3'\n",
        )
        .unwrap();
        let (inst_size, inst_sha) = sha256_and_size(&unpinned.join("install.sh")).unwrap();
        let mut manifest: Value = serde_json::from_str(
            &fs::read_to_string(unpinned.join("release-manifest.json")).unwrap(),
        )
        .unwrap();
        manifest["installer"]["size"] = Value::from(inst_size);
        manifest["installer"]["sha256"] = Value::String(inst_sha);
        fs::write(
            unpinned.join("release-manifest.json"),
            serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();
        write_sha256sums(&unpinned);
        let (code, _, stderr) = run_captured(
            &app,
            &default_repo_root(),
            &[
                "check-release",
                "--dist",
                &unpinned.to_string_lossy(),
                "--tag",
                "v1.2.3",
            ],
        );
        assert_eq!(code, 1);
        assert!(stderr.join("\n").contains("install.sh"), "{stderr:?}");

        // 4. Commit mismatch rejected.
        let (code, _, stderr) = run_captured(
            &app,
            &default_repo_root(),
            &[
                "check-release",
                "--dist",
                &base.to_string_lossy(),
                "--tag",
                "v1.2.3",
                "--commit",
                "deadbeef",
            ],
        );
        assert_eq!(code, 1);
        assert!(stderr.join("\n").contains("gitSha"), "{stderr:?}");
    }
}
