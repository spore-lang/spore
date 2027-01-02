use sha2::{Digest, Sha256};
use sporec_driver::self_manage::{MANAGED_BINARIES, RECEIPT_FILE, host_target};
use std::{fs, path::Path, process::Command};

fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) {}

fn write_standalone_install(dir: &Path, version: &str, target: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_spore"), dir.join("spore")).unwrap();
    make_executable(&dir.join("spore"));
    for name in MANAGED_BINARIES {
        if name == "spore" {
            continue;
        }
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\necho old-{name}\n")).unwrap();
        make_executable(&path);
    }
    let receipt = serde_json::json!({
        "schemaVersion": 1,
        "installer": "standalone",
        "version": version,
        "target": target,
        "repository": "spore-lang/spore",
        "binaries": MANAGED_BINARIES,
    });
    fs::write(
        dir.join(RECEIPT_FILE),
        serde_json::to_string_pretty(&receipt).unwrap() + "\n",
    )
    .unwrap();
}

fn build_release_fixture(dist: &Path, version: &str, target: &str) -> String {
    let staging = tempfile::tempdir().unwrap();
    let stem = format!("spore-{version}-{target}");
    let bin_dir = staging.path().join(&stem).join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    for name in MANAGED_BINARIES {
        let path = bin_dir.join(name);
        fs::write(&path, format!("#!/bin/sh\necho updated-{version}-{name}\n")).unwrap();
        make_executable(&path);
    }
    fs::create_dir_all(dist).unwrap();
    let asset = format!("{stem}.tar.gz");
    let archive_path = dist.join(&asset);
    let tar_out = Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .args(["-czf", archive_path.to_str().unwrap(), "-C"])
        .arg(staging.path())
        .arg(&stem)
        .output()
        .unwrap();
    assert!(tar_out.status.success(), "tar failed: {tar_out:?}");
    let bytes = fs::read(&archive_path).unwrap();
    let digest = sha256_hex(&bytes);
    let manifest = serde_json::json!({
        "schemaVersion": 1,
        "version": version,
        "tag": format!("v{version}"),
        "repository": "spore-lang/spore",
        "native": [
            {
                "target": target,
                "asset": asset,
                "sha256": digest,
                "size": bytes.len(),
            }
        ],
    });
    fs::write(
        dist.join("release-manifest.json"),
        serde_json::to_string_pretty(&manifest).unwrap() + "\n",
    )
    .unwrap();
    digest
}

#[test]
fn unmanaged_install_reports_source_and_refuses_in_place_mutation() {
    let Some(target) = host_target() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let dist = tmp.path().join("dist");
    build_release_fixture(&dist, "9.9.9", target);
    let base_url = format!("file://{}", dist.display());

    // Cargo-built executable works offline and is never treated as standalone.
    let info_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .env("PATH", "")
        .args(["self", "info", "--json"])
        .output()
        .unwrap();
    assert!(info_out.status.success(), "{info_out:?}");
    let info: serde_json::Value = serde_json::from_slice(&info_out.stdout).unwrap();
    assert_eq!(info["source"], "cargo");
    assert_eq!(info["managed"], false);

    // --check is read-only and still reports availability + upgrade hint.
    let check_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .env("SPORE_SELF_UPDATE_BASE_URL", &base_url)
        .args(["self", "update", "--check", "--json"])
        .output()
        .unwrap();
    assert!(check_out.status.success(), "{check_out:?}");
    let check: serde_json::Value = serde_json::from_slice(&check_out.stdout).unwrap();
    assert_eq!(check["status"], "update_available");
    assert_eq!(check["targetVersion"], "9.9.9");
    assert_eq!(check["managed"], false);
    assert!(check["hint"].as_str().is_some_and(|s| !s.is_empty()));

    // Actual update and uninstall must refuse to mutate unmanaged installs.
    let update_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .env("SPORE_SELF_UPDATE_BASE_URL", &base_url)
        .args(["self", "update", "9.9.9", "--json"])
        .output()
        .unwrap();
    assert!(!update_out.status.success());

    let uninstall_out = Command::new(env!("CARGO_BIN_EXE_spore"))
        .args(["self", "uninstall", "--json"])
        .output()
        .unwrap();
    assert!(!uninstall_out.status.success());

    // Simulated Python venv install reports source="python" and refuses in-place update.
    let venv = tmp.path().join("venv");
    let venv_bin = venv.join("bin");
    fs::create_dir_all(&venv_bin).unwrap();
    fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
    fs::copy(env!("CARGO_BIN_EXE_spore"), venv_bin.join("spore")).unwrap();
    make_executable(&venv_bin.join("spore"));

    let py_info = Command::new(venv_bin.join("spore"))
        .env("PATH", "")
        .args(["self", "info", "--json"])
        .output()
        .unwrap();
    assert!(py_info.status.success(), "{py_info:?}");
    let py_json: serde_json::Value = serde_json::from_slice(&py_info.stdout).unwrap();
    assert_eq!(py_json["source"], "python");
    assert_eq!(py_json["managed"], false);

    let py_update = Command::new(venv_bin.join("spore"))
        .env("SPORE_SELF_UPDATE_BASE_URL", &base_url)
        .args(["self", "update", "9.9.9"])
        .output()
        .unwrap();
    assert!(!py_update.status.success());

    // Human-readable output for `self info` and `self update --check` on cargo install.
    let human_info = Command::new(env!("CARGO_BIN_EXE_spore"))
        .env("PATH", "")
        .args(["self", "info"])
        .output()
        .unwrap();
    assert!(human_info.status.success(), "{human_info:?}");
    let info_stdout = String::from_utf8(human_info.stdout).unwrap();
    assert!(info_stdout.contains("source: cargo"), "{info_stdout}");
    assert!(info_stdout.contains("upgrade:"), "{info_stdout}");

    let human_check = Command::new(env!("CARGO_BIN_EXE_spore"))
        .env("SPORE_SELF_UPDATE_BASE_URL", &base_url)
        .args(["self", "update", "--check"])
        .output()
        .unwrap();
    assert!(human_check.status.success(), "{human_check:?}");
    let check_stdout = String::from_utf8(human_check.stdout).unwrap();
    assert!(
        check_stdout.contains("Spore update available:"),
        "{check_stdout}"
    );
    assert!(check_stdout.contains("upgrade (cargo):"), "{check_stdout}");
}

#[test]
fn self_commands_avoid_silent_downgrade_honor_config_cache_and_reject_symlinks() {
    let Some(target) = host_target() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let config_dir = home.join(".config/spore");
    fs::create_dir_all(&config_dir).unwrap();
    let configured_cache = tmp.path().join("custom-cache");
    fs::write(
        config_dir.join("config.toml"),
        format!(
            "[cache]\ndir = {:?}\n",
            configured_cache.display().to_string()
        ),
    )
    .unwrap();

    let bin_dir = tmp.path().join("bin");
    write_standalone_install(&bin_dir, env!("CARGO_PKG_VERSION"), target);

    // Info honors `[cache].dir` from ~/.config/spore/config.toml when SPORE_CACHE_DIR is unset.
    let info_out = Command::new(bin_dir.join("spore"))
        .env("HOME", &home)
        .env_remove("SPORE_CACHE_DIR")
        .args(["self", "info", "--json"])
        .output()
        .unwrap();
    assert!(info_out.status.success(), "{info_out:?}");
    let info: serde_json::Value = serde_json::from_slice(&info_out.stdout).unwrap();
    assert_eq!(info["cacheDir"], configured_cache.display().to_string());

    // Older remote version must not downgrade an implicit `spore self update`.
    let older_dist = tmp.path().join("older-dist");
    build_release_fixture(&older_dist, "0.0.0-alpha.1", target);
    let older_url = format!("file://{}", older_dist.display());

    let no_downgrade = Command::new(bin_dir.join("spore"))
        .env("HOME", &home)
        .env("SPORE_SELF_UPDATE_BASE_URL", &older_url)
        .args(["self", "update"])
        .output()
        .unwrap();
    assert!(no_downgrade.status.success(), "{no_downgrade:?}");
    let no_downgrade_out = String::from_utf8(no_downgrade.stdout).unwrap();
    assert!(
        no_downgrade_out.contains("is already up to date"),
        "{no_downgrade_out}"
    );
    assert_eq!(
        Command::new(bin_dir.join("sp")).output().unwrap().stdout,
        b"old-sp\n"
    );

    // Explicit version still allows pinning / downgrading, with human output.
    let explicit_downgrade = Command::new(bin_dir.join("spore"))
        .env("HOME", &home)
        .env("SPORE_SELF_UPDATE_BASE_URL", &older_url)
        .args(["self", "update", "0.0.0-alpha.1"])
        .output()
        .unwrap();
    assert!(
        explicit_downgrade.status.success(),
        "{explicit_downgrade:?}"
    );
    let explicit_out = String::from_utf8(explicit_downgrade.stdout).unwrap();
    assert!(explicit_out.contains("Updated Spore"), "{explicit_out}");

    // Symlinked cache subdir must be rejected rather than followed on purge.
    #[cfg(unix)]
    {
        let bin_sym = tmp.path().join("bin-sym");
        write_standalone_install(&bin_sym, env!("CARGO_PKG_VERSION"), target);
        let victim = tmp.path().join("victim");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("keep"), "important\n").unwrap();
        fs::create_dir_all(&configured_cache).unwrap();
        std::os::unix::fs::symlink(&victim, configured_cache.join("spore-check-v1")).unwrap();

        let bad_uninstall = Command::new(bin_sym.join("spore"))
            .env("HOME", &home)
            .env_remove("SPORE_CACHE_DIR")
            .args(["self", "uninstall", "--purge-cache"])
            .output()
            .unwrap();
        assert!(!bad_uninstall.status.success());
        assert!(victim.join("keep").is_file());
    }

    // Valid cache uninstall prints human-readable removal summary.
    let bin_dir2 = tmp.path().join("bin2");
    write_standalone_install(&bin_dir2, env!("CARGO_PKG_VERSION"), target);
    let clean_cache = tmp.path().join("clean-cache");
    fs::create_dir_all(clean_cache.join("spore-native-v1")).unwrap();
    let human_uninstall = Command::new(bin_dir2.join("spore"))
        .env("HOME", &home)
        .env("SPORE_CACHE_DIR", &clean_cache)
        .args(["self", "uninstall", "--purge-cache"])
        .output()
        .unwrap();
    assert!(human_uninstall.status.success(), "{human_uninstall:?}");
    let uninstall_stdout = String::from_utf8(human_uninstall.stdout).unwrap();
    assert!(
        uninstall_stdout.contains("Uninstalled Spore"),
        "{uninstall_stdout}"
    );
    assert!(
        uninstall_stdout.contains("Removed cache:"),
        "{uninstall_stdout}"
    );
}

#[test]
fn standalone_install_verifies_digest_updates_all_binaries_and_uninstalls_cleanly() {
    let Some(target) = host_target() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let bin_dir = tmp.path().join("bin");
    let dist = tmp.path().join("dist");
    write_standalone_install(&bin_dir, env!("CARGO_PKG_VERSION"), target);
    let unrelated = bin_dir.join("keep-me");
    fs::write(&unrelated, "unrelated tool\n").unwrap();
    let expected_sha = build_release_fixture(&dist, "9.9.9", target);
    let base_url = format!("file://{}", dist.display());

    // Standalone receipt is recognized offline.
    let info_out = Command::new(bin_dir.join("spore"))
        .env("PATH", "")
        .args(["self", "info", "--json"])
        .output()
        .unwrap();
    assert!(info_out.status.success(), "{info_out:?}");
    let info: serde_json::Value = serde_json::from_slice(&info_out.stdout).unwrap();
    assert_eq!(info["source"], "standalone");
    assert_eq!(info["managed"], true);

    // Tampering with the archive digest must fail without modifying any installed binary.
    let manifest_path = dist.join("release-manifest.json");
    let good_manifest = fs::read_to_string(&manifest_path).unwrap();
    let bad_manifest = good_manifest.replace(&expected_sha, &"0".repeat(64));
    fs::write(&manifest_path, bad_manifest).unwrap();

    let bad_out = Command::new(bin_dir.join("spore"))
        .env("SPORE_SELF_UPDATE_BASE_URL", &base_url)
        .args(["self", "update", "--json"])
        .output()
        .unwrap();
    assert!(!bad_out.status.success());
    assert_eq!(
        Command::new(bin_dir.join("spx")).output().unwrap().stdout,
        b"old-spx\n"
    );

    // Restoring the valid manifest atomically updates all 7 binaries and the receipt.
    fs::write(&manifest_path, good_manifest).unwrap();
    let update_out = Command::new(bin_dir.join("spore"))
        .env("SPORE_SELF_UPDATE_BASE_URL", &base_url)
        .args(["self", "update", "--json"])
        .output()
        .unwrap();
    assert!(update_out.status.success(), "{update_out:?}");
    let report: serde_json::Value = serde_json::from_slice(&update_out.stdout).unwrap();
    assert_eq!(report["status"], "updated");
    assert_eq!(report["targetVersion"], "9.9.9");
    assert_eq!(report["sha256"], expected_sha);

    for name in MANAGED_BINARIES {
        let out = Command::new(bin_dir.join(name)).output().unwrap();
        assert_eq!(
            out.stdout,
            format!("updated-9.9.9-{name}\n").as_bytes(),
            "binary {name} was not updated"
        );
    }
    let updated_receipt: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(bin_dir.join(RECEIPT_FILE)).unwrap()).unwrap();
    assert_eq!(updated_receipt["version"], "9.9.9");
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "unrelated tool\n");

    // Uninstall removes only managed Spore binaries + receipt + Spore cache subdirs.
    let bin_dir2 = tmp.path().join("bin2");
    write_standalone_install(&bin_dir2, env!("CARGO_PKG_VERSION"), target);
    let unrelated2 = bin_dir2.join("keep-me");
    fs::write(&unrelated2, "keep\n").unwrap();

    let cache_root = tmp.path().join("cache");
    fs::create_dir_all(cache_root.join("spore-check-v1")).unwrap();
    fs::create_dir_all(cache_root.join("spore-native-v1")).unwrap();
    fs::create_dir_all(cache_root.join("other-tool")).unwrap();
    fs::write(cache_root.join("spore-check-v1/item"), "x").unwrap();
    fs::write(cache_root.join("other-tool/keep"), "y").unwrap();

    let uninstall_out = Command::new(bin_dir2.join("spore"))
        .env("SPORE_CACHE_DIR", &cache_root)
        .args(["self", "uninstall", "--purge-cache", "--json"])
        .output()
        .unwrap();
    assert!(uninstall_out.status.success(), "{uninstall_out:?}");
    for name in MANAGED_BINARIES {
        assert!(!bin_dir2.join(name).exists(), "{name} should be removed");
    }
    assert!(!bin_dir2.join(RECEIPT_FILE).exists());
    assert!(unrelated2.is_file());
    assert!(!cache_root.join("spore-check-v1").exists());
    assert!(!cache_root.join("spore-native-v1").exists());
    assert!(cache_root.join("other-tool/keep").is_file());
}
