use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn spore(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spore"))
        .current_dir(repo_root())
        .env("SPORE_CACHE", "off")
        .args(args)
        .output()
        .unwrap()
}

fn verify_c_header_compiles(out_dir: &Path, header_name: &str) {
    let probe_dir = tempfile::tempdir().unwrap();
    let c_probe = probe_dir.path().join("probe.c");
    fs::write(
        &c_probe,
        format!(
            "#include \"{header_name}\"\n\
             _Static_assert(sizeof(SporeStatus) == 4, \"SporeStatus width\");\n\
             _Static_assert(sizeof(SporeAbiKind) == 4, \"SporeAbiKind width\");\n\
             _Static_assert(sizeof(SporeInstanceState) == 4, \"SporeInstanceState width\");\n\
             int main(void) {{ return 0; }}\n"
        ),
    )
    .unwrap();
    if Command::new("cc").arg("--version").output().is_ok() {
        for extra in [&[][..], &["-fshort-enums"][..]] {
            let out = Command::new("cc")
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-pedantic",
                    "-fsyntax-only",
                ])
                .args(extra)
                .arg("-I")
                .arg(out_dir)
                .arg(&c_probe)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "C11 syntax check ({extra:?}) failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
    if Command::new("c++").arg("--version").output().is_ok() {
        let cpp_probe = probe_dir.path().join("probe.cpp");
        fs::write(
            &cpp_probe,
            format!("#include \"{header_name}\"\nint main() {{ return 0; }}\n"),
        )
        .unwrap();
        let out = Command::new("c++")
            .args(["-std=c++17", "-Wall", "-Wextra", "-Werror", "-fsyntax-only"])
            .arg("-I")
            .arg(out_dir)
            .arg(&cpp_probe)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "C++17 syntax check failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn cabi_examples_check_audit_run_and_build_end_to_end() {
    let root = repo_root();
    assert!(!root.join("examples/services/target").exists());
    assert!(!root.join("examples/services/memory/target").exists());

    // `spore check` on standalone platform succeeds cleanly without creating target/cabi.
    let check_pf = spore(&["check", "examples/services/memory"]);
    assert!(check_pf.status.success(), "{check_pf:?}");
    assert!(!root.join("examples/services/memory/target").exists());

    // `spore audit --json` on standalone platform lists declared operations.
    let audit_pf = spore(&["audit", "examples/services/memory", "--json"]);
    assert!(audit_pf.status.success(), "{audit_pf:?}");
    let report: serde_json::Value = serde_json::from_slice(&audit_pf.stdout).unwrap();
    assert!(report["entry"].is_null());
    assert_eq!(report["platform"], "memory@0.0.1-alpha.1");
    assert_eq!(report["target"], "memory-v1");
    assert!(report["unresolved"].as_u64().unwrap() > 0);

    // `spore run` refuses standalone platform and C ABI apps cleanly.
    let run_pf = spore(&["run", "examples/services/memory"]);
    assert!(!run_pf.status.success());
    assert!(
        String::from_utf8_lossy(&run_pf.stderr).contains("without an application entry"),
        "{run_pf:?}"
    );

    let run_app = spore(&["run", "examples/services"]);
    assert!(!run_app.status.success());
    assert!(
        String::from_utf8_lossy(&run_app.stderr).contains("targets C ABI"),
        "{run_app:?}"
    );

    // `spore build` emits all 4 artifacts for both standalone platform and C ABI app.
    for (target_path, expected_kind, expected_pkg) in [
        ("examples/services/memory", "platform", "memory"),
        ("examples/services", "application", "buffer"),
    ] {
        let out = tempfile::tempdir().unwrap();
        let fake_lib = tempfile::tempdir().unwrap();
        #[cfg(target_os = "macos")]
        let dyn_name = "libspore_cabi.dylib";
        #[cfg(not(target_os = "macos"))]
        let dyn_name = "libspore_cabi.so";
        fs::write(fake_lib.path().join(dyn_name), b"").unwrap();

        let build = Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(&root)
            .env("SPORE_CACHE", "off")
            .env("SPORE_CABI_LIB_DIR", fake_lib.path())
            .args(["build", target_path, "-o"])
            .arg(out.path())
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{target_path}: stdout={} stderr={}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );

        for name in [
            "spore.h",
            "memory_host.h",
            "spore-cabi.pc",
            "cabi-manifest.json",
        ] {
            assert!(out.path().join(name).is_file(), "missing {name}");
        }
        verify_c_header_compiles(out.path(), "memory_host.h");

        let host_h = fs::read_to_string(out.path().join("memory_host.h")).unwrap();
        assert!(host_h.contains("memory_expected_origin"), "{host_h}");
        assert!(host_h.contains("memory_start_run"), "{host_h}");

        let pc = fs::read_to_string(out.path().join("spore-cabi.pc")).unwrap();
        assert!(pc.contains("-Wl,-rpath,${libdir} -lspore_cabi"), "{pc}");
        assert!(pc.contains("Libs.private: "), "{pc}");
        assert!(pc.contains("Name: spore-cabi"), "{pc}");

        let manifest: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(out.path().join("cabi-manifest.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["kind"], expected_kind);
        assert_eq!(manifest["package"], expected_pkg);
        assert_eq!(manifest["prefix"], "memory");
        assert!(manifest["operations"]["open"].is_object());
        assert!(manifest["exports"]["run"].is_object());

        // Static-only library directory omits -Wl,-rpath.
        let static_lib = tempfile::tempdir().unwrap();
        fs::write(static_lib.path().join("libspore_cabi.a"), b"").unwrap();
        let build_static = Command::new(env!("CARGO_BIN_EXE_spore"))
            .current_dir(&root)
            .env("SPORE_CACHE", "off")
            .env("SPORE_CABI_LIB_DIR", static_lib.path())
            .args(["build", target_path, "-o"])
            .arg(out.path())
            .output()
            .unwrap();
        assert!(build_static.status.success(), "{build_static:?}");
        let pc_static = fs::read_to_string(out.path().join("spore-cabi.pc")).unwrap();
        assert!(!pc_static.contains("-Wl,-rpath"), "{pc_static}");
        assert!(
            pc_static.contains("Libs: -L${libdir} -lspore_cabi\n"),
            "{pc_static}"
        );
    }

    assert!(!root.join("examples/services/target").exists());
    assert!(!root.join("examples/services/memory/target").exists());
}

#[test]
fn cabi_build_default_outdir_and_error_rejections() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Platform without [platform.c-abi] or [build.c-abi] cannot run `spore build`.
    fs::create_dir_all(root.join("plain_pf/src")).unwrap();
    fs::write(
        root.join("plain_pf/spore.toml"),
        r#"
[package]
name = "plain-pf"
version = "0.1.0"
type = "platform"

[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["cli"]
target = "plain-v1"
"#,
    )
    .unwrap();
    fs::write(
        root.join("plain_pf/src/native.sp"),
        "pub extern fn emit(msg: Str) ~> Bool;",
    )
    .unwrap();
    fs::write(
        root.join("plain_pf/src/cli.sp"),
        "import native;\npub open static App = () ~> Int;\npub fn say(s: Str) ~> Bool { native.emit(s) }",
    )
    .unwrap();
    fs::write(
        root.join("plain_pf/src/bridge.sp"),
        "import cli;\ntype Exports { pub field run: () ~> Int; }\nfn connect(app: cli.App) -> Exports { Exports { run: app } }",
    )
    .unwrap();

    let missing_cfg = spore(&["build", root.join("plain_pf").to_str().unwrap()]);
    assert!(!missing_cfg.status.success());
    assert!(
        String::from_utf8_lossy(&missing_cfg.stderr)
            .contains("requires [platform.c-abi] or [build.c-abi]"),
        "{missing_cfg:?}"
    );

    // Build a C ABI application into default target/cabi and verify disallowed flags.
    let app_dir = root.join("app");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    fs::write(
        app_dir.join("spore.toml"),
        r#"
[package]
name = "demo"
version = "0.1.0"
type = "application"

[project]
platform = "plain-pf"
default-entry = "app"

[entries.app]
path = "main.sp"
binding = "main"

[build]
target = "c-abi"

[dependencies]
plain-pf = { path = "../plain_pf" }
"#,
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.sp"),
        "import cli;\nfn main() ~> Int { let _ = cli.say(\"hi\"); 0 }",
    )
    .unwrap();

    let default_build = Command::new(env!("CARGO_BIN_EXE_spore"))
        .current_dir(&app_dir)
        .env("SPORE_CACHE", "off")
        .arg("build")
        .output()
        .unwrap();
    assert!(default_build.status.success(), "{default_build:?}");
    let out = app_dir.join("target/cabi");
    for name in [
        "spore.h",
        "plain_pf_host.h",
        "spore-cabi.pc",
        "cabi-manifest.json",
    ] {
        assert!(out.join(name).is_file(), "missing {name}");
    }

    let with_perm = spore(&["build", app_dir.to_str().unwrap(), "--allow-argv-read"]);
    assert!(!with_perm.status.success());
    assert!(
        String::from_utf8_lossy(&with_perm.stderr)
            .contains("basic-cli permissions are unavailable for C ABI builds"),
        "{with_perm:?}"
    );

    // --host is rejected on C ABI builds even if the host profile itself matches.
    fs::write(
        root.join("provider.sp"),
        r#"
import ports;
pub type Output { pub field write_some: (List[Byte], Int) ~> Int; }
fn emit(out: Output, msg: Str) ~> Bool { let _ = msg; true }
pub fn provide(out: Output) -> ports.Provider {
    ports.Provider { emit: (msg: Str) ~> { emit(out, msg) } }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("host.toml"),
        r#"
[provider]
platform = { path = "plain_pf" }
target = "plain-v1"
source = "provider.sp"
factory = "provide"

[provider.inputs.out]
write_some = "stdout.write_some"
"#,
    )
    .unwrap();
    let with_host = spore(&[
        "build",
        app_dir.to_str().unwrap(),
        "--host",
        root.join("host.toml").to_str().unwrap(),
    ]);
    assert!(!with_host.status.success());
    assert!(
        String::from_utf8_lossy(&with_host.stderr)
            .contains("--host is unavailable for C ABI builds"),
        "{with_host:?}"
    );
}
