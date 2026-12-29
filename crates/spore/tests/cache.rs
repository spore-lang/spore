#![cfg(unix)]

#[path = "support/cache.rs"]
mod cache;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::SystemTime,
};

fn compiler(root: &Path, options: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sporec"));
    cmd.current_dir(root).envs(cache::env(root, options));
    cmd
}

fn run(cmd: &mut Command) -> Output {
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{cmd:?}: {out:?}");
    out
}

#[test]
fn unchanged_callers_are_relocated_in_the_new_module() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (tree, n, expr, expected, hits) in [
        ("a", 23, "f(10)", "43\n", 0),
        ("b", 23, "f(10)", "43\n", 3),
        ("c", 25, "f(10)", "45\n", 2),
        ("d", 25, "sq(4) + f(10)", "61\n", 2),
    ] {
        let work = root.join(tree);
        fs::create_dir(&work).unwrap();
        fs::write(
            work.join("math.sp"),
            format!("pub fn add(n: Int) -> Int {{ n + {n} }}"),
        )
        .unwrap();
        fs::write(
            work.join("main.sp"),
            format!(
                "import math;
            fn f(n: Int) -> Int {{ math.add(n * 2) }}
            fn sq(n: Int) -> Int {{ n * n }}
            static main = {expr};"
            ),
        )
        .unwrap();
        let out = run(compiler(root, "report = true")
            .current_dir(&work)
            .args(["build", "main.sp", "-o", "app"]));
        assert_eq!(
            run(Command::new(work.join("app")).env_clear()).stdout,
            expected.as_bytes()
        );
        let report = String::from_utf8(out.stderr).unwrap();
        assert_eq!(report.matches("hit function").count(), hits, "{report}");
    }
    fs::write(
        root.join("d/math.sp"),
        "pub fn add(n: Int) -> Int { n / 0 }",
    )
    .unwrap();
    let failed = compiler(root, "report = true")
        .args(["build", "d/main.sp", "-o", "bad"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("missing_evidence"));
    assert!(!root.join("bad").exists());
}

fn entries(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root.join("cache/spore-native-v1"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "entry"))
        .collect()
}

#[test]
fn runs_reuse_the_verified_executable_but_builds_publish_independent_files() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = root.join("main.sp");
    fs::write(&source, "static main = 42;").unwrap();
    let spore = |options: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
        cmd.current_dir(root)
            .env_clear()
            .envs(cache::env(root, &format!("report = true\n{options}")));
        cmd
    };
    let invoke = |cmd: &mut Command| {
        let out = run(cmd.args(["run", "--script", "main.sp"]));
        assert_eq!(out.stdout, b"42\n");
        String::from_utf8(out.stderr).unwrap()
    };
    let report = invoke(&mut spore(""));
    assert!(report.contains("miss managed"));
    let key = report.split_whitespace().last().unwrap();
    let entry = root
        .join("cache/spore-native-v1")
        .join(format!("{key}.digest"));
    let app = entry.with_extension("bin");
    let original = app.metadata().unwrap();
    assert_eq!(original.mode() & 0o7777, 0o500);
    // A hit must not need even a writable temporary directory.
    assert!(invoke(spore("").env("TMPDIR", &source)).contains("hit managed"));
    assert!(invoke(&mut spore("read-only = true")).contains("hit managed"));
    assert_eq!(app.metadata().unwrap().ino(), original.ino());
    run(spore("").args(["build", "--script", "main.sp", "-o", "copy"]));
    let copy = root.join("copy");
    assert_ne!(copy.metadata().unwrap().ino(), original.ino());
    let bytes = fs::read(&copy).unwrap();
    assert_eq!(fs::read(&app).unwrap(), bytes);

    // Check same-size damage in the header, unused text reservation and trailer.
    const BLOCK: usize = 64 * 1024;
    let padding = bytes
        .chunks_exact(BLOCK)
        .position(|block| block == [0; BLOCK])
        .unwrap()
        * BLOCK;
    for offset in [0, padding + 1, bytes.len() - 1] {
        let mut damaged = bytes.clone();
        damaged[offset] ^= 1;
        let change = root.join("damaged");
        fs::write(&change, damaged).unwrap();
        fs::set_permissions(&change, fs::Permissions::from_mode(0o500)).unwrap();
        fs::rename(change, &app).unwrap();
        assert!(invoke(&mut spore("")).contains("corrupt managed"));
        assert_eq!(fs::read(&app).unwrap(), bytes);
    }
    fs::write(&copy, "#!/bin/sh\nexit 17\n").unwrap();
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o500)).unwrap();
    fs::rename(&copy, &app).unwrap();
    assert!(invoke(&mut spore("")).contains("corrupt managed"));
    fs::rename(&app, &copy).unwrap();
    symlink(&copy, &app).unwrap();
    assert!(invoke(&mut spore("")).contains("miss managed"));
    assert!(app.symlink_metadata().unwrap().is_file());
    let stats = run(spore("native-bytes = 0").args(["cache", "gc"]));
    let stats: serde_json::Value = serde_json::from_slice(&stats.stdout).unwrap();
    assert_eq!(stats["entries"], 1);
    assert_eq!(stats["removed"], stats["bytes"]);
    assert!(stats["bytes"].as_u64().unwrap() >= original.len());
    assert!(!entry.exists() && !app.exists() && copy.exists());
    assert!(invoke(&mut spore("native-bytes = 0")).contains("skip-store"));
    assert!(!entry.exists() && !app.exists());
}

#[test]
fn native_hits_require_the_entire_source_snapshot_even_for_erased_or_unused_inputs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let invoke = |tree: &str, salt: &str| {
        Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(root.join(tree))
            .env_clear()
            .envs(cache::env(root, &format!("report = true\nsalt = {salt:?}")))
            .args(["run", "--script", "main.sp"])
            .output()
            .unwrap()
    };
    let success = |tree, salt, event: &str| {
        let out = invoke(tree, salt);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"42\n");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(event),
            "{out:?}"
        );
    };
    let source = "pub fn answer() -> Int { 42 } static extra = 1 / 1;";
    for tree in ["a", "b"] {
        let dir = root.join(tree);
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("main.sp"),
            "import math; static main = math.answer();",
        )
        .unwrap();
        fs::write(dir.join("math.sp"), source).unwrap();
    }
    success("a", "one", "miss managed");
    success("b", "one", "hit managed");
    success("b", "two", "miss managed");
    let math = root.join("b/math.sp");
    let modified = math.metadata().unwrap().modified().unwrap();
    let edit = |replacement: &str| {
        fs::write(&math, source.replace("/ 1", replacement)).unwrap();
        fs::File::open(&math)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    };
    edit("/ 2");
    success("b", "one", "miss managed");
    edit("/ 0");
    let out = invoke("b", "one");
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing_evidence"));
    edit("/ 1");
    success("b", "one", "hit managed");
}

#[test]
fn cached_runs_preserve_warnings_and_reject_incompatible_options() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(root)
            .env_clear()
            .envs(cache::env(root, ""))
            .args(args)
            .output()
            .unwrap()
    };
    fs::write(
        root.join("main.sp"),
        "fn keep[A, unused:A](item:A) -> A { item } static main = 42;",
    )
    .unwrap();
    for _ in 0..2 {
        let out = invoke(&["run", "--json", "--script", "main.sp"]);
        assert!(out.status.success(), "{out:?}");
        let events = serde_json::Deserializer::from_slice(&out.stdout)
            .into_iter::<serde_json::Value>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(events[0]["diagnostic"]["code"], "W_IMPLICIT_UNINFERABLE");
        assert_eq!(events[1]["value"], "42");
    }
    fs::write(
        root.join("main.sp"),
        include_str!("../../../examples/directory.sp"),
    )
    .unwrap();
    let granted = invoke(&["run", "--allow-file-read", "--script", "main.sp"]);
    assert_eq!(granted.stdout, b"true\n", "{granted:?}");
    let denied = invoke(&["run", "--script", "main.sp"]);
    assert!(!denied.status.success() && denied.stdout.is_empty());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("--allow-file-read"));
    fs::write(root.join("main.sp"), "static main = 42;").unwrap();
    assert!(invoke(&["run", "--script", "main.sp"]).status.success());
    for args in [
        ["run", "--script", "main.sp", "extra"],
        ["run", "--script", "--allow-argv-read", "main.sp"],
    ] {
        let out = invoke(&args);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    }
}

#[test]
fn corrupt_stencils_are_rebuilt_and_an_untrusted_store_is_bypassed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("main.sp"), "static main = 42;").unwrap();
    let build = |file| run(compiler(root, "").args(["build", "--object", "main.sp", "-o", file]));
    build("one.o");
    let entry = entries(root).pop().unwrap();
    let original = fs::read(&entry).unwrap();
    fs::write(&entry, vec![0; original.len()]).unwrap();
    build("two.o");
    assert_eq!(fs::read(&entry).unwrap(), original);
    assert_eq!(
        fs::read(root.join("one.o")).unwrap(),
        fs::read(root.join("two.o")).unwrap()
    );
    fs::set_permissions(entry.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&entry, b"untrusted").unwrap();
    build("three.o");
    assert_eq!(fs::read(entry).unwrap(), b"untrusted");
    assert_eq!(
        fs::read(root.join("one.o")).unwrap(),
        fs::read(root.join("three.o")).unwrap()
    );
}

#[test]
fn only_writable_hits_refresh_age_and_collection_respects_the_budget() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let build = |cmd: &mut Command, n, file| {
        fs::write(root.join("main.sp"), format!("static main = {n};")).unwrap();
        run(cmd.args(["build", "--object", "main.sp", "-o", file]));
    };
    build(&mut compiler(root, ""), 1, "a.o");
    let first = entries(root).pop().unwrap();
    let budget = first.metadata().unwrap().len().to_string();
    build(&mut compiler(root, ""), 2, "b.o");
    let second = entries(root).into_iter().find(|p| p != &first).unwrap();
    let age = |path: &Path, seconds| {
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        fs::File::open(path).unwrap().set_modified(time).unwrap();
        time
    };
    age(&first, 0);
    let old = age(&second, 10);
    build(&mut compiler(root, ""), 1, "fresh.o");
    build(&mut compiler(root, "read-only = true"), 2, "old.o");
    assert_eq!(second.metadata().unwrap().modified().unwrap(), old);
    let inspect = |args: &[&str]| -> serde_json::Value {
        let out = run(compiler(root, &format!("native-bytes = {budget}"))
            .arg("cache")
            .args(args));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let preview = inspect(&["gc", "--dry-run"]);
    assert_eq!(preview["removed"], 0);
    assert_eq!(preview["reclaimable"], second.metadata().unwrap().len());
    assert_eq!(inspect(&["gc"])["removed"], preview["reclaimable"]);
    assert!(first.exists() && !second.exists());
    build(&mut compiler(root, "read-only = true"), 2, "miss.o");
    assert!(!second.exists());
    age(&first, 0);
    build(
        &mut compiler(root, &format!("native-bytes = {budget}")),
        2,
        "replace.o",
    );
    assert_eq!(inspect(&["stats"])["entries"], 1);
    assert!(second.exists() && !first.exists());
}

fn check(root: &Path) -> Command {
    check_with(root, "")
}

fn check_with(root: &Path, options: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
    cmd.current_dir(root)
        .envs(cache::env(root, &format!("report = true\n{options}")))
        .arg("check");
    cmd
}

#[test]
fn clean_checks_follow_the_full_source_graph_across_checkouts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let flag = "pub open fn flag() -> Bool { true  }";
    for tree in ["a", "b"] {
        let dir = root.join(tree);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("flag.sp"), flag).unwrap();
        fs::write(
            dir.join("bridge.sp"),
            "import flag; pub open fn out() -> Bool { flag.flag() }",
        )
        .unwrap();
        fs::write(
            dir.join("main.sp"),
            "import bridge; fn law() -> (bridge.out() ~= true) { refl(true) }",
        )
        .unwrap();
    }
    let first = run(check(root).arg("a/main.sp"));
    assert!(String::from_utf8_lossy(&first.stderr).contains("miss check"));
    let hit = run(check(root).args(["--deny-warnings", "--json", "b/main.sp"]));
    assert!(String::from_utf8_lossy(&hit.stderr).contains("hit check"));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&hit.stdout).unwrap()["status"],
        "ok"
    );
    let verbose = run(check(root).args(["--verbose", "b/main.sp"]));
    assert!(String::from_utf8_lossy(&verbose.stdout).contains("main.law:"));
    let file = root.join("b/flag.sp");
    let stamp = file.metadata().unwrap().modified().unwrap();
    fs::write(&file, flag.replace("true ", "false")).unwrap();
    fs::File::open(&file).unwrap().set_modified(stamp).unwrap();
    for _ in 0..2 {
        let bad = check(root).arg("b/main.sp").output().unwrap();
        assert!(!bad.status.success());
        assert!(
            String::from_utf8_lossy(&bad.stderr).contains("type_mismatch"),
            "{bad:?}"
        );
    }
    fs::write(file, flag).unwrap();
    let restored = run(check(root).arg("b/main.sp"));
    assert_eq!(restored.stdout, first.stdout);
    assert!(String::from_utf8_lossy(&restored.stderr).contains("hit check"));
}

#[test]
fn cached_checks_keep_module_identity_for_restricted_exports() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("leaf.sp"),
        "pub(client) open fn next(n: Int) -> Int { n + 1 }",
    )
    .unwrap();
    let proof = "import leaf; fn law(n: Int) -> (leaf.next(n) ~= n + 1) { refl(n + 1) }";
    fs::write(root.join("client.sp"), proof).unwrap();
    run(check(root).arg("client.sp"));
    let hit = run(check(root).arg("client.sp"));
    assert!(String::from_utf8_lossy(&hit.stderr).contains("hit check"));
    fs::rename(root.join("client.sp"), root.join("outsider.sp")).unwrap();
    let denied = check(root).arg("outsider.sp").output().unwrap();
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("private_member"));
}

#[test]
fn concurrent_checks_share_one_successful_producer() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("main.sp"), "static main = 42;").unwrap();
    let children: Vec<_> = (0..8)
        .map(|_| {
            check(root)
                .arg("main.sp")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut misses = 0;
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"no errors (1 files)\n");
        let event = String::from_utf8_lossy(&out.stderr);
        if event.contains("miss check") {
            misses += 1;
        } else {
            assert!(event.contains("hit check"), "{out:?}");
        }
    }
    assert_eq!(misses, 1);
}

#[test]
fn check_cache_preserves_warnings_and_deny_policy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("main.sp"),
        "fn keep[A, unused:A](item:A) -> A { item }",
    )
    .unwrap();
    let warning = run(check(root).arg("main.sp"));
    assert!(String::from_utf8_lossy(&warning.stderr).contains("W_IMPLICIT_UNINFERABLE"));
    let denied = check(root)
        .args(["--deny-warnings", "--json", "main.sp"])
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stdout).contains("W_IMPLICIT_UNINFERABLE"));
}

#[test]
fn check_cache_is_independent_bounded_and_optional() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("main.sp"), "static main = 42;").unwrap();
    let invoke = |cmd: &mut Command, expected: &str| {
        let out = run(cmd.arg("main.sp"));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(expected),
            "{out:?}"
        );
    };
    let cache = root.join("cache/spore-check-v1");
    invoke(check(root).env("SPORE_CACHE_DIR", "relative"), "bypass");
    assert!(
        run(check(root).env("SPORE_CACHE", "off").arg("main.sp"))
            .stderr
            .is_empty()
    );
    invoke(&mut check_with(root, "read-only = true"), "bypass");
    assert!(!cache.exists());
    invoke(&mut check(root), "miss check");
    let bucket = fs::read_dir(&cache)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_none())
        .unwrap();
    let key = fs::read(&bucket).unwrap();
    assert_eq!(key.len(), 32);
    invoke(&mut check_with(root, "read-only = true"), "hit check");
    invoke(
        &mut check_with(root, "read-only = true\nsalt = 'other'"),
        "miss check",
    );
    assert_eq!(fs::read(&bucket).unwrap(), key);
    invoke(&mut check_with(root, "salt = 'other'"), "miss check");
    // A full stripe with no matching fingerprint drops its oldest record.
    let mut full = vec![0; 4096];
    full[4096 - 32..].fill(1);
    fs::write(&bucket, full).unwrap();
    invoke(&mut check(root), "miss check");
    let after = fs::read(&bucket).unwrap();
    assert_eq!(after.len(), 4096);
    assert_eq!(&after[..32], key);
    assert!(after[32..].iter().all(|&byte| byte == 0));
    invoke(&mut check(root), "hit check");
    fs::write(&bucket, [0; 3]).unwrap();
    invoke(&mut check(root), "miss check");
    assert_eq!(fs::read(&bucket).unwrap(), key);
    fs::remove_file(&bucket).unwrap();
    fs::create_dir(&bucket).unwrap();
    invoke(&mut check(root), "skip-store");
    assert!(bucket.is_dir());
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o755)).unwrap();
    invoke(&mut check(root), "bypass");
    assert!(!root.join("cache/spore-native-v1").exists());
}

fn user_command(root: &Path, bin: &str) -> Command {
    let mut cmd = Command::new(bin);
    cmd.current_dir(root)
        .env("HOME", root.join("user"))
        .env("SPORE_HOME", root.join("packages"))
        .env_remove("SPORE_CACHE")
        .env_remove("SPORE_CACHE_DIR");
    cmd
}

fn stats(cmd: &mut Command) -> serde_json::Value {
    let out = run(cmd.args(["cache", "stats"]));
    assert!(out.stderr.is_empty(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn cache_selection_is_user_scoped_and_shared_by_both_clis() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let spore = || user_command(root, env!("CARGO_BIN_EXE_spore"));
    let compiler = || user_command(root, env!("CARGO_BIN_EXE_sporec"));
    let config = root.join("user/.config/spore/config.toml");
    let cache = root.join("user/.cache/spore");
    fs::write(root.join("main.sp"), "static main = 42;").unwrap();
    for dir in [
        root.to_owned(),
        root.join("packages"),
        root.join(".config/spore"),
    ] {
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), "[cache]\nenabled = []").unwrap();
    }
    let both = serde_json::json!(["check", "native"]);
    assert_eq!(stats(&mut spore())["enabled"], both);
    assert_eq!(
        stats(spore().env_remove("HOME"))["enabled"],
        serde_json::json!([])
    );
    assert!(!cache.exists());
    let alternate = root.join("default cache");
    run(spore()
        .env("SPORE_CACHE_DIR", &alternate)
        .args(["check", "main.sp"]));
    run(compiler()
        .env("SPORE_CACHE_DIR", &alternate)
        .args(["run", "main.sp"]));
    assert!(alternate.join("spore-check-v1").is_dir());
    // sporec run interprets. Only spore run asks for native code.
    assert!(!alternate.join("spore-native-v1").exists());
    run(spore()
        .env("SPORE_CACHE_DIR", &alternate)
        .args(["run", "main.sp"]));
    assert!(alternate.join("spore-native-v1").is_dir());
    assert!(!cache.exists());

    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "[cache]\nenabled = ['check']\nreport = true").unwrap();
    let empty = stats(&mut compiler());
    assert_eq!(empty["enabled"], serde_json::json!(["check"]));
    assert_eq!(empty["report"], true);
    assert_eq!(empty["dir"], cache.to_str().unwrap());
    assert_eq!(empty["check"]["entries"], 0);
    assert!(!cache.exists());
    run(spore().args(["check", "main.sp"]));
    let hit = run(compiler().args(["check", "main.sp"]));
    assert!(
        String::from_utf8_lossy(&hit.stderr).contains("hit check"),
        "{hit:?}"
    );
    run(spore().args(["run", "--script", "main.sp"]));
    assert!(!cache.join("spore-native-v1").exists());
    let buckets = cache.join("spore-check-v1");
    fs::write(buckets.join("00.lock"), [0; 32]).unwrap();
    fs::write(buckets.join("xx"), [0; 32]).unwrap();
    let usage = stats(&mut spore());
    assert_eq!(usage["check"]["bytes"], 32);
    assert_eq!(usage["check"]["entries"], 1);

    let other = root.join("another cache");
    let native = || {
        let mut cmd = spore();
        cmd.env("SPORE_CACHE", "native")
            .env("SPORE_CACHE_DIR", &other);
        cmd
    };
    let empty = stats(&mut native());
    assert_eq!(empty["entries"], 0);
    assert_eq!(empty["budget"], 512 * 1024 * 1024);
    run(native().args(["check", "main.sp"]));
    assert!(!other.exists());
    run(native().args(["run", "--script", "main.sp"]));
    let usage = stats(&mut native());
    assert_eq!(usage["enabled"], serde_json::json!(["native"]));
    assert_eq!(usage["entries"], 1);
    assert!(usage.get("check").is_none());
    assert!(!other.join("spore-check-v1").exists());
    assert!(!cache.join("spore-native-v1").exists());

    fs::write(
        &config,
        format!(
            "[cache]\nenabled = 'all'\ndir = '{}'\nread-only = true\nnative-bytes = 0",
            other.display()
        ),
    )
    .unwrap();
    let preview = stats(&mut spore());
    assert_eq!(preview["enabled"], both);
    assert_eq!(preview["read_only"], true);
    assert_eq!(preview["budget"], 0);
    assert_eq!(preview["entries"], 1);
    assert_eq!(preview["check"]["entries"], 0);
    let denied = compiler().args(["cache", "gc"]).output().unwrap();
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("read-only"));
    assert_eq!(stats(&mut native())["entries"], 1);
    run(spore().args(["check", "main.sp"]));
    assert!(!other.join("spore-check-v1").exists());
}

#[test]
fn cache_lists_replace_the_default_and_each_other() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let config = root.join("user/.config/spore/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let command = || user_command(root, env!("CARGO_BIN_EXE_spore"));
    let both = serde_json::json!(["check", "native"]);
    for setting in [
        "report = true",
        "enabled = ['native', 'check', 'native']",
        "enabled = 'all'",
    ] {
        fs::write(&config, format!("[cache]\n{setting}")).unwrap();
        assert_eq!(stats(&mut command())["enabled"], both);
    }
    fs::write(&config, "[cache]\nenabled = []").unwrap();
    let dir_only = stats(command().env("SPORE_CACHE_DIR", root.join("custom")));
    assert_eq!(dir_only["enabled"], serde_json::json!([]));
    for list in ["check,native", "native, check, native", "all"] {
        assert_eq!(stats(command().env("SPORE_CACHE", list))["enabled"], both);
    }
    fs::write(&config, "[cache]\nenabled = ['native']").unwrap();
    assert_eq!(
        stats(command().env("SPORE_CACHE", "check"))["enabled"],
        serde_json::json!(["check"])
    );
    assert_eq!(
        stats(command().env("SPORE_CACHE", "off"))["enabled"],
        serde_json::json!([])
    );
    assert_eq!(
        stats(&mut command())["enabled"],
        serde_json::json!(["native"])
    );
    assert!(!root.join("user/.cache").exists());
}

#[test]
fn invalid_cache_settings_never_fall_back_to_writable_defaults() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let config = root.join("user/.config/spore/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(root.join("main.sp"), "static main = 42;").unwrap();
    let check = || {
        let mut cmd = user_command(root, env!("CARGO_BIN_EXE_spore"));
        cmd.args(["check", "--json", "main.sp"]);
        cmd
    };
    for field in [
        "enabled = ['check', 'typo']",
        "enabled = ['off', 'check']",
        "enabled = ['native,check']",
        "read_only = true",
        "native-bytes = -1",
        "dir = 'relative'",
        "broken = [",
    ] {
        fs::write(&config, format!("[cache]\n{field}")).unwrap();
        let out = run(&mut check());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["status"],
            "ok"
        );
        assert!(!root.join("user/.cache").exists());
        assert!(!root.join("relative").exists());
    }
    assert!(run(check().env("SPORE_CACHE", "off")).stderr.is_empty());
    fs::write(&config, "[cache]\nenabled = 'all'").unwrap();
    for choice in [
        "unknown",
        "check,typo",
        "native,,check",
        "off,check",
        "check,all",
    ] {
        let out = run(check().env("SPORE_CACHE", choice));
        assert!(String::from_utf8_lossy(&out.stderr).contains("cache: disabled"));
    }
    run(check().env("SPORE_CACHE_DIR", "relative"));
    assert!(!root.join("user/.cache").exists());
    assert!(!root.join("relative").exists());
}

#[test]
fn native_build_chooses_the_smallest_slot_and_rebuilds_across_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("main.sp");
    let app = root.join("app");
    let build = |output: &Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
        cmd.envs(cache::env(root, ""))
            .args(["build", "--script"])
            .arg(&source)
            .arg("-o")
            .arg(output);
        cmd
    };
    let mut sizes = vec![];
    const MIB: usize = 1024 * 1024;
    for n in [1, 256 * 1024, 4 * MIB, 16 * MIB, 1] {
        let literal = "x".repeat(n);
        fs::write(
            &source,
            format!(r#"fn main() -> Bool {{ "{literal}" == "x" }}"#),
        )
        .unwrap();
        run(&mut build(&app));
        let expected = if n == 1 { "true\n" } else { "false\n" };
        assert_eq!(run(&mut Command::new(&app)).stdout, expected.as_bytes());
        sizes.push(fs::metadata(&app).unwrap().len());
        if sizes.len() == 3 {
            let broken = root.join("broken");
            let original = fs::read(&app).unwrap();
            let cut = &original[..sizes[0] as usize];
            fs::write(&broken, cut).unwrap();
            let refused = build(&broken).output().unwrap();
            assert!(!refused.status.success());
            assert!(String::from_utf8_lossy(&refused.stderr).contains("refusing to overwrite"));
            assert_eq!(fs::read(&broken).unwrap(), cut);
        }
    }
    assert!(sizes[..4].windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(sizes[0], sizes[4]);
}
