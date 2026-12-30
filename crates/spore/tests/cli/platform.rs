use std::process::{Command, Output};

fn console(verb: &str) -> Command {
    let mut cmd = super::spore(&super::repo_root().join("examples/platform"));
    // The assertion on stderr must not inherit the user's cache tracing.
    cmd.env("SPORE_CACHE", "off").args([verb, "spore.toml"]);
    cmd
}

fn invoke(verb: &str, args: &[&str]) -> Output {
    console(verb).args(args).output().unwrap()
}

#[test]
fn the_console_owns_argv_output_and_exit_status() {
    let check = invoke("check", &[]);
    assert!(check.status.success(), "{check:?}");
    assert!(String::from_utf8_lossy(&check.stdout).contains("4 files"));
    for arg in ["你好，Spore", "--json", "", "a b", "--allow-file-read"] {
        let output = invoke("run", &["--", arg]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, arg.as_bytes());
        assert!(output.stderr.is_empty());
    }
    for args in [&[][..], &["--", "x", "y"][..]] {
        let output = invoke("run", args);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
    }
    for flag in ["--json", "--allow-file-read"] {
        let out = invoke("run", &[flag, "--", "x"]);
        assert!(!out.status.success());
    }
}

#[cfg(unix)]
#[test]
fn invalid_utf8_is_not_silently_replaced() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let out = console("run")
        .arg("--")
        .arg(OsString::from_vec(vec![0xff]))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("UTF-8"));
}
