//! Real Git objects in an isolated package cache, without a network dependency.
#[path = "support/cache.rs"]
mod cache;

#[cfg(unix)]
#[path = "registry/targets.rs"]
mod targets;

use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.org",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit(dir: &Path) -> String {
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "fixture"]);
    git(dir, &["rev-parse", "HEAD"])
}

fn sha256(bytes: &[u8]) -> String {
    let mut hex = String::new();
    for b in Sha256::digest(bytes) {
        write!(hex, "{b:02x}").unwrap();
    }
    hex
}

fn read(path: &Path) -> toml::Table {
    fs::read_to_string(path).unwrap().parse().unwrap()
}

struct Project {
    _dir: tempfile::TempDir,
    app: PathBuf,
    registry: PathBuf,
    home: PathBuf,
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        let registry = dir.path().join("registry");
        let home = dir.path().join("home");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/platform");
        for file in [
            "spore.toml",
            "src/main.sp",
            "console/spore.toml",
            "console/src/bridge.sp",
            "console/src/cli.sp",
            "console/src/native.sp",
        ] {
            let path = app.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::copy(fixture.join(file), path).unwrap();
        }
        fs::create_dir(&registry).unwrap();
        git(&registry, &["init", "--template=", "-q"]);
        fs::write(registry.join("config.toml"), "format = 1").unwrap();
        Self {
            _dir: dir,
            app,
            registry,
            home,
        }
    }

    fn publish(&self, name: &str, version: &str, deps: &str, source: &str) -> PathBuf {
        let manifest = format!(
            "[package]\nname='{name}'\nversion='{version}'\ntype='package'\n[dependencies]\n{deps}\n"
        );
        let module = format!("src/{name}.sp");
        self.record(None, &[("spore.toml", &manifest), (&module, source)])
    }

    fn record(&self, directory: Option<&str>, files: &[(&str, &str)]) -> PathBuf {
        let package = tempfile::tempdir().unwrap();
        let repo = package.path();
        git(repo, &["init", "--template=", "-q"]);
        let root = repo.join(directory.unwrap_or_default());
        fs::create_dir_all(root.join("src")).unwrap();
        let mut bytes = if directory.is_some() {
            b"spore-tool-v1\0".to_vec()
        } else {
            b"spore-package-v1\0".to_vec()
        };
        for &(path, text) in files {
            fs::write(root.join(path), text).unwrap();
            for field in [path, text] {
                bytes.extend((field.len() as u64).to_be_bytes());
                bytes.extend(field.as_bytes());
            }
        }
        let manifest = read(&root.join("spore.toml"));
        let name = manifest["package"]["name"].as_str().unwrap();
        let version = manifest["package"]["version"].as_str().unwrap();
        let rev = commit(repo);
        let cache = self.home.join("git/github.com/example").join(name);
        fs::create_dir_all(&cache).unwrap();
        git(
            &cache,
            &["clone", "--bare", "--local", repo.to_str().unwrap(), &rev],
        );
        let kind = if directory.is_some() {
            "tools"
        } else {
            "packages"
        };
        let dir = self.registry.join(kind).join(name);
        fs::create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{version}.toml"));
        let mut metadata = toml::toml! {
            version = (version)
            git = (format!("https://github.com/example/{name}"))
            rev = (rev)
            sha256 = (sha256(&bytes))
        };
        if let Some(deps) = manifest.get("dependencies") {
            metadata.insert("dependencies".into(), deps.clone());
        }
        if let Some(directory) = directory {
            metadata.insert("directory".into(), directory.into());
        }
        fs::write(&record, toml::to_string(&metadata).unwrap()).unwrap();
        record
    }

    fn console(&self) -> PathBuf {
        self.record(
            None,
            &[
                (
                    "spore.toml",
                    include_str!("../../../examples/platform/console/spore.toml"),
                ),
                (
                    "src/bridge.sp",
                    include_str!("../../../examples/platform/console/src/bridge.sp"),
                ),
                (
                    "src/cli.sp",
                    include_str!("../../../examples/platform/console/src/cli.sp"),
                ),
                (
                    "src/native.sp",
                    include_str!("../../../examples/platform/console/src/native.sp"),
                ),
            ],
        )
    }

    fn tool(&self, version: &str, platform: &toml::Table, main: &str) -> PathBuf {
        let pin = platform["version"].as_str().unwrap();
        let lock = format!(
            "format=1\n[root]\nconsole='={pin}'\n[packages.console]\n{}",
            toml::to_string(platform).unwrap()
        );
        let manifest = format!(
            "[package]\nname='talk'\nversion='{version}'\ntype='application'\n[project]\nplatform='console'\ndefault-entry='app'\n[entries.app]\npath='main.sp'\nbinding='main'\n[dependencies]\nconsole='={pin}'\n"
        );
        self.record(
            Some("apps/talk"),
            &[
                ("spore.lock", &lock),
                ("spore.toml", &manifest),
                ("src/main.sp", main),
            ],
        )
    }

    fn register(&self, subject: &str, role: &str, fingerprint: &str) {
        fs::write(
            self.registry.join("publish.toml"),
            "format=1\nregistry='local'\n",
        )
        .unwrap();
        let path = self.registry.join(format!("publishers/{subject}.toml"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let rule = format!(
            "repository='example/console'\nrepository-id=12\nowner-id=34\n{role}\n[publish]\nkeys=['{fingerprint}']\n"
        );
        fs::write(path, rule).unwrap();
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_spore"));
        command
            .current_dir(&self.app)
            .env("SPORE_REGISTRY", &self.registry)
            .env("SPORE_HOME", &self.home);
        command
    }

    fn ok(&self, args: &[&str]) -> Vec<u8> {
        let out = self.command().args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        out.stdout
    }

    fn preview(&self, args: &[&str]) -> serde_json::Value {
        let args = [args, &["--dry-run", "--json"]].concat();
        serde_json::from_slice(&self.ok(&args)).unwrap()
    }

    fn reject(&self, args: &[&str], reason: &str) {
        let files = || ["spore.toml", "spore.lock"].map(|f| fs::read(self.app.join(f)).ok());
        let before = files();
        let out = self.command().args(args).output().unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(reason),
            "{args:?}: {out:?}"
        );
        assert_eq!(files(), before);
    }
}

#[test]
fn publication_preserves_the_compiler_requirement_in_the_signed_source() {
    let p = Project::new();
    p.register("packages/math", "type='package'", &"A".repeat(40));
    commit(&p.registry);
    let lib = p.app.join("math");
    fs::create_dir_all(lib.join("src")).unwrap();
    git(&lib, &["init", "--template=", "-q"]);
    fs::write(lib.join("src/number.sp"), "pub fn number() -> Int { 1 }\n").unwrap();
    let set_requirement = |req: &str| {
        fs::write(
            lib.join("spore.toml"),
            format!("[package]\nname=\"math\"\nversion=\"1.2.3\"\ntype=\"package\"\nrequires-spore=\"{req}\"\n"),
        )
        .unwrap();
        commit(&lib);
    };
    let preview = ["publish", "--dry-run", "math"];
    let status = || {
        let out = p
            .command()
            .args(["publish", "--status", "--json", "math"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    // Same committed bytes as the registry verifier's compatibility fixture.
    set_requirement(">=0.0.1-alpha.3");
    assert_eq!(
        status()["sha256"],
        "35b0a13b43a4703fc261406b8320fd80e2daddd7b41f08fcc162261968a25dfb"
    );
    set_requirement(concat!("=", env!("CARGO_PKG_VERSION")));
    p.ok(&preview);
    for req in ["0.x", "0.0.1-alpha.3+build", "invalid"] {
        set_requirement(req);
        p.reject(&preview, "requires-spore");
    }
    set_requirement(">=999.0.0");
    p.reject(&preview, "requires Spore");
    assert_eq!(status()["status"], "unpublished");
    assert!(git(&lib, &["tag", "--list"]).is_empty());
}

#[test]
fn locked_sources_still_check_the_installed_compiler() {
    let p = Project::new();
    let source = "pub fn number() -> Int { 1 }";
    p.publish("math", "1.2.3", "", source);
    commit(&p.registry);
    p.ok(&["add", "math@1"]);
    p.ok(&["fetch", "--locked"]);

    let pin = p.record(None, &[
        ("spore.toml", "[package]\nname='math'\nversion='1.2.4'\ntype='package'\nrequires-spore='>=999.0.0'\n"),
        ("src/math.sp", source),
    ]);
    commit(&p.registry);
    p.reject(&["update"], "requires Spore");
    let lockfile = p.app.join("spore.lock");
    let mut lock = read(&lockfile);
    lock["packages"]["math"] = read(&pin).into();
    fs::write(&lockfile, toml::to_string(&lock).unwrap()).unwrap();
    p.reject(&["fetch", "--locked"], "requires Spore");
}

#[test]
fn publication_needs_committed_authorization_and_an_exact_index_record() {
    let p = Project::new();
    let console = p.app.join("console");
    git(&console, &["init", "--template=", "-q"]);
    let rev = commit(&console);
    commit(&p.registry);
    p.register("packages/console", "type='platform'", &"A".repeat(40));
    p.reject(&["publish", "console"], "not enabled");
    commit(&p.registry);
    let inspect = |flag: &str, code| {
        let out = p
            .command()
            .args(["publish", flag, "--json", "console/spore.toml"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let preview = inspect("--dry-run", 0);
    assert_eq!(preview["status"], "preview");
    assert_eq!(preview["registry"], "local");
    assert_eq!(preview["rev"], rev);
    assert_eq!(preview["tag"], "spore/packages/console/v0.0.1-alpha.1");
    assert!(git(&console, &["tag", "--list"]).is_empty());
    git(
        &console,
        &[
            "-c",
            "tag.gpgsign=false",
            "tag",
            preview["tag"].as_str().unwrap(),
        ],
    );
    p.reject(&["publish", "console"], "signed annotated tag");
    let path = p.console();
    let mut record = read(&path);
    assert_eq!(preview["sha256"], record["sha256"].as_str().unwrap());
    record.insert("rev".into(), rev.into());
    fs::write(&path, toml::to_string(&record).unwrap()).unwrap();
    assert_eq!(inspect("--status", 3)["status"], "unpublished");
    commit(&p.registry);
    assert_eq!(inspect("--status", 0)["status"], "published");
    p.ok(&["publish", "console"]);
    fs::write(console.join("src/new.sp"), "static n = 42;\n").unwrap();
    p.reject(&["publish", "--dry-run", "console"], "commit");
    assert_eq!(inspect("--status", 0)["status"], "published");
    commit(&console);
    p.reject(&["publish", "console"], "immutable release");
}

struct SigningHome(tempfile::TempDir);

impl Drop for SigningHome {
    fn drop(&mut self) {
        let _ = Command::new("gpgconf")
            .env("GNUPGHOME", self.0.path())
            .args(["--kill", "gpg-agent"])
            .status();
    }
}

fn signer() -> (SigningHome, String) {
    let keys = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(keys.path(), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let keys = SigningHome(keys);
    let key = keys.run(
        Command::new("gpg"),
        keys.0.path(),
        &[
            "--batch",
            "--status-fd=1",
            "--passphrase",
            "",
            "--quick-generate-key",
            "Example <example@example.org>",
            "ed25519",
            "sign",
            "1d",
        ],
    );
    assert!(key.status.success(), "{key:?}");
    let status = String::from_utf8(key.stdout).unwrap();
    let fingerprint = status
        .lines()
        .find_map(|line| line.strip_prefix("[GNUPG:] KEY_CREATED P "))
        .unwrap();
    (keys, fingerprint.to_owned())
}

impl SigningHome {
    fn run(&self, mut cmd: Command, cwd: &Path, args: &[&str]) -> std::process::Output {
        cmd.current_dir(cwd)
            .env("HOME", self.0.path())
            .env("GNUPGHOME", self.0.path())
            .env("GIT_CONFIG_GLOBAL", self.0.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_COMMITTER_NAME", "Example")
            .env("GIT_COMMITTER_EMAIL", "example@example.org")
            .args(args)
            .output()
            .unwrap()
    }
}

#[test]
fn signed_publication_reuses_only_the_request_for_the_current_registration() {
    let p = Project::new();
    let console = p.app.join("console");
    git(&console, &["init", "--template=", "-q"]);
    let rev = commit(&console);
    let (keys, fingerprint) = signer();
    let run = |cmd, args: &[&str]| keys.run(cmd, &console, args);
    p.register("packages/console", "type='platform'", &fingerprint);
    let policy = commit(&p.registry);
    let rule = fs::read(p.registry.join("publishers/packages/console.toml")).unwrap();

    let submit = run(p.command(), &["publish", "--json"]);
    assert_eq!(submit.status.code(), Some(3), "{submit:?}");
    let request: serde_json::Value = serde_json::from_slice(&submit.stdout).unwrap();
    assert_eq!(request["status"], "pending");
    let tag = request["tag"].as_str().unwrap();
    let oid = git(&console, &["rev-parse", tag]);
    let verified = run(Command::new("git"), &["verify-tag", &oid]);
    assert!(verified.status.success(), "{verified:?}");
    assert_eq!(
        git(&console, &["rev-parse", &format!("{tag}^{{commit}}")]),
        rev
    );
    let object = git(&console, &["cat-file", "tag", &oid]);
    let (_, body) = object.split_once("\n\n").unwrap();
    assert_eq!(
        body.split_once("-----BEGIN PGP SIGNATURE-----").unwrap().0,
        format!(
            "spore-publish-v1\nregistry local\nregistration {}\nsource {}\n",
            sha256(&rule),
            request["sha256"].as_str().unwrap()
        )
    );

    // Preparing the same local tag again must not re-sign it.
    git(
        &console,
        &["config", "user.signingkey", "absent@example.org"],
    );
    let retry = run(p.command(), &["publish"]);
    assert_eq!(retry.status.code(), Some(3), "{retry:?}");
    assert_eq!(git(&console, &["rev-parse", tag]), oid);
    assert_eq!(git(&p.registry, &["rev-parse", "HEAD"]), policy);

    p.register("packages/console", "type='platform'", &"B".repeat(40));
    commit(&p.registry);
    let stale = run(p.command(), &["publish"]);
    assert_eq!(stale.status.code(), Some(1), "{stale:?}");
    assert!(String::from_utf8_lossy(&stale.stderr).contains("conflicting publication tag"));
    assert_eq!(git(&console, &["rev-parse", tag]), oid);

    let path = console.join("spore.toml");
    let mut manifest = read(&path);
    manifest["package"]["version"] = "1.0.0".into();
    fs::write(path, toml::to_string(&manifest).unwrap()).unwrap();
    commit(&console);
    git(&console, &["config", "user.signingkey", &fingerprint]);
    let revoked = run(p.command(), &["publish"]);
    assert_eq!(revoked.status.code(), Some(1), "{revoked:?}");
    assert!(String::from_utf8_lossy(&revoked.stderr).contains("not signed by a registered"));
}

#[cfg(unix)]
fn shim(bin: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join(name);
    fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
fn public_registry(p: &Project, bin: &Path) -> impl Fn() -> Command {
    git(&p.registry, &["branch", "-M", "main"]);
    shim(
        bin,
        "git",
        r#"
export PATH="$REAL_PATH" GIT_ALLOW_PROTOCOL=file
case "$1" in
  push) exec git -c "url.file://$HOME/source.git.pushInsteadOf=https://github.com/example/console" "$@" ;;
  remote) exec git "$@" ;;
  *) exec git -c "url.file://$REGISTRY.insteadOf=https://github.com/spore-lang/spore-registry" \
              -c "url.file://$HOME/source.git.insteadOf=https://github.com/example/console" "$@" ;;
esac"#,
    );
    let path = std::env::var_os("PATH").unwrap();
    move || {
        let mut cmd = p.command();
        cmd.env_remove("SPORE_REGISTRY")
            .env("HOME", bin)
            .env("REAL_PATH", &path)
            .env(
                "PATH",
                format!("{}:{}", bin.display(), path.to_string_lossy()),
            )
            .env("REGISTRY", &p.registry);
        cmd
    }
}

#[cfg(unix)]
const PUBLIC_SCOPE: &str = "format=1\nregistry='https://github.com/spore-lang/spore-registry'\n";

#[cfg(unix)]
#[test]
fn activation_switches_updates_and_tool_installs_together_without_fallback() {
    let p = Project::new();
    let bin = tempfile::tempdir().unwrap();
    p.publish("number", "1.0.0", "", "pub fn get() -> Int { 1 }");
    let seed = commit(&p.registry);
    let command = public_registry(&p, bin.path());
    let run = |args: &[&str]| {
        let out = command().args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        out.stdout
    };
    run(&["add", "number@1"]);
    let lock = p.app.join("spore.lock");
    let before = fs::read(&lock).unwrap();
    fs::write(p.registry.join("publish.toml"), PUBLIC_SCOPE).unwrap();
    commit(&p.registry);
    let missing = command().arg("update").output().unwrap();
    assert!(!missing.status.success(), "{missing:?}");
    assert_eq!(fs::read(&lock).unwrap(), before);

    git(&p.registry, &["switch", "-c", "index", &seed]);
    let next = read(&p.publish("number", "1.1.0", "", "pub fn get() -> Int { 2 }"));
    let console = read(&p.console());
    let echo = include_str!("../../../examples/platform/src/main.sp");
    p.tool("1.0.0", &console, echo);
    commit(&p.registry);
    git(&p.registry, &["switch", "main"]);
    let results = run(&["search", "talk", "--json"]);
    let results: Vec<serde_json::Value> = serde_json::from_slice(&results).unwrap();
    assert_eq!(results[0]["name"], "talk");
    run(&["install", "talk"]);
    assert_eq!(fs::read(&lock).unwrap(), before);
    run(&["update"]);
    let after = read(&lock);
    let pin = &after["packages"]["number"];
    for field in ["version", "git", "rev", "sha256"] {
        assert_eq!(pin[field], next[field]);
    }
    let offline = command()
        .env("PATH", "")
        .args(["x", "talk", "ok"])
        .output()
        .unwrap();
    assert!(offline.status.success(), "{offline:?}");
    assert_eq!(offline.stdout, b"ok");
}

#[cfg(unix)]
#[test]
fn public_publication_requires_a_receipt_then_the_exact_git_record() {
    let p = Project::new();
    let source = p.app.join("console");
    git(&source, &["init", "--template=", "-q"]);
    let rev = commit(&source);
    let (keys, fingerprint) = signer();
    git(&source, &["config", "user.signingkey", &fingerprint]);
    git(
        &source,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/console",
        ],
    );
    p.register("packages/console", "type='platform'", &fingerprint);
    fs::write(p.registry.join("publish.toml"), PUBLIC_SCOPE).unwrap();
    commit(&p.registry);
    let bin = keys.0.path();
    let command = public_registry(&p, bin);
    git(&p.registry, &["branch", "index"]);
    let remote = bin.join("source.git");
    git(bin, &["init", "--bare", "--template=", "-q", "source.git"]);
    shim(
        bin,
        "curl",
        r#"
tag=spore/packages/console/v0.0.1-alpha.1
oid=$(git --git-dir="$HOME/source.git" rev-parse "refs/tags/$tag")
method=GET
for arg in "$@"; do
  case "$arg" in
    https://*) url=$arg ;;
    @-) method=POST ;;
  esac
done
test "$url" = "https://registry.spore-lang.dev/v1/publish/$tag/$oid"
if test "$method" = POST; then
  tee "$HOME/proof" >/dev/null
  printf 'spore-submit-v1\nregistry https://github.com/spore-lang/spore-registry\ntag %s\nobject %s\n' "$tag" "$oid" | gpg --verify "$HOME/proof" -
  echo "$oid" >> "$HOME/log"
  case "$REPLY" in
    connect) exit 7 ;;
    timeout) exit 28 ;;
    wrong) oid=wrong ;;
    success|lost|disconnect|throttled) REPLY=accepted ;;
  esac
fi
case "$REPLY" in
  accepted|wrong) code=202; REPLY=accepted ;;
  rejected) code=422 ;;
  missing|lost) code=404; REPLY=unpublished ;;
  unavailable|failed) code=503 ;;
  throttled) code=503; REPLY=unavailable ;;
  disconnect) exit 7 ;;
  malformed) printf 'not JSON\n502'; exit 0 ;;
  mismatch) code=202; REPLY=indexed ;;
  success) git -C "$REGISTRY" update-ref refs/heads/index HEAD; code=200; REPLY=indexed ;;
  *) code=200 ;;
esac
printf '{"oid":"%s","status":"%s","message":"tag moved"}\n%s' "$oid" "$REPLY" "$code""#,
    );
    let publish = |checkout: &Path, args: &[&str], reply, code| {
        let mut cmd = command();
        cmd.env("REPLY", reply).args(["publish", "--json"]);
        let output = keys.run(cmd, checkout, args);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{args:?} {reply}: {output:?}"
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let run = |args: &[&str], reply, code| publish(&source, args, reply, code);
    let preview = run(&["--dry-run"], "", 0);
    let status = ["--status"];
    assert_eq!(run(&status, "", 3)["status"], "unpublished");
    assert!(!bin.join("log").exists());
    let failures = ["connect", "unavailable"];
    for fault in failures {
        let failed = run(&[], fault, 1);
        assert_eq!(failed["status"], "error", "{failed}");
        assert!(
            failed["message"]
                .as_str()
                .unwrap()
                .contains("retry `spore publish`")
        );
    }
    let oid = git(&remote, &["rev-parse", preview["tag"].as_str().unwrap()]);
    let unknown = [
        ("timeout", "interrupted"),
        ("wrong", "invalid registry receipt"),
        ("indexed", "no matching index record"),
        ("missing", "invalid registry receipt"),
        ("lost", "submission accepted"),
        ("disconnect", "submission accepted"),
        ("throttled", "registry status unavailable"),
    ];
    for (fault, reason) in unknown {
        let result = run(&[], fault, 1);
        assert_eq!(result["status"], "unknown", "{result}");
        assert_eq!(result["oid"], oid);
        let message = result["message"].as_str().unwrap();
        assert!(
            message.contains(reason) && message.contains("--status"),
            "{result}"
        );
    }
    let submissions = || fs::read_to_string(bin.join("log")).unwrap();
    let attempts = failures.len() + unknown.len();

    // A new CI job has only the source commit, not the previous job's tag.
    let fresh = bin.join("fresh");
    git(
        bin,
        &[
            "clone",
            "--depth=1",
            "--no-tags",
            &format!("file://{}", source.display()),
            "fresh",
        ],
    );
    git(
        &fresh,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/example/console",
        ],
    );
    git(&fresh, &["config", "user.signingkey", "absent@example.org"]);
    let before = git(&fresh, &["show-ref"]);
    let unavailable = bin.join("unavailable.git");
    fs::rename(&remote, &unavailable).unwrap();
    assert_eq!(publish(&fresh, &status, "", 1)["status"], "error");
    assert_eq!(publish(&fresh, &[], "", 1)["status"], "error");
    assert_eq!(git(&fresh, &["show-ref"]), before);
    fs::rename(unavailable, &remote).unwrap();
    let fetch_head = fresh.join(".git/FETCH_HEAD");
    fs::write(&fetch_head, b"previous fetch").unwrap();
    let receipt = publish(&fresh, &status, "accepted", 3);
    assert_eq!(receipt["status"], "accepted");
    assert_eq!(receipt["oid"], oid);
    assert_eq!(submissions(), format!("{oid}\n").repeat(attempts));
    let retry = publish(&fresh, &[], "timeout", 1);
    assert_eq!(retry["status"], "unknown", "{retry}");
    assert_eq!(retry["oid"], oid);
    assert_eq!(git(&fresh, &["show-ref"]), before);
    assert_eq!(fs::read(fetch_head).unwrap(), b"previous fetch");
    let attempts = attempts + 1;
    assert_eq!(submissions(), format!("{oid}\n").repeat(attempts));
    let reject_conflict = || {
        let error = publish(&fresh, &[], "", 1);
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("conflicting publication tag"),
            "{error}"
        );
    };
    let rule = p.registry.join("publishers/packages/console.toml");
    let original = fs::read_to_string(&rule).unwrap();
    fs::write(&rule, format!("{original}\n")).unwrap();
    commit(&p.registry);
    reject_conflict();
    fs::write(&rule, original).unwrap();
    commit(&p.registry);
    fs::write(fresh.join("README"), "new revision").unwrap();
    commit(&fresh);
    reject_conflict();
    assert!(git(&fresh, &["tag", "--list"]).is_empty());
    assert_eq!(
        git(&remote, &["rev-parse", preview["tag"].as_str().unwrap()]),
        oid
    );
    for fault in ["malformed", "mismatch", "failed"] {
        assert_eq!(run(&status, fault, 1)["status"], "unknown");
    }
    let busy = run(&status, "unavailable", 1);
    assert_eq!(busy["status"], "error");
    assert!(busy["message"].as_str().unwrap().contains("unavailable"));
    assert_eq!(run(&status, "missing", 3)["status"], "unpublished");
    assert_eq!(run(&status, "accepted", 3)["status"], "accepted");
    assert_eq!(run(&status, "rejected", 1)["status"], "rejected");
    let record = p.console();
    let mut pin = read(&record);
    pin.insert("rev".into(), rev.clone().into());
    fs::write(&record, toml::to_string(&pin).unwrap()).unwrap();
    commit(&p.registry);
    assert_eq!(run(&[], "success", 0)["status"], "published");
    assert_eq!(run(&[], "", 0)["status"], "published");

    let mut registration = read(&rule);
    registration["repository"] = "transferred/console".into();
    registration["owner-id"] = 56.into();
    fs::write(&rule, toml::to_string(&registration).unwrap()).unwrap();
    commit(&p.registry);
    let published = run(&status, "", 0);
    assert_eq!(published["status"], "published");
    assert_eq!(published["git"], preview["git"]);
    assert_eq!(published["rev"], preview["rev"]);
    assert_eq!(run(&["--dry-run"], "", 1)["status"], "error");
    fs::remove_file(rule).unwrap();
    commit(&p.registry);
    assert_eq!(run(&status, "", 0), published);
    assert_eq!(run(&[], "", 1)["status"], "error");
    assert_eq!(submissions(), format!("{oid}\n").repeat(attempts + 1));

    fs::write(source.join("README"), "same package bytes, new revision").unwrap();
    commit(&source);
    assert!(
        run(&status, "", 1)["message"]
            .as_str()
            .unwrap()
            .contains("immutable release")
    );
    git(&source, &["switch", "--detach", &rev]);
    git(&p.registry, &["switch", "index"]);
    pin.insert("yanked".into(), true.into());
    fs::write(record, toml::to_string(&pin).unwrap()).unwrap();
    commit(&p.registry);
    assert!(
        run(&status, "", 1)["message"]
            .as_str()
            .unwrap()
            .contains("withdrawn release")
    );
}

#[test]
fn tool_publication_checks_the_registered_directory_entry_and_active_pins() {
    let p = Project::new();
    let platform = p.console();
    p.register(
        "tools/echo",
        "type='application'\ndirectory='apps/echo'",
        &"A".repeat(40),
    );
    commit(&p.registry);
    git(&p.app, &["init", "--template=", "-q"]);
    let tool = p.app.join("apps/echo");
    fs::create_dir_all(tool.join("src")).unwrap();
    fs::copy(p.app.join("src/main.sp"), tool.join("src/main.sp")).unwrap();
    let manifest = fs::read_to_string(p.app.join("spore.toml"))
        .unwrap()
        .replace("{ path = \"console\" }", "'=0.0.1-alpha.1'");
    fs::write(tool.join("spore.toml"), &manifest).unwrap();
    commit(&p.app);
    p.reject(&["publish", "--dry-run"], "publisher registration");
    let preview = ["publish", "--dry-run", "apps/echo"];
    p.reject(&preview, "missing committed spore.lock");
    p.ok(&["fetch", "apps/echo"]);
    commit(&p.app);
    p.ok(&preview);
    assert!(git(&p.app, &["tag", "--list"]).is_empty());
    let mut pin = read(&platform);
    pin.insert("yanked".into(), true.into());
    fs::write(&platform, toml::to_string(&pin).unwrap()).unwrap();
    commit(&p.registry);
    p.reject(&preview, "not an active registry release");
    fs::write(
        tool.join("spore.toml"),
        manifest.replace("main.sp", "absent.sp"),
    )
    .unwrap();
    commit(&p.app);
    p.reject(&preview, "application entry file");
    fs::write(
        tool.join("spore.toml"),
        manifest.replace("=0.0.1-alpha.1", "0.x"),
    )
    .unwrap();
    commit(&p.app);
    p.reject(&preview, "unsupported registry requirement");
}

#[test]
fn inline_scripts_lock_separately_and_forward_every_flag_after_the_file() {
    let p = Project::new();
    let version = read(&p.console())["version"].as_str().unwrap().to_owned();
    commit(&p.registry);
    let script = "scripts/echo.sp";
    let dir = p.app.join("scripts");
    fs::create_dir(&dir).unwrap();
    let header = format!(
        "#!/usr/bin/env -S spore run --script\n# /// script\n# requires-spore = '>={}'\n# platform = 'console'\n# [dependencies]\n# console = '={version}'\n# ///\n",
        env!("CARGO_PKG_VERSION")
    );
    let source = format!(
        "{header}{}",
        include_str!("../../../examples/platform/src/main.sp")
    );
    fs::write(p.app.join(script), source.replace('\n', "\r\n")).unwrap();
    fs::write(p.app.join("spore.lock"), "unrelated").unwrap();
    let lock = dir.join("echo.sp.lock");
    p.reject(&["run", "--script", script, "hello"], "echo.sp.lock");
    p.reject(&["fetch", "--locked", "--script", script], "echo.sp.lock");
    assert!(!lock.exists());
    assert_eq!(
        p.ok(&["sync", "--dry-run", script]),
        format!("Would update {script}.lock:\n  console: - -> {version}\n").as_bytes()
    );
    for cmd in ["sync", "update"] {
        assert_eq!(
            p.preview(&[cmd, "--script", script])["changes"][0]["to"],
            version
        );
    }
    assert!(!lock.exists());
    assert!(!p.home.join("registry").exists());
    p.ok(&["fetch", "--script", script]);
    let pins = fs::read(&lock).unwrap();
    assert_eq!(
        read(&lock)["packages"]["console"]["version"].as_str(),
        Some(version.as_str())
    );
    let offline = |args: &[&str]| {
        p.command()
            .env("PATH", "")
            .env("SPORE_REGISTRY", "unused")
            .envs(cache::env(&p.home, ""))
            .args(args)
            .output()
            .unwrap()
    };
    for arg in [
        "你好 world",
        "--help",
        "--json",
        "--allow-argv-read",
        "--allow-argv-exec=0,:::",
        "--fetch",
        "--script",
        "--interpret",
        "--",
        "",
    ] {
        let out = offline(&["run", "--script", script, arg]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, arg.as_bytes());
    }
    assert_eq!(
        offline(&["run", "--interpret", "--script", script, "--interpret"]).stdout,
        b"--interpret"
    );
    assert_eq!(offline(&["run", script, "--", "auto"]).stdout, b"auto");
    assert!(offline(&["check", script]).status.success());
    let why = offline(&["why", "--script", "console", script, "--json"]);
    assert!(why.status.success(), "{why:?}");
    let why_json: serde_json::Value = serde_json::from_slice(&why.stdout).unwrap();
    assert_eq!(why_json["name"], "console");
    assert_eq!(why_json["version"], version);
    for cmd in ["add", "remove"] {
        let err = offline(&[cmd, "console", script]);
        assert!(!err.status.success());
        assert!(
            String::from_utf8_lossy(&err.stderr).contains("[dependencies]"),
            "{err:?}"
        );
    }
    assert_eq!(
        offline(&["r", "--script", script, "--help"]).stdout,
        b"--help"
    );
    assert_eq!(offline(&["run", "--script", script]).status.code(), Some(2));
    assert!(
        !offline(&["run", script, "--script", "--", "hello"])
            .status
            .success()
    );
    let built = offline(&["build", script]);
    assert!(built.status.success(), "{built:?}");
    let out = Command::new(
        p.app
            .join(format!("target/echo{}", std::env::consts::EXE_SUFFIX)),
    )
    .arg("native")
    .output()
    .unwrap();
    assert_eq!(out.stdout, b"native");
    fs::write(&lock, "format = 999").unwrap();
    let broken = offline(&["run", "--script", script, "hello"]);
    assert!(!broken.status.success() && broken.stdout.is_empty());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("echo.sp.lock"));
    fs::write(&lock, &pins).unwrap();
    fs::remove_dir_all(p.home.join("registry")).unwrap();
    let out = offline(&["run", "--script", script, "hello"]);
    assert!(!out.status.success());
    assert!(!p.home.join("registry").exists());
    let out = p
        .command()
        .env("SPORE_REGISTRY", "unused")
        .args(["fetch", "--locked", "--script", script])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    fs::write(
        p.app.join(script),
        source.replace("console = '=", "console = '>="),
    )
    .unwrap();
    p.reject(&["run", "--script", script, "hello"], "spore sync --script");
    p.reject(&["fetch", "--locked", "--script", script], "echo.sp.lock");
    p.reject(&["sync", "--locked", "--script", script], "echo.sp.lock");
    assert_eq!(
        p.ok(&["sync", "--dry-run", script]),
        format!("Would update {script}.lock without changing registry versions\n").as_bytes()
    );
    assert_eq!(fs::read(&lock).unwrap(), pins);
    for args in [&["sync", script][..], &["update", "--script", script]] {
        fs::write(&lock, &pins).unwrap();
        assert_eq!(
            p.preview(args),
            serde_json::json!({"lock_changed":true,"changes":[]})
        );
        assert_eq!(fs::read(&lock).unwrap(), pins);
        p.ok(args);
        assert_eq!(
            read(&lock)["root"]["console"].as_str().unwrap(),
            format!(">={version}")
        );
    }
    assert_eq!(
        offline(&["run", "--script", script, "hello"]).stdout,
        b"hello"
    );
    #[cfg(unix)]
    {
        fs::remove_file(&lock).unwrap();
        std::os::unix::fs::symlink(p.app.join("spore.lock"), lock).unwrap();
        p.reject(&["update", "--script", script], "regular file");
    }
    assert_eq!(fs::read(p.app.join("spore.lock")).unwrap(), b"unrelated");
}

#[test]
fn tools_keep_their_own_lock_and_forward_flags_without_granting_them() {
    let p = Project::new();
    let platform = read(&p.console());
    let echo = include_str!("../../../examples/platform/src/main.sp");
    let active = p.tool("0.1.10", &platform, echo);
    p.tool(
        "0.1.2",
        &platform,
        &echo.replace("=> echo(text)", "=> echo(\"older\")"),
    );
    p.tool("0.2.0-rc.1", &platform, "invalid");
    commit(&p.registry);
    p.reject(&["add", "talk"], "no compatible");
    p.reject(&["x", "--fetch", "console"], "no active registry tool");
    p.reject(&["x", "talk", "--fetch"], "no prepared tool");
    p.reject(&["x", "talk@latest"], "requires --fetch");
    p.reject(&["x", "--fetch", "talk@0.1"], "exact tool version");
    let unrelated = p.app.join("spore.lock");
    fs::write(&unrelated, "not the tool's lock").unwrap();
    fs::create_dir(p.app.join("talk")).unwrap();
    fs::write(p.app.join("talk/spore.toml"), "not the tool").unwrap();
    let out = p
        .command()
        .args(["x", "--fetch", "talk@latest", "--allow-argv-read"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"--allow-argv-read");
    let older = p
        .command()
        .args(["x", "--fetch", "talk@0.1.2", "hello"])
        .output()
        .unwrap();
    assert!(older.status.success(), "{older:?}");
    assert_eq!(older.stdout, b"older");
    let offline = |name: &str| {
        p.command()
            .env("PATH", "")
            .env("SPORE_REGISTRY", "unused")
            .envs(cache::env(&p.home, "report = true"))
            .args(["x", name, "--help"])
            .output()
            .unwrap()
    };
    assert_eq!(offline("talk").stdout, b"--help");
    let pinned = offline("talk@0.1.10");
    assert_eq!(pinned.stdout, b"--help", "{pinned:?}");
    #[cfg(unix)]
    assert!(String::from_utf8_lossy(&pinned.stderr).contains("hit project"));
    assert_eq!(offline("talk@0.1.2").stdout, b"older");
    assert_eq!(
        p.command()
            .args(["x", "talk"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    let mut record = read(&active);
    let snapshot = p
        .home
        .join("registry/sha256")
        .join(record["sha256"].as_str().unwrap())
        .join("sources");
    let original = fs::read(&snapshot).unwrap();
    let mut data: serde_json::Value = serde_json::from_slice(&original).unwrap();
    data["lock"] = "".into();
    fs::write(&snapshot, serde_json::to_vec(&data).unwrap()).unwrap();
    let damaged = offline("talk");
    assert!(!damaged.status.success() && damaged.stdout.is_empty());
    assert!(String::from_utf8_lossy(&damaged.stderr).contains("spore install talk@0.1.10"));
    p.reject(&["x", "talk", "--fetch"], "spore install talk@0.1.10");
    p.ok(&["install", "talk@0.1.10"]);
    assert_eq!(fs::read(&snapshot).unwrap(), original);
    record.insert("yanked".into(), true.into());
    fs::write(active, toml::to_string(&record).unwrap()).unwrap();
    commit(&p.registry);
    p.reject(&["x", "--fetch", "talk@0.1.10"], "no active");
    p.reject(
        &[
            "x",
            "--fetch",
            "--allow-argv-exec",
            "1,:::",
            "talk",
            "updated",
        ],
        "no compatible provider",
    );
    assert_eq!(offline("talk").stdout, b"--help");
    p.ok(&["x", "--fetch", "talk", "updated"]);
    assert_eq!(offline("talk").stdout, b"older");
    assert_eq!(
        fs::read_to_string(unrelated).unwrap(),
        "not the tool's lock"
    );
}

#[test]
fn search_uses_only_active_pins_from_the_committed_catalog() {
    let p = Project::new();
    let platform = read(&p.console());
    let package = p.publish("talk", "1.0.0", "console='=0.0.1-alpha.1'", "");
    p.publish("talk", "2.0.0-beta.1", "", "");
    let withdrawn = p.publish("talker", "1.0.0", "", "");
    let mut entry = read(&withdrawn);
    entry.insert("yanked".into(), true.into());
    fs::write(withdrawn, toml::to_string(&entry).unwrap()).unwrap();
    p.tool("0.1.0-alpha.2", &platform, "invalid");
    let tool = p.tool("0.1.0-alpha.10", &platform, "invalid");
    commit(&p.registry);
    let pin = |path: &Path, kind: &str| {
        let mut value = serde_json::to_value(read(path)).unwrap();
        value["name"] = "talk".into();
        value["kind"] = kind.into();
        value
    };
    let expected = [pin(&package, "package"), pin(&tool, "tool")];
    fs::write(package, "uncommitted").unwrap();
    let empty = tempfile::tempdir().unwrap();
    let search = |query: &str| {
        let output = p
            .command()
            .current_dir(empty.path())
            .env("SPORE_HOME", empty.path())
            .args(["search", query, "--json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout).unwrap()
    };
    assert_eq!(search("ALk"), expected);
    assert!(search("none").is_empty());
    let all = p.command().args(["search", "--json"]).output().unwrap();
    assert!(all.status.success(), "{all:?}");
    let all = serde_json::from_slice::<Vec<serde_json::Value>>(&all.stdout).unwrap();
    assert_eq!(all[0]["name"], "console");
    assert_eq!(&all[1..], expected);
    assert_eq!(fs::read_dir(empty.path()).unwrap().count(), 0);
}

#[test]
fn install_builds_without_running_and_only_promotes_a_successful_default() {
    let p = Project::new();
    let platform = read(&p.console());
    let echo = include_str!("../../../examples/platform/src/main.sp");
    let loud = echo.replace("cli.Exit.Usage {}", "echo(\"EXECUTED\")");
    p.tool("1.0.0", &platform, &loud);
    p.tool("0.9.0", &platform, echo);
    p.tool("2.0.0-rc.1", &platform, "invalid");
    commit(&p.registry);
    let lock = p.app.join("spore.lock");
    fs::write(&lock, "unrelated").unwrap();
    let installed = p.command().args(["install", "talk"]).output().unwrap();
    assert!(installed.status.success(), "{installed:?}");
    let stdout = String::from_utf8(installed.stdout).unwrap();
    assert!(
        stdout.contains("talk@1.0.0") && !stdout.contains("EXECUTED"),
        "{stdout}"
    );
    p.ok(&["install", "talk@0.9.0"]);
    p.tool("1.0.1", &platform, "invalid");
    commit(&p.registry);
    p.reject(&["install", "talk"], "apps/talk/src/main.sp");
    p.reject(&["x", "talk@1.0.1"], "no prepared");
    p.reject(&["install", "./talk"], "invalid registry name");
    p.reject(
        &["install", "talk", "--allow-argv-read"],
        "--allow-argv-read",
    );
    let offline = |args: &[&str]| {
        let output = p
            .command()
            .env("PATH", "")
            .env("SPORE_REGISTRY", "unused")
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        output.stdout
    };
    assert_eq!(offline(&["x", "talk"]), b"EXECUTED");
    assert_eq!(offline(&["x", "talk@0.9.0", "offline"]), b"offline");
    assert_eq!(fs::read(lock).unwrap(), b"unrelated");
}

#[test]
fn uninstall_exact_preserves_other_versions_and_never_promotes_a_default() {
    let p = Project::new();
    p.reject(&["uninstall", "talk"], "no prepared tool");
    assert!(!p.home.exists());
    let platform = read(&p.console());
    let echo = include_str!("../../../examples/platform/src/main.sp");
    p.tool("1.0.0", &platform, echo);
    p.tool("2.0.0-rc.1", &platform, echo);
    commit(&p.registry);
    p.ok(&["install", "talk"]);
    p.ok(&["x", "--fetch", "talk@2.0.0-rc.1", "hello"]);
    p.reject(&["uninstall", "./talk"], "invalid registry name");
    for target in ["talk@latest", "talk@1", "talk@1.0.0+build", "talk@../talk"] {
        p.reject(&["uninstall", target], "exact tool version");
    }
    p.reject(&["uninstall", "talk@0.1.0"], "no prepared tool");
    p.ok(&["uninstall", "talk@2.0.0-rc.1"]);
    p.reject(&["x", "talk@2.0.0-rc.1"], "no prepared tool");
    assert_eq!(p.ok(&["x", "talk", "default"]), b"default");

    p.ok(&["install", "talk@2.0.0-rc.1"]);
    p.ok(&["uninstall", "talk@1.0.0"]);
    p.reject(&["x", "talk"], "no prepared tool");
    p.reject(&["x", "talk@1.0.0"], "no prepared tool");
    assert_eq!(p.ok(&["x", "talk@2.0.0-rc.1", "kept"]), b"kept");
    p.ok(&["install", "talk@1.0.0"]);
    p.reject(&["x", "talk"], "no prepared tool");
    p.ok(&["uninstall", "talk@1.0.0"]);
    p.ok(&["uninstall", "talk"]);
    p.reject(&["x", "talk@2.0.0-rc.1"], "no prepared tool");
}

#[test]
fn uninstall_by_name_only_removes_tool_state_even_without_sources_or_git() {
    let p = Project::new();
    let platform = read(&p.console());
    let echo = include_str!("../../../examples/platform/src/main.sp");
    let tool = read(&p.tool("1.0.0", &platform, echo));
    p.tool("0.9.0", &platform, echo);
    commit(&p.registry);
    p.ok(&["install", "talk"]);
    p.ok(&["install", "talk@0.9.0"]);
    let dir = p.home.join("tools/talk");
    let note = dir.join("notes.toml");
    fs::write(&note, "keep").unwrap();
    let lock = p.app.join("spore.lock");
    fs::write(&lock, "unrelated").unwrap();
    let sources = p.home.join("registry/sha256");
    let shared = sources
        .join(platform["sha256"].as_str().unwrap())
        .join("sources");
    let before = fs::read(&shared).unwrap();
    fs::remove_file(
        sources
            .join(tool["sha256"].as_str().unwrap())
            .join("sources"),
    )
    .unwrap();
    let out = p
        .command()
        .env("PATH", "")
        .env("SPORE_REGISTRY", "unused")
        .args(["uninstall", "talk"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"uninstalled talk\n");
    for target in ["talk", "talk@0.9.0", "talk@1.0.0"] {
        p.reject(&["x", target], "no prepared tool");
    }
    p.reject(&["uninstall", "talk"], "no prepared tool");
    assert!(!dir.join("current").exists());
    assert_eq!(fs::read(note).unwrap(), b"keep");
    assert_eq!(fs::read(lock).unwrap(), b"unrelated");
    assert_eq!(fs::read(shared).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn uninstall_validates_receipts_before_removing_any_files() {
    use std::os::unix::fs::symlink;
    let p = Project::new();
    let platform = read(&p.console());
    p.tool(
        "1.0.0",
        &platform,
        include_str!("../../../examples/platform/src/main.sp"),
    );
    commit(&p.registry);
    let tools = p.home.join("tools");
    symlink(&p.app, &tools).unwrap();
    p.reject(&["install", "talk"], "expected a directory");
    assert!(!p.app.join("talk").exists());
    fs::remove_file(&tools).unwrap();
    p.ok(&["install", "talk"]);
    let dir = tools.join("talk");
    symlink(&dir, tools.join("other")).unwrap();
    p.reject(&["uninstall", "other"], "directory");
    let receipt = dir.join("1.0.0.toml");
    let bad = dir.join("2.0.0.toml");
    symlink(&receipt, &bad).unwrap();
    p.reject(&["uninstall", "talk"], "regular file");
    fs::remove_file(&bad).unwrap();
    fs::write(&bad, "not a receipt").unwrap();
    p.reject(&["uninstall", "talk"], "invalid tool receipt");
    fs::copy(&receipt, &bad).unwrap();
    p.reject(&["uninstall", "talk"], "invalid tool receipt");
    assert_eq!(fs::read(&bad).unwrap(), fs::read(receipt).unwrap());
    assert_eq!(p.ok(&["x", "talk", "kept"]), b"kept");
}

#[test]
fn uninstall_a_target_receipt_offline_without_removing_another_version() {
    let p = Project::new();
    let dir = p.home.join("tools/talk");
    fs::create_dir_all(&dir).unwrap();
    let receipt = |version: &str| {
        let text = format!(
            r#"[tool]
version = "{version}"
git = "https://github.com/example/talk"
rev = "{rev}"
sha256 = "{source}"
[tool.archive]
name = "talk"
role = "tool"
sha256 = "{archive}"
size = 100
sibling = false
[tool.archive.descriptor]
entry = "cli/main.sp"
platform = {{name="console", version="=1.0.0"}}
[packages]
"#,
            rev = "a".repeat(40),
            source = "b".repeat(64),
            archive = "c".repeat(64)
        );
        let path = dir.join(format!("{version}.toml"));
        fs::write(&path, text).unwrap();
        path
    };
    let older = receipt("1.0.0");
    let newer = receipt("1.1.0");
    fs::write(dir.join("current"), "1.1.0").unwrap();
    fs::remove_dir_all(&p.registry).unwrap();
    p.ok(&["uninstall", "talk@1.0.0"]);
    assert!(!older.exists() && newer.exists());
    assert_eq!(fs::read_to_string(dir.join("current")).unwrap(), "1.1.0");
    p.ok(&["uninstall", "talk"]);
    assert!(!newer.exists() && !dir.join("current").exists());
}

#[test]
fn tools_without_an_active_stable_release_remember_the_newest_prerelease() {
    let p = Project::new();
    let platform = read(&p.console());
    let echo = include_str!("../../../examples/platform/src/main.sp");
    let stable = p.tool("1.0.0", &platform, echo);
    let mut withdrawn = read(&stable);
    withdrawn.insert("yanked".into(), true.into());
    fs::write(stable, toml::to_string(&withdrawn).unwrap()).unwrap();
    p.tool("0.0.1-alpha.2", &platform, echo);
    p.tool("0.0.1-alpha.10", &platform, echo);
    commit(&p.registry);

    for target in ["talk", "talk@latest"] {
        p.ok(&["x", "--fetch", target, "hello"]);
        p.ok(&["x", "--fetch", "talk@0.0.1-alpha.2", "hello"]);
        let out = p
            .command()
            .env("PATH", "")
            .args(["x", "talk", "offline"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"offline");
        assert!(String::from_utf8_lossy(&out.stderr).contains("talk@0.0.1-alpha.10 "));
    }
}

#[test]
fn tool_fetch_rejects_unreviewed_pins_and_failed_checks_before_selecting_a_default() {
    let p = Project::new();
    let platform = read(&p.console());
    let echo = include_str!("../../../examples/platform/src/main.sp");
    p.tool("1.0.0", &platform, echo);
    commit(&p.registry);
    p.ok(&["x", "--fetch", "talk", "ok"]);
    p.tool("1.0.1", &platform, "fn main() -> Int { false }");
    commit(&p.registry);
    p.reject(&["x", "--fetch", "talk", "bad"], "apps/talk/src/main.sp");
    p.reject(&["x", "talk@1.0.1"], "no prepared");
    let mut wrong = platform.clone();
    wrong["rev"] = "0".repeat(40).into();
    let record = p.tool("1.0.2", &wrong, echo);
    commit(&p.registry);
    p.reject(
        &["x", "--fetch", "talk", "bad"],
        "not an active registry release",
    );
    let mut invalid = read(&record);
    invalid["directory"] = "../local".into();
    fs::write(record, toml::to_string(&invalid).unwrap()).unwrap();
    commit(&p.registry);
    p.reject(&["x", "--fetch", "talk", "bad"], "invalid tool directory");
    p.ok(&["x", "talk", "still works"]);
    p.publish("answer", "1.2.0", "", "pub fn get() -> Int { 42 }");
    commit(&p.registry);
    p.ok(&["add", "answer"]);
}

#[test]
fn add_locks_transitive_sources_and_only_update_moves_them() {
    let p = Project::new();
    let first = p.publish("number", "0.1.0", "", "pub fn get() -> Int { 42 }");
    p.publish(
        "answer",
        "1.0.0",
        "number='0.1'",
        "import number; pub fn get() -> Int { number.get() }",
    );
    commit(&p.registry);
    p.ok(&["add", "answer"]);
    let file = p.app.join("spore.lock");
    let lock = fs::read(&file).unwrap();
    assert_eq!(
        read(&file)["packages"]["number"]["version"].as_str(),
        Some("0.1.0")
    );
    assert_eq!(
        read(&p.app.join("spore.toml"))["dependencies"]["answer"].as_str(),
        Some("1.0.0")
    );
    fs::write(
        p.app.join("src/laws.sp"),
        "import answer; fn test_value() -> Bool { answer.get() == 42 }",
    )
    .unwrap();
    let mut record = read(&first);
    record.insert("yanked".into(), true.into());
    fs::write(&first, toml::to_string(&record).unwrap()).unwrap();
    commit(&p.registry);
    p.reject(&["update"], "number");
    p.publish("number", "0.1.2", "", "pub fn get() -> Int { 43 }");
    p.publish("number", "0.1.10", "", "pub fn get() -> Int { 44 }");
    p.publish("number", "0.1.11-alpha.1", "", "pub fn get() -> Int { 45 }");
    commit(&p.registry);
    let store = p.home.join("registry");
    fs::rename(&store, p.home.join("old-store")).unwrap();
    assert_eq!(
        p.preview(&["update"]),
        serde_json::json!({"lock_changed": true,"changes":[{"name":"number", "from":"0.1.0", "to":"0.1.10"}]})
    );
    assert_eq!(fs::read(&file).unwrap(), lock);
    assert!(!store.exists());
    let mut locked = p.command();
    let out = locked
        .env("SPORE_REGISTRY", "must-not-read-index")
        .args(["fetch", "--locked"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fs::read(&file).unwrap(), lock);
    for verb in ["check", "test", "build", "run"] {
        let mut cmd = p.command();
        cmd.env("PATH", "")
            .env("SPORE_REGISTRY", "unused")
            .arg(verb);
        if verb == "run" {
            cmd.args(["--", "offline"]);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{verb}: {out:?}");
        if verb == "run" {
            assert_eq!(out.stdout, b"offline");
        }
    }
    let snapshot = store
        .join("sha256")
        .join(record["sha256"].as_str().unwrap())
        .join("sources");
    let mut data: serde_json::Value =
        serde_json::from_slice(&fs::read(&snapshot).unwrap()).unwrap();
    data["sources"][0][1] = "pub fn get() -> Int { 0 }".into();
    fs::write(&snapshot, serde_json::to_vec(&data).unwrap()).unwrap();
    p.reject(&["check"], "corrupt");
    p.ok(&["fetch"]);
    p.ok(&["test"]);
    p.ok(&["update"]);
    assert_eq!(
        read(&file)["packages"]["number"]["version"].as_str(),
        Some("0.1.10")
    );
    p.reject(&["test"], "laws.test_value");
    p.reject(&["add", "number@=0.2.0"], "no compatible");
    p.reject(&["add", "console"], "already a direct dependency");
}

#[test]
fn sync_reconciles_project_and_path_requirements_without_upgrading_other_pins() {
    let p = Project::new();
    p.publish("number", "1.0.0", "", "");
    p.publish("extra", "1.0.0", "", "");
    p.publish("answer", "1.0.0", "number='1'\nextra='1'", "");
    commit(&p.registry);
    let manifest = p.app.join("spore.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    let lock = p.app.join("spore.lock");
    p.ok(&["sync", "--locked"]);
    assert!(!lock.exists());
    fs::write(&manifest, format!("{original}\nanswer='1'\n")).unwrap();
    p.reject(&["sync", "--locked"], "missing spore.lock");
    p.reject(&["sync", "--locked", "--dry-run"], "missing spore.lock");
    for cmd in ["sync", "update"] {
        let invalid = p.command().args([cmd, "--json"]).output().unwrap();
        assert!(!invalid.status.success());
        let error: serde_json::Value = serde_json::from_slice(&invalid.stdout).unwrap();
        assert_eq!(error["status"], "error");
        assert_eq!(
            error["message"],
            format!("--json requires --dry-run for {cmd}")
        );
    }
    assert!(!lock.exists());
    assert!(!p.home.join("registry").exists());
    p.ok(&["sync", "spore.toml"]);
    let first = read(&lock);
    assert!(first["packages"].get("extra").is_some());

    p.publish("number", "1.1.0", "", "");
    p.publish("answer", "2.0.0", "number='1'", "");
    commit(&p.registry);
    let edited = format!("{original}\nanswer='2'\n");
    fs::write(&manifest, &edited).unwrap();
    p.reject(&["fetch"], "spore.lock");
    p.reject(&["sync", "--locked"], "spore.lock");
    let before = fs::read(&lock).unwrap();
    let store = p.home.join("registry");
    fs::rename(&store, p.home.join("old-store")).unwrap();
    assert_eq!(
        p.ok(&["sync", "--dry-run"]),
        b"Would update spore.lock:\n  answer: 1.0.0 -> 2.0.0\n  extra: 1.0.0 -> -\n"
    );
    assert_eq!(
        p.preview(&["sync", "spore.toml"]),
        serde_json::json!({"lock_changed":true,"changes":[
            {"name":"answer", "from":"1.0.0", "to":"2.0.0"},
            {"name":"extra", "from":"1.0.0", "to":null}
        ]})
    );
    assert_eq!(fs::read(&lock).unwrap(), before);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), edited);
    assert!(!store.exists());
    p.ok(&["sync"]);
    let second = read(&lock);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), edited);
    assert_eq!(
        second["packages"]["answer"]["version"].as_str(),
        Some("2.0.0")
    );
    assert_eq!(second["packages"]["number"], first["packages"]["number"]);
    assert!(second["packages"].get("extra").is_none());
    assert_eq!(
        p.ok(&["why", "number"]),
        b"number@1.0.0\n  answer -> number (1)\n  echo -> answer (2)\n"
    );

    let local = p.app.join("console/spore.toml");
    let console = fs::read_to_string(&local).unwrap();
    let require = |req| {
        fs::write(
            &local,
            format!("{console}\n[dependencies]\nnumber='{req}'\n"),
        )
        .unwrap();
    };
    require("2");
    p.reject(&["sync"], "no compatible");
    require("1.1");
    p.ok(&["sync"]);
    let third = read(&lock);
    assert_eq!(third["inputs"]["console"]["number"].as_str(), Some("1.1"));
    assert_eq!(
        third["packages"]["number"]["version"].as_str(),
        Some("1.1.0")
    );
    p.ok(&["check"]);

    fs::write(&local, console).unwrap();
    fs::write(&manifest, original).unwrap();
    p.reject(&["sync", "--locked"], "spore.lock");
    p.ok(&["sync"]);
    assert!(read(&lock)["packages"].as_table().unwrap().is_empty());
    p.ok(&["sync", "--locked"]);
}

#[test]
fn sync_restores_a_matching_lock_without_reading_the_index_or_rewriting_it() {
    let mut p = Project::new();
    p.publish("number", "1.0.0", "", "");
    commit(&p.registry);
    p.ok(&["add", "number@1"]);
    let file = p.app.join("spore.lock");
    let lock = format!("# reviewed\n{}", fs::read_to_string(&file).unwrap());
    fs::write(&file, &lock).unwrap();
    p.registry = "must-not-read-index".into();
    assert_eq!(p.ok(&["sync", "--dry-run"]), b"No dependency changes\n");
    let store = p.home.join("registry");
    for args in [&["sync"][..], &["sync", "--locked"]] {
        fs::remove_dir_all(&store).unwrap();
        assert_eq!(
            p.preview(args),
            serde_json::json!({"lock_changed":false,"changes":[]})
        );
        assert!(!store.exists());
        p.ok(args);
        assert_eq!(fs::read_to_string(&file).unwrap(), lock);
        p.ok(&["check"]);
    }
    let mut broken = read(&file);
    broken["packages"] = toml::Table::new().into();
    fs::write(&file, toml::to_string(&broken).unwrap()).unwrap();
    p.reject(&["sync", "--dry-run"], "invalid spore.lock");
    p.reject(&["sync"], "invalid spore.lock");
}

#[test]
fn resolve_diamonds_and_reject_cycles_and_source_conflicts() {
    let p = Project::new();
    for v in ["1.0.0", "1.1.0"] {
        p.publish("atom", v, "", "pub fn get() -> Int { 1 }");
    }
    p.publish("both", "1.0.0", "atom='1'\nright='1'", "");
    p.publish("right", "1.0.0", "atom='=1.0.0'", "");
    p.publish("left", "1.0.0", "both='1'\natom='=1.1.0'", "");
    p.publish("cycle", "1.0.0", "other='1'", "");
    p.publish("other", "1.0.0", "cycle='1'", "");
    p.publish("collision", "1.0.0", "console='1'", "");
    commit(&p.registry);
    p.reject(&["add", "cycle"], "cyclic");
    p.reject(&["add", "collision"], "conflicting sources");
    p.reject(&["add", "left"], "no compatible");
    p.ok(&["add", "both@1"]);
    let lock = read(&p.app.join("spore.lock"));
    assert_eq!(lock["packages"]["atom"]["version"].as_str(), Some("1.0.0"));
    assert_eq!(lock["packages"].as_table().unwrap().len(), 3);
    let why = p
        .command()
        .env("PATH", "")
        .env("SPORE_HOME", p.app.join("empty"))
        .args(["why", "atom", "--json"])
        .output()
        .unwrap();
    assert!(why.status.success(), "{why:?}");
    let report: serde_json::Value = serde_json::from_slice(&why.stdout).unwrap();
    assert_eq!(report["version"], "1.0.0");
    let edges = report["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 4);
    for (from, to, requirement) in [
        ("echo", "both", "1"),
        ("both", "atom", "1"),
        ("both", "right", "1"),
        ("right", "atom", "=1.0.0"),
    ] {
        assert!(
            edges.contains(&serde_json::json!({"from":from,"to":to,"requirement":requirement}))
        );
    }
    p.reject(&["why", "left"], "not a dependency");
}

#[test]
fn remove_keeps_shared_pins_until_the_last_reference_is_gone() {
    let p = Project::new();
    p.publish("number", "1.0.0", "", "");
    p.publish("answer", "1.0.0", "number='1'", "");
    commit(&p.registry);
    let manifest = p.app.join("spore.toml");
    let lock = p.app.join("spore.lock");
    let original = fs::read_to_string(&manifest).unwrap();
    let keep = format!("{original}\nanswer = '1' # keep this comment\n");
    fs::write(&manifest, format!("{keep}number = '1'\n")).unwrap();
    p.ok(&["sync"]);
    let first = read(&lock);
    let number = first["packages"]["number"]["sha256"].as_str().unwrap();
    let cached = p.home.join("registry/sha256").join(number).join("sources");
    let sources = fs::read(&cached).unwrap();
    p.publish("number", "1.1.0", "", "");
    commit(&p.registry);

    p.ok(&["remove", "number", "spore.toml"]);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), keep);
    let second = read(&lock);
    assert!(second["root"].get("number").is_none());
    assert_eq!(second["packages"], first["packages"]);
    p.ok(&["sync", "--locked"]);
    p.reject(&["remove", "number"], "not a direct dependency");
    p.reject(&["remove", "console"], "platform");

    let reviewed = format!("# reviewed\n{}", fs::read_to_string(&lock).unwrap());
    fs::write(&lock, &reviewed).unwrap();
    fs::write(&manifest, format!("{keep}stale = '1'\n")).unwrap();
    p.ok(&["remove", "stale"]);
    assert_eq!(fs::read_to_string(&lock).unwrap(), reviewed);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), keep);

    p.ok(&["remove", "answer"]);
    let last = read(&lock);
    assert!(last["packages"].as_table().unwrap().is_empty());
    assert_eq!(last["root"], read(&manifest)["dependencies"]);
    assert_eq!(fs::read(&cached).unwrap(), sources);
    p.ok(&["sync", "--locked"]);
    p.ok(&["check"]);
}

#[test]
fn remove_skips_discarded_sources_and_does_not_create_an_unneeded_lock() {
    let p = Project::new();
    let manifest = p.app.join("spore.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    let missing = format!("{original}\n[dependencies.old]\npath = 'no-longer-here'\n");
    fs::write(&manifest, &missing).unwrap();
    p.reject(&["remove", "unknown"], "not a direct dependency");
    p.reject(&["remove", "old@1"], "not a direct dependency");
    p.ok(&["remove", "old", "."]);
    assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
    assert!(!p.app.join("spore.lock").exists());
    p.ok(&["check"]);
}

#[test]
fn git_and_path_inputs_share_the_registry_graph_but_never_change_source_kind() {
    let p = Project::new();
    p.publish("item", "1.0.0", "", "pub fn value() -> Int { 7 }");
    let wrapper = p.publish(
        "wrapper",
        "1.0.0",
        "item='1'",
        "import item; pub fn get() -> Int { item.value() }",
    );
    let mut git = read(&wrapper);
    git.retain(|k, _| matches!(k, "git" | "rev"));
    fs::remove_file(wrapper).unwrap();
    commit(&p.registry);
    let manifest = p.app.join("spore.toml");
    let mut project = read(&manifest);
    project["dependencies"]
        .as_table_mut()
        .unwrap()
        .insert("wrapper".into(), git.into());
    fs::write(&manifest, toml::to_string(&project).unwrap()).unwrap();
    fs::write(
        p.app.join("src/test.sp"),
        "import wrapper; fn test_get() -> Bool { wrapper.get() == 7 }",
    )
    .unwrap();
    p.ok(&["fetch"]);
    let lock = read(&p.app.join("spore.lock"));
    assert_eq!(lock["inputs"]["wrapper"]["item"].as_str(), Some("1"));
    assert_eq!(lock["root"]["console"]["path"].as_str(), Some("console"));
    let out = p.command().env("PATH", "").arg("test").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    p.reject(&["add", "item@1.0.0-01"], "invalid requirement");
    let local = p.app.join("item");
    fs::create_dir_all(local.join("src")).unwrap();
    fs::write(
        local.join("spore.toml"),
        "[package]\nname='item'\nversion='1.0.0'\ntype='package'",
    )
    .unwrap();
    project["dependencies"]
        .as_table_mut()
        .unwrap()
        .insert("item".into(), toml::toml! {path = "item"}.into());
    fs::write(manifest, toml::to_string(&project).unwrap()).unwrap();
    p.reject(&["update"], "conflicting sources");
    p.ok(&["remove", "wrapper"]);
    let lock = read(&p.app.join("spore.lock"));
    assert!(lock["inputs"].get("wrapper").is_none());
    assert!(lock["packages"].as_table().unwrap().is_empty());
    assert_eq!(lock["root"]["item"]["path"].as_str(), Some("item"));
    p.ok(&["sync", "--locked"]);
}

#[cfg(unix)]
#[test]
fn never_follow_project_or_index_links_when_updating() {
    use std::os::unix::fs::symlink;
    let p = Project::new();
    let entry = p.publish("thing", "1.0.0", "", "");
    let file = p.registry.join("regular");
    fs::rename(&entry, &file).unwrap();
    symlink("../../regular", &entry).unwrap();
    commit(&p.registry);
    p.reject(&["add", "thing"], "expected regular file");
    symlink(&file, p.app.join("spore.lock")).unwrap();
    p.reject(&["update"], "expected a regular file");
}

#[test]
fn reject_inconsistent_sources_and_locks_without_rewriting_project_files() {
    let p = Project::new();
    let path = p.publish("math", "1.0.0", "", "pub fn one() -> Int { 1 }");
    let correct = read(&path);
    let mut bad = correct.clone();
    bad["sha256"] = "a".repeat(64).into();
    fs::write(&path, toml::to_string(&bad).unwrap()).unwrap();
    commit(&p.registry);
    p.reject(&["add", "math"], "SHA-256 mismatch");
    let mut wrong = correct.clone();
    wrong["dependencies"]
        .as_table_mut()
        .unwrap()
        .insert("extra".into(), "1".into());
    p.publish("extra", "1.0.0", "", "");
    fs::write(&path, toml::to_string(&wrong).unwrap()).unwrap();
    commit(&p.registry);
    p.reject(&["add", "math"], "metadata does not match");
    fs::write(&path, toml::to_string(&correct).unwrap()).unwrap();
    commit(&p.registry);
    let manifest = p.app.join("spore.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("{original}\nmath='1'\n")).unwrap();
    p.reject(&["check"], "missing spore.lock");
    p.reject(&["fetch", "--locked"], "missing spore.lock");
    p.ok(&["fetch"]);
    fs::write(&path, toml::to_string(&bad).unwrap()).unwrap();
    commit(&p.registry);
    p.reject(&["update"], "immutable");
    fs::write(&manifest, format!("{original}\nmath='2'\n")).unwrap();
    p.reject(&["fetch"], "invalid spore.lock");
    p.reject(&["sync"], "immutable");
    fs::write(&manifest, format!("{original}\nmath='1'\nextra='1'\n")).unwrap();
    p.reject(&["remove", "math"], "immutable");
    let lock = p.app.join("spore.lock");
    fs::write(&lock, "format=99\n[root]\n[packages]").unwrap();
    p.reject(&["update"], "unsupported spore.lock");
    p.reject(&["sync"], "unsupported spore.lock");
    p.reject(&["remove", "extra"], "unsupported spore.lock");
}

#[test]
fn target_tool_locks_its_own_library_and_checks_the_project_offline() {
    let p = Project::new();
    let pf = read(&p.console());
    p.register(
        "packages/talk",
        "targets=['library','tool']",
        &"A".repeat(40),
    );
    commit(&p.registry);
    let dir = p.app.join("cmd");
    fs::create_dir(&dir).unwrap();
    let main = include_str!("../../../examples/platform/src/main.sp")
        .replace("import cli;", "import cli;\nimport talk;")
        .replace("echo(text)", "echo(talk.identity(text))");
    fs::write(dir.join("main.sp"), main).unwrap();
    fs::remove_file(p.app.join("src/main.sp")).unwrap();
    fs::write(
        p.app.join("src/talk.sp"),
        "pub fn identity(s: Str) -> Str { s }\n",
    )
    .unwrap();
    fs::write(p.app.join("spore.toml"),"[package]\nname='talk'\nversion='1.0.0'\n[library]\npath='src'\nexposes=['talk']\n[tool]\nentry='cmd/main.sp'\nplatform={name='console',version='=0.0.1-alpha.1'}\n").unwrap();
    p.reject(&["sync", "--locked"], "missing locked tool root");
    p.ok(&["sync"]);
    let path = p.app.join("spore.lock");
    let lock = read(&path);
    assert_eq!(lock["format"].as_integer(), Some(2));
    let pins = &lock["roots"]["tool"]["packages"];
    assert_eq!(pins["talk"]["version"].as_str(), Some("1.0.0"));
    assert!(
        pins["talk"]["library"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );
    assert_eq!(
        pins["console"]["platform"].as_str().unwrap(),
        format!("spore-package-v1:sha256:{}", pf["sha256"].as_str().unwrap())
    );
    p.ok(&["sync", "--locked"]);
    git(&p.app, &["init", "--template=", "-q"]);
    commit(&p.app);
    let signed = p.preview(&["publish"]);
    assert_eq!(signed["tag"], "spore/packages/talk/v1.0.0");
    fs::rename(&p.registry, p.registry.with_file_name("offline")).unwrap();
    p.ok(&["check", "."]);
    assert_eq!(p.ok(&["run", ".", "--", "ok"]), b"ok");
    fs::write(
        p.app.join("src/talk.sp"),
        "pub fn identity(s: Str) -> Str { s }\n# edit\n",
    )
    .unwrap();
    p.reject(&["check", "."], "changed same-release target");
    assert_eq!(read(&path), lock);
    fs::rename(p.registry.with_file_name("offline"), &p.registry).unwrap();
    commit(&p.app);
    p.reject(&["publish", "--dry-run"], "stale same-release tool pin");
}
