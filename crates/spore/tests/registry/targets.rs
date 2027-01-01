//! Exercise the complete v2 catalog and its three independent archives.
use super::*;
use std::collections::BTreeMap;

const HEADER: &str = "[package]\nname='talk'\nversion='1.0.0'\n";
const LIB: &str = "[library]\npath='src'\nexposes=['talk']\n";
const HOST: &str = "[platform]
path='pf'
contract-module='bridge'
adapter-function='connect'
host-module='native'
exposes=['cli']
target='spore-console-v1'
";
const CLI: &str = "[tool]\nentry='cmd/main.sp'\nplatform={name='talk',version='=1.0.0'}\n";

// The manifest is projected onto one target. Its digest covers logical source
// bytes and canonical JSON, independently of the system tar implementation.
fn archive(
    p: &Project,
    version: &str,
    manifest: &str,
    sources: &[&str],
    targets: &mut toml::Table,
) -> PathBuf {
    let mut data: toml::Table = manifest.parse().unwrap();
    let (role, descriptor) = data.iter_mut().next().unwrap();
    let stem = format!("talk-{version}-{role}");
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().join(&stem);
    fs::create_dir(&dir).unwrap();
    let mut files = BTreeMap::new();
    let canonical = |value: &toml::Value| {
        let mut data = serde_json::to_value(value).unwrap();
        data.sort_all_objects();
        data.to_string()
    };
    files.insert("target.json", canonical(descriptor));
    fs::write(
        dir.join("spore.toml"),
        format!("[package]\nname='talk'\nversion='{version}'\n{manifest}"),
    )
    .unwrap();
    let out = scratch.path().join("target.tar.gz");
    let mut tar = Command::new("tar");
    tar.current_dir(scratch.path())
        .env("COPYFILE_DISABLE", "1")
        .args(["-czf", "target.tar.gz", "--format=ustar"])
        .arg(format!("{stem}/spore.toml"));
    for &name in sources {
        let source = fs::read_to_string(p.app.join(name)).unwrap();
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &source).unwrap();
        tar.arg(format!("{stem}/{name}"));
        files.insert(name, source);
    }
    if role == "tool" {
        let lock = read(&p.app.join("spore.lock"));
        let root = &lock["roots"]["tool"];
        files.insert("tool.lock.json", canonical(root));
        fs::write(
            dir.join("spore.lock"),
            toml::to_string(&toml::toml! {
                format="0.2"
                [roots]
                tool = (root.clone())
            })
            .unwrap(),
        )
        .unwrap();
        tar.arg(format!("{stem}/spore.lock"));
    }
    let result = tar.output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let bytes = fs::read(out).unwrap();
    let hash = sha256(&bytes);
    let dest = p.registry.join("v0.2/archives").join(&hash);
    fs::create_dir_all(&dest).unwrap();
    let path = dest.join(format!("{stem}.tar.gz"));
    fs::write(&path, &bytes).unwrap();
    let mut contents = format!("spore-{role}-v0.2\0").into_bytes();
    for (name, source) in files {
        for field in [name, &source] {
            contents.extend((field.len() as u64).to_be_bytes());
            contents.extend(field.as_bytes());
        }
    }
    let table = descriptor.as_table_mut().unwrap();
    table.insert("sha256".into(), sha256(&contents).into());
    table.insert("archive-sha256".into(), hash.into());
    table.insert("archive-size".into(), (bytes.len() as i64).into());
    targets.insert(role.clone(), descriptor.clone());
    path
}

fn release(p: &Project, version: &str, targets: toml::Table, rev: &str, checksum: &str) {
    let dir = p.registry.join("releases/talk");
    fs::create_dir_all(&dir).unwrap();
    let record = toml::toml! {
        format = "0.2"
        version = (version)
        git = "https://github.com/example/console"
        rev = (rev)
        sha256 = (checksum)
        targets = (targets)
    };
    fs::write(
        dir.join(format!("{version}.toml")),
        toml::to_string(&record).unwrap(),
    )
    .unwrap();
    commit(&p.registry);
}

#[test]
fn one_release_serves_a_library_platform_and_tool_without_cross_installing() {
    let p = Project::new();
    p.register(
        "packages/talk",
        "targets=['library','platform','tool']",
        "cd-release.yml",
    );
    commit(&p.registry);
    let src = p.app.join("src");
    fs::create_dir(p.app.join("cmd")).unwrap();
    let app = fs::read_to_string(src.join("main.sp")).unwrap();
    fs::remove_file(src.join("main.sp")).unwrap();
    fs::write(
        src.join("talk.sp"),
        "pub fn identity(text: Str) -> Str { text }\n",
    )
    .unwrap();
    let main = app
        .replace("import cli;", "import cli;\nimport talk;")
        .replace("echo(text)", "echo(talk.identity(text))");
    fs::write(p.app.join("cmd/main.sp"), &main).unwrap();
    fs::rename(p.app.join("console/src"), p.app.join("pf")).unwrap();
    fs::write(
        p.app.join("spore.toml"),
        format!("{HEADER}{LIB}{HOST}{CLI}"),
    )
    .unwrap();
    p.ok(&["sync"]);
    p.ok(&["sync", "--locked"]);
    assert_eq!(p.ok(&["run", ".", "--", "local"]), b"local");
    git(&p.app, &["init", "--template=", "-q"]);
    commit(&p.app);
    let preview = p.preview(&["publish"]);
    let mut targets = toml::Table::new();
    let library = archive(&p, "1.0.0", LIB, &["src/talk.sp"], &mut targets);
    let platform = archive(
        &p,
        "1.0.0",
        HOST,
        &["pf/bridge.sp", "pf/cli.sp", "pf/native.sp"],
        &mut targets,
    );
    let tool = archive(&p, "1.0.0", CLI, &["cmd/main.sp"], &mut targets);
    release(
        &p,
        "1.0.0",
        targets,
        preview["rev"].as_str().unwrap(),
        preview["sha256"].as_str().unwrap(),
    );
    let search = String::from_utf8(p.ok(&["search", "talk"])).unwrap();
    for kind in ["library", "tool", "platform"] {
        assert!(search.contains(&format!("{kind} talk@1.0.0")), "{search}");
    }

    // Use an unrelated local console and make both unrequested archives unavailable.
    let client = Project::new();
    fs::write(client.app.join("src/main.sp"), main).unwrap();
    let manifest = client.app.join("spore.toml");
    fs::write(
        &manifest,
        format!(
            "{}\ntalk='=1.0.0'\n",
            fs::read_to_string(&manifest).unwrap()
        ),
    )
    .unwrap();
    let kept = [platform, tool].map(|path| {
        let data = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        (path, data)
    });
    let project = client.app.to_str().unwrap();
    p.ok(&["sync", project]);
    p.ok(&["sync", "--locked", project]);
    assert_eq!(p.ok(&["run", project, "--", "library"]), b"library");
    let archives = p.home.join("registry/archives");
    assert_eq!(fs::read_dir(&archives).unwrap().count(), 1);
    let cached = archives
        .join(library.parent().unwrap().file_name().unwrap())
        .join("target.tar.gz");
    fs::write(&cached, b"corrupt").unwrap();
    p.reject(&["check", project], "missing or corrupt");
    // A locked recovery contacts only the exact content URL. A failed response
    // must not replace the cache, even after supplying a partial body.
    let bin = tempfile::tempdir().unwrap();
    shim(
        bin.path(),
        "curl",
        r#"
for url do :; done
test "$url" = "$EXPECTED"
if test "$FAIL" = yes; then printf partial; exit 1; fi
exec /bin/cat "$BODY"
"#,
    );
    let download = |fail: &str| {
        p.command()
            .env_remove("SPORE_REGISTRY")
            .env("PATH", bin.path())
            .env("BODY", &library)
            .env(
                "EXPECTED",
                format!(
                    "https://registry.spore-lang.dev/{}",
                    library.strip_prefix(&p.registry).unwrap().display()
                ),
            )
            .env("FAIL", fail)
            .args(["sync", "--locked", project])
            .output()
            .unwrap()
    };
    let failed = download("yes");
    assert!(
        !failed.status.success()
            && String::from_utf8_lossy(&failed.stderr).contains("archive download failed"),
        "{failed:?}"
    );
    assert_eq!(fs::read(&cached).unwrap(), b"corrupt");
    let restored = download("no");
    assert!(restored.status.success(), "{restored:?}");
    assert_eq!(fs::read(&cached).unwrap(), fs::read(library).unwrap());

    for (path, bytes) in kept {
        fs::write(path, bytes).unwrap();
    }
    p.ok(&["install", "talk"]);
    assert_eq!(fs::read_dir(archives).unwrap().count(), 3);
    fs::rename(&p.registry, p.registry.with_file_name("offline")).unwrap();
    assert_eq!(p.ok(&["x", "talk", "installed"]), b"installed");
    p.ok(&["uninstall", "talk@1.0.0"]);
    p.reject(&["x", "talk"], "no prepared tool");
    assert_eq!(p.ok(&["run", project, "--", "retained"]), b"retained");
}

// Only sources in the target archive are visible to this unrelated tool.
// The registry contains both roles even when the tool requests one indirectly.
fn consumer(dep: &str) -> Project {
    let p = Project::new();
    let app = fs::read_to_string(p.app.join("src/main.sp")).unwrap();
    fs::create_dir(p.app.join("cmd")).unwrap();
    fs::write(
        p.app.join("cmd/main.sp"),
        app.replace("import cli;", &format!("import cli;\nimport {dep};"))
            .replace("echo(text)", &format!("echo({dep}.identity(text))")),
    )
    .unwrap();
    fs::write(
        p.app.join("spore.toml"),
        format!("[package]\nname='client'\nversion='1.0.0'\n[tool]\nentry='cmd/main.sp'\nplatform={{name='talk',version='1'}}\ndependencies={{{dep}='1'}}\n")
    ).unwrap();
    fs::rename(p.app.join("console/src"), p.app.join("pf")).unwrap();
    fs::write(
        p.app.join("src/talk.sp"),
        "pub fn identity(text: Str) -> Str { text }\n",
    )
    .unwrap();
    p
}

fn publish_pair(p: &Project, version: &str) {
    let mut targets = toml::Table::new();
    archive(p, version, LIB, &["src/talk.sp"], &mut targets);
    archive(
        p,
        version,
        HOST,
        &["pf/bridge.sp", "pf/cli.sp", "pf/native.sp"],
        &mut targets,
    );
    release(p, version, targets, &"a".repeat(40), &"c".repeat(64));
}

#[test]
fn sync_keeps_both_roles_of_an_external_package_until_update() {
    let p = consumer("talk");
    publish_pair(&p, "1.0.0");
    p.ok(&["sync"]);
    let path = p.app.join("spore.lock");
    let original = fs::read(&path).unwrap();
    let lock = read(&path);
    let pins = lock["roots"]["tool"]["packages"].as_table().unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins["talk"]["version"].as_str(), Some("1.0.0"));
    assert_ne!(pins["talk"]["library"], pins["talk"]["platform"]);
    publish_pair(&p, "1.1.0");
    p.ok(&["sync"]);
    assert_eq!(
        read(&path)["roots"]["tool"]["packages"]["talk"]["version"].as_str(),
        Some("1.0.0")
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    p.ok(&["update"]);
    assert_eq!(
        read(&path)["roots"]["tool"]["packages"]["talk"]["version"].as_str(),
        Some("1.1.0")
    );
    p.ok(&["sync", "--locked"]);
    assert_eq!(p.ok(&["run", ".", "--", "new"]), b"new");
}

#[test]
fn reject_same_version_drift_in_either_role_without_changing_the_lock() {
    for (role, file) in [("platform", "pf/native.sp"), ("library", "src/talk.sp")] {
        let p = consumer("talk");
        publish_pair(&p, "1.0.0");
        p.ok(&["sync"]);
        let path = p.app.join("spore.lock");
        let lock = fs::read(&path).unwrap();
        let src = p.app.join(file);
        let original = fs::read_to_string(&src).unwrap();
        fs::write(&src, format!("{original}\n# changed {role}\n")).unwrap();
        publish_pair(&p, "1.0.0");
        p.reject(
            &["sync", "--locked"],
            &format!("missing or invalid pin talk@1.0.0/{role}"),
        );
        for cmd in ["sync", "update"] {
            p.reject(&[cmd], "registry changed immutable target talk");
        }
        assert_eq!(fs::read(&path).unwrap(), lock);
        assert_eq!(p.ok(&["run", ".", "--", "cached"]), b"cached");
    }
}

#[test]
fn a_transitive_library_cannot_be_replaced_by_the_platform_with_its_name() {
    let p = consumer("via");
    p.publish(
        "via",
        "1.0.0",
        "talk='1'",
        "import talk;\npub fn identity(text: Str) -> Str { talk.identity(text) }\n",
    );
    publish_pair(&p, "1.0.0");
    p.ok(&["sync"]);
    let lock = read(&p.app.join("spore.lock"));
    let pins = &lock["roots"]["tool"]["packages"]["talk"];
    assert_ne!(pins["library"], pins["platform"]);
    p.ok(&["sync", "--locked"]);
    assert_eq!(p.ok(&["run", ".", "--", "indirect"]), b"indirect");
}

#[test]
fn sync_takes_local_siblings_from_the_worktree_even_if_the_catalog_has_that_version() {
    let p = consumer("talk");
    publish_pair(&p, "1.0.0");
    fs::remove_file(p.app.join("src/main.sp")).unwrap();
    fs::write(
        p.app.join("spore.toml"),
        format!("{HEADER}{LIB}{HOST}{CLI}"),
    )
    .unwrap();
    fs::write(
        p.app.join("src/talk.sp"),
        "pub fn identity(text: Str) -> Str { \"local\" }\n",
    )
    .unwrap();
    p.ok(&["sync"]);
    p.ok(&["sync"]);
    assert_eq!(p.ok(&["run", ".", "--", "registry"]), b"local");
}

#[test]
fn reject_invalid_target_boundaries_before_creating_a_lock() {
    let p = Project::new();
    for (target, reason) in [
        (
            "[library]\npath='src'\nexposes=['a','a']",
            "invalid exports",
        ),
        ("[library]\npath='../src'", "invalid target path"),
        ("[library]\npath='src'\nextra=true", "unknown library field"),
        (
            "[library]\npath='src'\ndependencies={talk='1'}",
            "self dependency",
        ),
        ("[tool]\nentry='cmd/main.sp'", "expected a tool platform"),
        (
            "[tool]\nentry='cmd/main.txt'\nplatform={name='console',version='1.0.0'}",
            "invalid tool entry",
        ),
        (
            "[tool]\nentry='cmd/main.sp'\nplatform={name='talk',version='1.0.0'}",
            "undeclared sibling platform",
        ),
        (
            "[library]\npath='src'\n[tool]\nentry='src/main.sp'",
            "shared target directory",
        ),
    ] {
        fs::write(p.app.join("spore.toml"), format!("{HEADER}{target}\n")).unwrap();
        p.reject(&["sync"], reason);
        assert!(!p.app.join("spore.lock").exists());
    }
}

#[test]
fn a_worker_requires_an_explicit_digest_for_the_selected_platform_archive() {
    use std::os::unix::fs::PermissionsExt;
    let p = Project::new();
    let dir = p.app.join("pf");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("bridge.sp"),"type Exports { pub field run: () ~> Int; }\nfn connect(app: () ~> Int) -> Exports { Exports { run: app } }\n").unwrap();
    fs::write(
        dir.join("native.sp"),
        "pub extern fn write(text: Str) ~> Bool;\npub extern fn greeting() ~> Str;\n",
    )
    .unwrap();
    fs::write(
        dir.join("cli.sp"),
        "import native;\npub fn hello() ~> Bool { native.write(native.greeting()) }\n",
    )
    .unwrap();
    fs::write(p.app.join("src/main.sp"),"import cli;\nfn exit(ok: Bool) -> Int { if ok { 0 } else { 1 } }\nfn main() ~> Int { exit(cli.hello()) }\n").unwrap();
    let manifest = p.app.join("spore.toml");
    let text = fs::read_to_string(&manifest)
        .unwrap()
        .replace("platform = \"console\"", "platform = \"talk\"")
        .replace("console = { path = \"console\" }", "talk = \"=1.0.0\"");
    // Publish the same entry as a tool, with the upstream platform pin.
    let platform = HOST.replace("spore-console-v1", "tiny-console-v2");
    fs::create_dir(p.app.join("cmd")).unwrap();
    fs::copy(p.app.join("src/main.sp"), p.app.join("cmd/main.sp")).unwrap();
    fs::write(&manifest, format!("{HEADER}{platform}{CLI}")).unwrap();
    commit(&p.registry);
    p.ok(&["sync"]);
    let mut targets = toml::Table::new();
    archive(&p, "1.0.0", CLI, &["cmd/main.sp"], &mut targets);
    archive(
        &p,
        "1.0.0",
        &platform,
        &["pf/bridge.sp", "pf/cli.sp", "pf/native.sp"],
        &mut targets,
    );
    let archive = targets["platform"]["archive-sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    release(&p, "1.0.0", targets, &"a".repeat(40), &"c".repeat(64));

    // The consumer selects its own worker. No launch authority is in the tool.
    fs::remove_file(p.app.join("spore.lock")).unwrap();
    fs::write(manifest, text).unwrap();
    p.ok(&["sync"]);

    let worker = p.app.join("host");
    fs::create_dir(&worker).unwrap();
    let descriptor = |digest: &str| {
        let data = serde_json::json!({
            "package":"talk","version":"1.0.0","archive":digest,
            "protocol":"tiny-console-v2","read":"greeting","write":"write",
            "arch":std::env::consts::ARCH, "os":std::env::consts::OS,
            "executable":"worker","args":[],"runtime":"sh","libraries":[]
        });
        fs::write(worker.join("worker.json"), data.to_string()).unwrap();
    };
    let exe = worker.join("worker");
    // The test server accepts exactly G, Wok, Q. Print the write payload.
    fs::write(
        &exe,
        r#"#!/bin/sh
set -eu
PATH=/usr/bin:/bin
recv() { dd bs=1 count="$1" 2>/dev/null; }
printf '\000\000\000\074pf-worker/1 tiny-console-v2 greeting:()->Str write:Str->Bool' >&0
[ "$(recv 5 | tail -c 1)" = G ]
printf '\000\000\000\002ok' >&0
[ "$(recv 5 | tail -c 1)" = W ]
recv 2
printf '\000\000\000\001\001' >&0
[ "$(recv 5 | tail -c 1)" = Q ]
"#,
    )
    .unwrap();
    fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
    let install = |file: &str| {
        let out = p.ok(&["host", "pack", "host", "-o", file]);
        let digest = std::str::from_utf8(&out).unwrap().trim();
        p.reject(
            &["host", "install", file, "--sha256", &"0".repeat(64)],
            "SHA-256 mismatch",
        );
        p.ok(&["host", "install", "--sha256", digest, file]);
        format!("sha256:{digest}")
    };
    descriptor(&"0".repeat(64));
    let wrong = install("wrong.tar.gz");
    p.reject(&["run", "--host", &wrong, "."], "does not match");
    descriptor(&archive);
    let host = install("right.tar.gz");
    let bin = tempfile::tempdir().unwrap();
    shim(
        bin.path(),
        "curl",
        r#"
for url do :; done
test "$url" = https://example.invalid/trusted.tar.gz
exec /bin/cat right.tar.gz
"#,
    );
    let installed = p
        .command()
        .env("PATH", bin.path())
        .args([
            "host",
            "install",
            "https://example.invalid/trusted.tar.gz",
            "--sha256",
            host.strip_prefix("sha256:").unwrap(),
        ])
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
    p.reject(&["run", "."], "no compatible provider");
    let audit: serde_json::Value =
        serde_json::from_slice(&p.ok(&["audit", "--host", &host, "--json", "."])).unwrap();
    assert_eq!(audit["required_capabilities"][0], "process.unsandboxed");
    assert!(audit["provider_source"].as_str().unwrap().contains(&host));
    assert_eq!(p.ok(&["run", "--host", &host, "."]), b"ok");
    assert_eq!(p.ok(&["run", "--interpret", "--host", &host, "."]), b"ok");
    p.reject(
        &["run", "--allow-terminal", "--host", &host, "."],
        "permissions are unavailable",
    );
    p.reject(
        &[
            "run",
            "--interpret",
            "--allow-terminal",
            "--host",
            &host,
            ".",
        ],
        "permissions are unavailable",
    );
    p.ok(&["install", "--host", &host, "talk"]);
    fs::rename(&p.registry, p.registry.with_file_name("offline")).unwrap();
    assert_eq!(p.ok(&["x", "--host", &host, "talk"]), b"ok");
    p.reject(&["x", "talk", "--host", &host], "no compatible provider");
    let cached = p
        .home
        .join("hosts")
        .join(format!("{}.tar.gz", host.trim_start_matches("sha256:")));
    fs::write(cached, b"corrupt").unwrap();
    p.reject(&["run", "--host", &host, "."], "SHA-256 mismatch");
}
