#![cfg(unix)]

mod support;

use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use support::{app, build};

fn sprout(dir: &Path) -> Command {
    app(dir, "sprout")
}

#[test]
fn each_example_has_passing_host_free_tests() {
    for name in ["semver", "exprc.sp", "utf8check", "sprout"] {
        let out = Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
            .args(["test", name])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {out:?}");
    }
}

#[test]
fn scripts_compile_with_cache_offline_and_only_use_grants_before_the_path() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let cli = Path::new(env!("CARGO_BIN_EXE_spore"));
    let spx = Path::new(env!("CARGO_BIN_EXE_spx"));
    let script = examples.join("scripts/argc.sp");
    let out = Command::new(&script)
        .current_dir(root)
        .env("PATH", cli.parent().unwrap())
        .args(["--help", "", "--", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.stdout, b"4\n", "{out:?}");
    let via_spx = Command::new(spx)
        .current_dir(root)
        .env("PATH", "")
        .arg(&script)
        .args(["--help", "", "--", "--json"])
        .output()
        .unwrap();
    assert!(via_spx.status.success(), "{via_spx:?}");
    assert_eq!(via_spx.stdout, b"4\n");
    let auto = Command::new(cli)
        .current_dir(root)
        .env("PATH", "")
        .arg("run")
        .arg(&script)
        .args(["--", "--help", "", "--", "--json"])
        .output()
        .unwrap();
    assert!(auto.status.success(), "{auto:?}");
    assert_eq!(auto.stdout, b"4\n");

    let lock = examples.join("sprout/spore.lock");
    let pins: toml::Table = fs::read_to_string(&lock).unwrap().parse().unwrap();
    let req = pins["root"]["basic-cli"].as_str().unwrap();
    let app = include_str!("../../../examples/sprout/src/main.sp");
    let source = format!(
        "# /// script\n# platform = 'basic-cli'\n# [dependencies]\n# basic-cli = '{req}'\n# ///\n{app}"
    );
    fs::write(root.join("run.sp"), source).unwrap();
    fs::copy(lock, root.join("run.sp.lock")).unwrap();
    let run = |cache: &str, options: &[&str]| {
        Command::new(cli)
            .current_dir(root)
            .env("PATH", "")
            .env("SPORE_NATIVE_CACHE", root.join(cache))
            .env("SPORE_NATIVE_CACHE_MODE", "read-write")
            .env("SPORE_NATIVE_CACHE_REPORT", "1")
            .env_remove("SPORE_NATIVE_CACHE_BYTES")
            .args(["run", "--script"])
            .args(options)
            .args(["run.sp", "10", "/bin/echo", "--allow-argv-exec=1,:::"])
            .output()
            .unwrap()
    };
    let denied = run("cache", &[]);
    assert_eq!(denied.status.code(), Some(1), "{denied:?}");
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("miss project"),
        "{denied:?}"
    );
    assert!(
        String::from_utf8_lossy(&denied.stderr).ends_with("[sprout 1] denied\n"),
        "{denied:?}"
    );
    let denied_hit = run("cache", &[]);
    assert_eq!(denied_hit.status.code(), Some(1), "{denied_hit:?}");
    assert!(
        String::from_utf8_lossy(&denied_hit.stderr).contains("hit project"),
        "{denied_hit:?}"
    );

    let granted = run("cache", &["--allow-argv-exec", "1,:::"]);
    assert!(granted.status.success(), "{granted:?}");
    assert_eq!(granted.stdout, b"--allow-argv-exec=1,:::\n");
    assert!(
        String::from_utf8_lossy(&granted.stderr).contains("miss project"),
        "{granted:?}"
    );
    let granted_hit = run("cache", &["--allow-argv-exec", "1,:::"]);
    assert!(granted_hit.status.success(), "{granted_hit:?}");
    assert_eq!(granted_hit.stdout, b"--allow-argv-exec=1,:::\n");
    assert!(
        String::from_utf8_lossy(&granted_hit.stderr).contains("hit project"),
        "{granted_hit:?}"
    );

    let built = Command::new(cli)
        .current_dir(root)
        .env("PATH", "")
        .env("SPORE_NATIVE_CACHE", root.join("cache"))
        .env("SPORE_NATIVE_CACHE_MODE", "read-write")
        .env("SPORE_NATIVE_CACHE_REPORT", "1")
        .env_remove("SPORE_NATIVE_CACHE_BYTES")
        .args(["build", "--script", "--allow-argv-exec", "1,:::", "run.sp"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    assert!(
        String::from_utf8_lossy(&built.stderr).contains("hit project"),
        "{built:?}"
    );

    let interpreted = run(
        "interp-cache",
        &["--interpret", "--allow-argv-exec", "1,:::"],
    );
    assert!(interpreted.status.success(), "{interpreted:?}");
    assert_eq!(interpreted.stdout, b"--allow-argv-exec=1,:::\n");
    assert_eq!(interpreted.stderr, b"[sprout 1] status 0\n");
    assert!(!root.join("interp-cache").exists());
}

#[test]
fn release_check_runs_all_three_products_with_no_tools_on_path() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    build(dir, "sprout", &["--allow-argv-exec", "1,:::"]);
    build(dir, "utf8check", &["--allow-argv-read"]);
    build(dir, "semver", &[]);
    build(dir, "exprc.sp", &[]);
    fs::write(dir.join("sample"), "中文").unwrap();
    for (version, status, verdict) in [("1.0.0-rc.1", 0, "valid"), ("1.0.0-rc.01", 1, "invalid")] {
        let out = sprout(dir)
            .arg("30")
            .arg(dir.join("semver"))
            .args(["validate", version, ":::"])
            .arg(dir.join("utf8check"))
            .args(["sample", ":::"])
            .arg(dir.join("exprc"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(status), "{out:?}");
        assert_eq!(
            out.stdout,
            format!(
                "{verdict}\n(-41, List[Int].Item {{ value: -41, rest: List[Int].Empty {{}} }})\n"
            )
            .as_bytes()
        );
        assert_eq!(
            out.stderr,
            format!("[sprout 1] status {status}\n[sprout 2] status 0\n[sprout 3] status 0\n")
                .as_bytes()
        );
    }
}

#[test]
fn file_output_is_an_opt_in_prefix_and_the_destination_is_per_invocation() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/scripts/argc.sp");
    let run = |options: &[&str], args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(dir)
            .env("SPORE_NATIVE_CACHE", dir.join("cache"))
            .env("SPORE_NATIVE_CACHE_MODE", "read-write")
            .env("SPORE_NATIVE_CACHE_REPORT", "1")
            .env_remove("SPORE_NATIVE_CACHE_BYTES")
            .args(["run", "--script"])
            .args(options)
            .arg(&script)
            .args(args)
            .output()
            .unwrap()
    };
    let args = ["--output-file", "one", "--", "a", "b"];
    let plain = run(&[], &args);
    assert_eq!(plain.stdout, b"5\n", "{plain:?}");
    let late = run(&[], &["--allow-output-file", "--output-file", "one", "--"]);
    assert_eq!(late.stdout, b"4\n", "{late:?}");
    assert!(!dir.join("one").exists());
    let allowed = ["--allow-output-file"];
    let first = run(&allowed, &args);
    assert!(
        first.status.success() && first.stdout.is_empty(),
        "{first:?}"
    );
    assert_eq!(fs::read(dir.join("one")).unwrap(), b"2\n");
    let second = run(&allowed, &["--output-file", "two", "--"]);
    assert!(String::from_utf8_lossy(&second.stderr).contains("hit project"));
    assert_eq!(fs::read(dir.join("two")).unwrap(), b"0\n");
    let interpreted = run(
        &["--interpret", "--allow-output-file"],
        &["--output-file", "three", "--", "a", "b"],
    );
    assert!(
        interpreted.status.success() && interpreted.stdout.is_empty(),
        "{interpreted:?}"
    );
    assert_eq!(fs::read(dir.join("three")).unwrap(), b"2\n");

    build(dir, "scripts/argc.sp", &allowed);
    let app = |args: &[&str]| app(dir, "argc").args(args).output().unwrap();
    for first in ["--", "literal", "--allow-output-file"] {
        let out = app(&[first, "--output-file", "literal", "--"]);
        assert_eq!(
            out.stdout,
            if first == "--" { b"3\n" } else { b"4\n" },
            "{out:?}"
        );
        assert!(!dir.join("literal").exists());
    }
    let bad = app(&["--output-file", "missing-separator", "a"]);
    assert_eq!(bad.status.code(), Some(2), "{bad:?}");
    assert!(!dir.join("missing-separator").exists());
    let out = app(&["--output-file", "four", "--", "hello"]);
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert_eq!(fs::read(dir.join("four")).unwrap(), b"1\n");
}

#[test]
fn output_prefix_precedes_command_grants_and_only_success_publishes_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/sprout");
    fs::write(dir.join("input"), [0, 255, 10]).unwrap();
    for interpret in [true, false] {
        let run = |extra: &[&str]| {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
            cmd.current_dir(dir)
                .env_remove("SPORE_NATIVE_CACHE_REPORT")
                .arg("run");
            if interpret {
                cmd.arg("--interpret");
            }
            cmd.args(["--allow-output-file", "--allow-argv-exec", "1,:::"])
                .arg(&source)
                .args([
                    "--",
                    "--output-file",
                    "result",
                    "--",
                    "10",
                    "/bin/cat",
                    "input",
                ])
                .args(extra)
                .output()
                .unwrap()
        };
        let failed = run(&[":::", "/usr/bin/false"]);
        assert_eq!(failed.status.code(), Some(1), "{failed:?}");
        assert!(failed.stdout.is_empty());
        assert_eq!(failed.stderr, b"[sprout 1] status 0\n[sprout 2] status 1\n");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
        let success = run(&[]);
        assert!(
            success.status.success() && success.stdout.is_empty(),
            "{success:?}"
        );
        assert_eq!(success.stderr, b"[sprout 1] status 0\n");
        assert_eq!(fs::read(dir.join("result")).unwrap(), [0, 255, 10]);
        assert_eq!(run(&[]).status.code(), Some(2));
        fs::remove_file(dir.join("result")).unwrap();
    }
}

#[test]
fn an_empty_success_publishes_but_an_invalid_status_discards_output() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/semver");
    for file in ["spore.toml", "spore.lock"] {
        fs::copy(example.join(file), dir.join(file)).unwrap();
    }
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/main.sp"),
        r#"import cli;
fn main(args: List[Str]) ~> cli.Exit {
    if List.length[Str](args) == 1 { cli.Exit.Success {} } else {
        let _ = cli.print("discard");
        cli.Exit.Status { code: 256 }
    }
}"#,
    )
    .unwrap();
    for interpret in [false, true] {
        let run = |args: &[&str]| {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
            cmd.current_dir(dir).arg("run");
            if interpret {
                cmd.arg("--interpret");
            }
            cmd.args([
                "--allow-output-file",
                ".",
                "--",
                "--output-file",
                "result",
                "--",
            ])
            .args(args)
            .output()
            .unwrap()
        };
        let failed = run(&["fail"]);
        assert!(
            !failed.status.success() && failed.stdout.is_empty(),
            "{failed:?}"
        );
        assert!(String::from_utf8_lossy(&failed.stderr).contains("outside 0..255"));
        assert!(!dir.join("result").exists());
        assert!(run(&[]).status.success());
        assert!(fs::read(dir.join("result")).unwrap().is_empty());
        fs::remove_file(dir.join("result")).unwrap();
    }
}

#[test]
fn native_run_and_build_share_code_without_sharing_grants_or_results() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/utf8check");
    let invoke = |verb: &str, read: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
        cmd.current_dir(root)
            .env("PATH", "")
            .env("SPORE_NATIVE_CACHE", root.join("cache"))
            .env("SPORE_NATIVE_CACHE_MODE", "read-write")
            .env_remove("SPORE_NATIVE_CACHE_BYTES")
            .arg(verb)
            .arg(&source);
        if read {
            cmd.arg("--allow-argv-read");
        }
        if verb == "run" {
            cmd.args(["--", "sample"]);
        } else {
            cmd.args(["-o", "checker"]);
        }
        cmd.output().unwrap()
    };
    fs::write(root.join("sample"), b"ok").unwrap();
    let build = invoke("build", true);
    assert!(build.status.success(), "{build:?}");
    assert_eq!(invoke("run", false).status.code(), Some(2));
    assert_eq!(invoke("run", true).status.code(), Some(0));
    fs::write(root.join("sample"), [255]).unwrap();
    assert_eq!(invoke("run", true).status.code(), Some(1));
    let denied = invoke("build", false);
    assert!(denied.status.success(), "{denied:?}");
    assert_eq!(
        app(root, "checker")
            .arg("sample")
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn cache_gc_and_repair_skip_live_launches_until_the_last_reader_exits() {
    use std::io::{BufRead, BufReader};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_spore"));
        cmd.current_dir(root)
            .env("SPORE_NATIVE_CACHE", root.join("cache"))
            .env("SPORE_NATIVE_CACHE_MODE", "read-write")
            .env_remove("SPORE_NATIVE_CACHE_BYTES")
            .env_remove("SPORE_NATIVE_CACHE_REPORT");
        cmd
    };
    let gc = || {
        let out = cli()
            .env("SPORE_NATIVE_CACHE_BYTES", "0")
            .args(["cache", "gc"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    fs::write(root.join("bad"), [255]).unwrap();
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/utf8check");
    let start = |mode| {
        let mut child = cli()
            .env("SPORE_NATIVE_CACHE_MODE", mode)
            .args(["run", "--allow-argv-read"])
            .arg(&project)
            .args(["--", "bad", "-"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The first verdict proves the program has started; the second
        // input keeps it running without timing the test against a sleep.
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line, "bad: invalid UTF-8 at byte 0\n");
        child
    };
    let mut first = start("read-write");
    let mut second = start("read-only");
    assert_eq!(gc()["removed"], 0);
    assert_eq!(first.wait().unwrap().code(), Some(1));
    let digest = fs::read_dir(root.join("cache/spore-native-v1"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|s| s == "digest"))
        .unwrap();
    fs::write(&digest, b"corrupt").unwrap();
    let build = cli()
        .args(["build", "--allow-argv-read"])
        .arg(&project)
        .args(["-o", "copy"])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    assert_eq!(fs::read(digest).unwrap(), b"corrupt");
    assert_eq!(gc()["removed"], 0);
    assert_eq!(second.wait().unwrap().code(), Some(1));
    assert!(gc()["removed"].as_u64().unwrap() > 0);
    assert_eq!(gc()["entries"], 0);
}

#[test]
fn no_grant_is_inferred_from_the_application_or_its_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    build(dir, "sprout", &[]);
    let denied = sprout(dir)
        .args(["10", "/bin/echo", "hello"])
        .output()
        .unwrap();
    assert_eq!(denied.status.code(), Some(1));
    assert!(denied.stdout.is_empty());
    assert_eq!(denied.stderr, b"[sprout 1] denied\n");
    build(dir, "utf8check", &[]);
    fs::write(dir.join("secret"), [255]).unwrap();
    let denied = app(dir, "utf8check").arg("secret").output().unwrap();
    assert_eq!(denied.status.code(), Some(2));
    assert!(denied.stdout.is_empty());
}

#[test]
fn batch_keeps_order_duplicates_and_literal_arguments_but_not_partial_timeouts() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    build(dir, "sprout", &["--allow-argv-exec", "1,:::"]);
    let out = sprout(dir)
        .args([
            "10",
            "/bin/echo",
            "* $HOME",
            ":::",
            "/usr/bin/false",
            ":::",
            "/bin/echo",
            "* $HOME",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"* $HOME\n* $HOME\n");
    assert_eq!(
        out.stderr,
        b"[sprout 1] status 0\n[sprout 2] status 1\n[sprout 3] status 0\n"
    );
    let timeout = sprout(dir)
        .args(["1", "/bin/echo", "ready", ":::", "/bin/sleep", "30"])
        .output()
        .unwrap();
    assert_eq!(timeout.status.code(), Some(124));
    assert!(timeout.stdout.is_empty());
    assert_eq!(timeout.stderr, b"sprout: timed out\n");
    for args in [
        vec!["1"],
        vec!["0", "/bin/echo"],
        vec!["10", "echo"],
        vec!["1", "/bin/echo", ":::"],
    ] {
        assert_eq!(
            sprout(dir).args(args).output().unwrap().status.code(),
            Some(2)
        );
    }
}

#[test]
fn invalid_utf8_on_stdin_and_missing_inputs_are_distinct() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    build(dir, "utf8check", &["--allow-argv-read"]);
    let mut child = app(dir, "utf8check")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"ok\xed\xa0\x80")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr, b"-: invalid UTF-8 at byte 2\n");
    assert_eq!(
        app(dir, "utf8check")
            .arg("missing")
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn every_buffer_split_matches_the_standard_utf8_decoder() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    build(dir, "utf8check", &["--allow-argv-read"]);
    let mut cmd = app(dir, "utf8check");
    let mut expected = String::new();
    for (index, bytes) in [
        &b""[..],
        b"\0\x7f",
        "Aé中𠮷".as_bytes(),
        b"\xc2\x80\xdf\xbf",
        b"\xe0\xa0\x80\xed\x9f\xbf\xee\x80\x80",
        b"\xf0\x90\x80\x80\xf4\x8f\xbf\xbf",
        b"\x80",
        b"\xc0\x80",
        b"\xc1\xbf",
        b"\xe0\x9f\xbf",
        b"\xed\xa0\x80",
        b"\xf0\x8f\xbf\xbf",
        b"\xf4\x90\x80\x80",
        b"\xf5\x80\x80\x80",
        b"\xff",
        b"ok\xc2",
        b"ok\xe1\x80",
        b"ok\xf0\x90\x80",
        b"x\xe1\x80\x7f\xff",
        b"\xc3\xa9\xf0\x90\xc0",
        b"\xf0\x90\x80\x80\xc2",
    ]
    .iter()
    .enumerate()
    {
        for split in 0..=bytes.len() {
            let path = format!("{index}-{split}");
            let mut input = vec![b'a'; 4096 - split];
            input.extend_from_slice(bytes);
            fs::write(dir.join(&path), &input).unwrap();
            cmd.arg(&path);
            if let Err(err) = std::str::from_utf8(&input) {
                expected.push_str(&format!(
                    "{path}: invalid UTF-8 at byte {}\n",
                    err.valid_up_to()
                ));
            }
        }
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(String::from_utf8(out.stderr).unwrap(), expected);
}
