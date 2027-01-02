use super::*;
use std::path::PathBuf;

fn write_files(root: &std::path::Path, files: &[(&str, &str)]) {
    for (rel, content) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
}

fn platform_files(manifest: &str) -> [(&'static str, &str); 4] {
    [
        ("spore.toml", manifest),
        ("src/api.sp", API),
        ("src/bridge.sp", BRIDGE),
        ("src/native.sp", HOST),
    ]
}

#[test]
fn standalone_platform_checks_audits_and_emits_all_four_cabi_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let pf = r#"
[package]
name = "my-dev"
version = "0.2.0"
type = "platform"

[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "dev-v1"

[platform.c-abi]
prefix = "my_dev"
"#;
    write_files(dir.path(), &platform_files(pf));

    let snapshot = Snapshot::load(dir.path()).unwrap();
    assert!(snapshot.is_platform_only());
    assert!(snapshot.cabi_build().is_some());
    let host_err = snapshot
        .clone()
        .with_host(dir.path().join("host.toml").as_path());
    assert!(
        host_err
            .err()
            .unwrap()
            .to_string()
            .contains("--host requires an application")
    );

    let checked = snapshot.check().unwrap();
    assert!(checked.is_platform_only());
    let audit = checked.audit();
    assert_eq!(audit.entry, None);
    assert_eq!(audit.externs.len(), 1);
    assert_eq!(audit.unresolved, 1);

    let artifacts = checked.emit_cabi_artifacts(None).unwrap();
    assert_eq!(
        artifacts.out_dir,
        dir.path().canonicalize().unwrap().join("target/cabi")
    );
    let expected = [
        "spore.h",
        "my_dev_host.h",
        "spore-cabi.pc",
        "cabi-manifest.json",
    ];
    for name in expected {
        assert!(artifacts.out_dir.join(name).is_file(), "missing {name}");
    }

    let header = fs::read_to_string(artifacts.out_dir.join("my_dev_host.h")).unwrap();
    assert!(header.contains("typedef struct MyDevHostOps"));
    assert!(header.contains("my_dev_register_bindings"));
    assert!(header.contains("SPORE_CABI_VERSION_MAJOR != 0u"));

    let manifest_json: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(artifacts.out_dir.join("cabi-manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest_json["schema_version"], 1);
    assert_eq!(manifest_json["c_abi_version"], "0.1");
    assert_eq!(manifest_json["kind"], "platform");
    assert_eq!(manifest_json["prefix"], "my_dev");
    assert_eq!(manifest_json["files"]["header"], "my_dev_host.h");
    assert_eq!(manifest_json["files"]["sdk_header"], "spore.h");
    assert_eq!(manifest_json["files"]["pkg_config"], "spore-cabi.pc");
    assert!(manifest_json["operations"]["write"].is_object());
    assert!(manifest_json["exports"]["send"].is_object());

    #[cfg(feature = "native")]
    {
        let native_err = checked
            .native(&bindings(), sporec_driver::build::Entry::Console)
            .err()
            .unwrap();
        assert!(
            native_err.contains("without an application entry"),
            "{native_err}"
        );
    }

    let origin = checked.origin().clone();
    let link_err = checked.link(&origin, bindings()).err().unwrap().to_string();
    assert!(
        link_err.contains("without an application entry"),
        "{link_err}"
    );
}

#[test]
fn app_cabi_config_inherits_prefix_normalizes_hyphen_and_respects_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let app_manifest = r#"
[package]
name = "sample-app"
version = "0.1.0"
type = "application"

[project]
platform = "my-device"
default-entry = "go"

[entries.go]
path = "main.sp"
binding = "main"

[dependencies]
my-device = { path = "platform" }
"#;
    let pf_with_cabi = r#"
[package]
name = "my-device"
version = "1.0.0"
type = "platform"

[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "dev-v1"

[platform.c-abi]
prefix = "custom_dev"
"#;
    write_files(
        dir.path(),
        &[("spore.toml", app_manifest), ("src/main.sp", MAIN)],
    );
    write_files(&dir.path().join("platform"), &platform_files(pf_with_cabi));

    // App automatically inherits C ABI target & prefix from [platform.c-abi] without `[build]`.
    let checked = Checked::load(dir.path()).unwrap();
    assert!(!checked.is_platform_only());
    let spec = checked.cabi_build().unwrap();
    assert_eq!(spec.prefix, "custom_dev");
    assert_eq!(spec.header, "custom_dev_host.h");
    assert_eq!(spec.out_dir, PathBuf::from("target/cabi"));

    // Explicit `[build] target = "executable"` opts out even when `[platform.c-abi]` is present.
    fs::write(
        dir.path().join("spore.toml"),
        format!("{app_manifest}\n[build]\ntarget = \"executable\"\n"),
    )
    .unwrap();
    assert!(Checked::load(dir.path()).unwrap().cabi_build().is_none());

    // When platform omits [platform.c-abi], app `[build] target = "c-abi"` normalizes hyphenated platform name.
    let pf_manifest = r#"
[package]
name = "my-device"
version = "1.0.0"
type = "platform"

[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "dev-v1"
"#;
    write_files(
        dir.path(),
        &[(
            "spore.toml",
            &format!("{app_manifest}\n[build]\ntarget = \"c-abi\"\n"),
        )],
    );
    write_files(&dir.path().join("platform"), &platform_files(pf_manifest));

    let checked = Checked::load(dir.path()).unwrap();
    assert!(!checked.is_platform_only());
    let spec = checked.cabi_build().unwrap();
    assert_eq!(spec.prefix, "my_device");
    assert_eq!(spec.header, "my_device_host.h");
    assert_eq!(spec.out_dir, PathBuf::from("target/cabi"));

    // Custom [build.c-abi] overrides without repeating `target = "c-abi"`.
    let custom_manifest = r#"
[package]
name = "sample-app"
version = "0.1.0"
type = "application"

[project]
platform = "my-device"
default-entry = "go"

[entries.go]
path = "main.sp"
binding = "main"

[build.c-abi]
out-dir = "gen/c"
prefix = "custom"
header = "custom_api.h"
sdk-header = false
pkg-config = false

[dependencies]
my-device = { path = "platform" }
"#;
    fs::write(dir.path().join("spore.toml"), custom_manifest).unwrap();
    let checked = Checked::load(dir.path()).unwrap();
    let artifacts = checked.emit_cabi_artifacts(None).unwrap();
    assert_eq!(
        artifacts.out_dir,
        dir.path().canonicalize().unwrap().join("gen/c")
    );
    assert!(artifacts.out_dir.join("custom_api.h").is_file());
    assert!(artifacts.out_dir.join("cabi-manifest.json").is_file());
    assert!(!artifacts.out_dir.join("spore.h").exists());
    assert!(!artifacts.out_dir.join("spore-cabi.pc").exists());
    let manifest_json: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(artifacts.out_dir.join("cabi-manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest_json["kind"], "application");
    assert!(manifest_json["files"]["sdk_header"].is_null());
    assert!(manifest_json["files"]["pkg_config"].is_null());
}

#[test]
fn rejects_invalid_manifest_build_configurations_and_unsafe_paths() {
    let p = Project::new();

    // Library package cannot declare [build].
    p.write(
        "lib/spore.toml",
        r#"
[package]
name = "lib"
version = "0.1.0"
type = "package"

[build]
target = "c-abi"
"#,
    );
    p.write("lib/src/helper.sp", "pub static n = 1;");
    p.write("spore.toml", &format!("{APP}\nlib = {{ path = \"lib\" }}"));
    assert!(Snapshot::load(p.0.path()).is_err());

    // Application with target = "executable" + [build.c-abi] is rejected.
    p.write(
        "spore.toml",
        &format!("{APP}\n[build]\ntarget = \"executable\"\n[build.c-abi]\nprefix = \"ok\""),
    );
    assert!(Snapshot::load(p.0.path()).is_err());

    // Unsafe [build.c-abi] values are rejected.
    for bad in [
        "[build]\ntarget = \"c-abi\"\n[build.c-abi]\nout-dir = \"../escape\"",
        "[build]\ntarget = \"c-abi\"\n[build.c-abi]\nout-dir = \"/tmp/cabi\"",
        "[build]\ntarget = \"c-abi\"\n[build.c-abi]\nout-dir = \"./target/cabi\"",
        "[build]\ntarget = \"c-abi\"\n[build.c-abi]\nheader = \"spore.h\"",
        "[build]\ntarget = \"c-abi\"\n[build.c-abi]\nheader = \"../bad.h\"",
        "[build]\ntarget = \"c-abi\"\n[build.c-abi]\nprefix = \"1bad\"",
    ] {
        p.write("spore.toml", &format!("{APP}\n{bad}"));
        assert!(Snapshot::load(p.0.path()).is_err(), "{bad}");
    }

    // Platform cannot use target = "executable" or bad [platform.c-abi] prefix.
    p.write(
        "third-party/spore.toml",
        &format!("{PLATFORM}\n[build]\ntarget = \"executable\""),
    );
    assert!(Snapshot::load(&p.0.path().join("third-party")).is_err());

    p.write(
        "third-party/spore.toml",
        &format!("{PLATFORM}\n[platform.c-abi]\nprefix = \"bad-prefix\""),
    );
    assert!(Snapshot::load(&p.0.path().join("third-party")).is_err());

    // Standalone platform depending on another platform is rejected.
    let multi = tempfile::tempdir().unwrap();
    write_files(
        multi.path(),
        &platform_files(&format!(
            "{PLATFORM}\n[platform.c-abi]\nprefix = \"pf\"\n[dependencies]\nother = {{ path = \"other\" }}"
        )),
    );
    write_files(
        &multi.path().join("other"),
        &platform_files(&PLATFORM.replace("device", "other")),
    );
    let err = Snapshot::load(multi.path()).err().unwrap().to_string();
    assert!(err.contains("cannot depend on platform"), "{err}");

    // Standalone platform depending on a platform-specific library is rejected.
    let with_pf_lib = tempfile::tempdir().unwrap();
    write_files(
        with_pf_lib.path(),
        &platform_files(&format!(
            "{PLATFORM}\n[platform.c-abi]\nprefix = \"pf\"\n[dependencies]\nhelper = {{ path = \"helper\" }}"
        )),
    );
    write_files(
        &with_pf_lib.path().join("helper"),
        &[
            (
                "spore.toml",
                "[package]\nname = \"helper\"\nversion = \"0.1.0\"\ntype = \"package\"\n[project]\nplatform = \"device\"\n",
            ),
            ("src/mod.sp", "pub static x = 1;"),
        ],
    );
    assert!(Snapshot::load(with_pf_lib.path()).is_err());
}

#[cfg(unix)]
#[test]
fn cabi_writer_refuses_symlinks_and_non_directory_overrides() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let pf = format!("{PLATFORM}\n[platform.c-abi]\nprefix = \"dev\"");
    write_files(dir.path(), &platform_files(&pf));

    let checked = Checked::load(dir.path()).unwrap();

    // Symlink in out-dir path is refused.
    fs::create_dir_all(dir.path().join("target")).unwrap();
    symlink(outside.path(), dir.path().join("target/cabi")).unwrap();
    let err = checked.emit_cabi_artifacts(None).unwrap_err();
    assert!(err.contains("non-directory"), "{err}");
    fs::remove_file(dir.path().join("target/cabi")).unwrap();

    // Override pointing to a regular file is refused.
    let reg = outside.path().join("file.txt");
    fs::write(&reg, "keep").unwrap();
    let err = checked.emit_cabi_artifacts(Some(&reg)).unwrap_err();
    assert!(err.contains("non-directory"), "{err}");

    // Symlinked target file inside out-dir is refused.
    fs::create_dir_all(dir.path().join("target/cabi")).unwrap();
    let secret = outside.path().join("secret.h");
    fs::write(&secret, "untouched").unwrap();
    symlink(&secret, dir.path().join("target/cabi/dev_host.h")).unwrap();
    let err = checked.emit_cabi_artifacts(None).unwrap_err();
    assert!(err.contains("non-file"), "{err}");
    assert_eq!(fs::read_to_string(&secret).unwrap(), "untouched");
}

#[test]
fn multi_target_platform_manifest_with_c_abi_loads_and_emits() {
    let dir = tempfile::tempdir().unwrap();
    let multi = r#"
[package]
name = "multi-dev"
version = "0.3.0"

[platform]
path = "pf"
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "multi-v1"

[platform.c-abi]
prefix = "multi_dev"
"#;
    write_files(
        dir.path(),
        &[
            ("spore.toml", multi),
            ("pf/api.sp", API),
            ("pf/bridge.sp", BRIDGE),
            ("pf/native.sp", HOST),
        ],
    );

    let checked = Checked::load(dir.path()).unwrap();
    assert!(checked.is_platform_only());
    let artifacts = checked.emit_cabi_artifacts(None).unwrap();
    assert!(artifacts.out_dir.join("multi_dev_host.h").is_file());
    assert!(artifacts.out_dir.join("spore.h").is_file());

    // Multi-target standalone platform with dependencies requires a tool target.
    let with_deps = format!("{multi}\n[platform.dependencies]\nutil = \"^1.0\"\n");
    fs::write(dir.path().join("spore.toml"), with_deps).unwrap();
    let err = Snapshot::load(dir.path()).err().unwrap().to_string();
    assert!(
        err.contains(
            "standalone multi-target platform packages with dependencies require a tool target"
        ),
        "{err}"
    );
}

#[test]
fn float_and_option_platform_values_and_lifecycle_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    write_files(
        dir.path(),
        &[
            (
                "spore.toml",
                r#"
[package]
name = "num-app"
version = "0.1.0"
type = "application"

[project]
platform = "num-pf"
default-entry = "app"

[entries.app]
path = "main.sp"
binding = "main"

[dependencies]
num-pf = { path = "platform" }
"#,
            ),
            (
                "src/main.sp",
                r#"
import api;
import numeric;

fn main(x: Option[numeric.F64]) ~> Option[numeric.F64] {
    match x {
        Option.None {} => Option[numeric.F64].None {},
        Option.Some { value: let v } => api.scale(v, x),
    }
}
"#,
            ),
            (
                "platform/spore.toml",
                r#"
[package]
name = "num-pf"
version = "0.1.0"
type = "platform"

[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "num-v1"

[platform.c-abi]
prefix = "num_pf"
"#,
            ),
            (
                "platform/src/native.sp",
                r#"
import numeric;
pub extern fn scale(x: numeric.F64, factor: Option[numeric.F64]) ~> Option[numeric.F64];
"#,
            ),
            (
                "platform/src/api.sp",
                r#"
import native;
import numeric;
pub open static App = Option[numeric.F64] ~> Option[numeric.F64];
pub fn scale(x: numeric.F64, factor: Option[numeric.F64]) ~> Option[numeric.F64] {
    native.scale(x, factor)
}
"#,
            ),
            (
                "platform/src/bridge.sp",
                r#"
import api;
import numeric;
type Exports {
    pub field eval: Option[numeric.F64] ~> Option[numeric.F64];
}
fn connect(app: api.App) -> Exports {
    Exports { eval: app }
}
"#,
            ),
        ],
    );

    let checked = Checked::load(dir.path()).unwrap();
    let origin = checked.origin().clone();
    assert!(origin.matches_logical(&Origin {
        root: PathBuf::from("/different/root"),
        ..origin.clone()
    }));

    let mut host = Bindings::<Option<Wake>>::new();
    host.export(
        "eval",
        Signature::runtime(
            [Abi::Option(Box::new(Abi::Float))],
            Abi::Option(Box::new(Abi::Float)),
        ),
    )
    .unwrap();
    host.operation(
        "scale",
        Signature::runtime(
            [Abi::Float, Abi::Option(Box::new(Abi::Float))],
            Abi::Option(Box::new(Abi::Float)),
        ),
        |pending, args, wake| {
            let [DataValue::Float(xb), opt] = args.as_slice() else {
                panic!("unexpected args");
            };
            let DataValue::Some(inner) = opt else {
                return Ok(Poll::Ready(DataValue::None(Abi::Float)));
            };
            let DataValue::Float(fb) = &**inner else {
                panic!("unexpected inner float");
            };
            assert!(wake.id() != 0);
            if f64::from_bits(*xb) < 0.0 {
                *pending = Some(wake);
                return Ok(Poll::Pending);
            }
            Ok(Poll::Ready(DataValue::Some(Box::new(DataValue::Float(
                (f64::from_bits(*xb) * f64::from_bits(*fb)).to_bits(),
            )))))
        },
    )
    .unwrap();

    let program = checked.link(&origin, host).unwrap();
    let mut inst = program.instantiate(None).unwrap();
    assert_eq!(inst.status(), InstanceState::Idle);

    // None round-trips synchronously.
    let res_none = inst
        .start("eval", vec![DataValue::None(Abi::Float)])
        .unwrap();
    assert_eq!(res_none, Progress::Returned(DataValue::None(Abi::Float)));

    // Positive float squares itself.
    let res_pos = inst
        .start(
            "eval",
            vec![DataValue::Some(Box::new(DataValue::Float(
                3.0_f64.to_bits(),
            )))],
        )
        .unwrap();
    assert_eq!(
        res_pos,
        Progress::Returned(DataValue::Some(Box::new(DataValue::Float(
            9.0_f64.to_bits()
        ))))
    );

    // Negative float suspends, tracks InstanceState::Waiting and matching wake.id(), then resumes.
    let Progress::Waiting(wake) = inst
        .start(
            "eval",
            vec![DataValue::Some(Box::new(DataValue::Float(
                (-2.0_f64).to_bits(),
            )))],
        )
        .unwrap()
    else {
        panic!("expected Waiting");
    };
    assert_eq!(inst.status(), InstanceState::Waiting);
    let stored = inst.state().as_ref().unwrap();
    assert_eq!(stored.id(), wake.id());

    let resumed = inst
        .resume(
            &wake,
            DataValue::Some(Box::new(DataValue::Float(42.5_f64.to_bits()))),
        )
        .unwrap();
    assert_eq!(
        resumed,
        Progress::Returned(DataValue::Some(Box::new(DataValue::Float(
            42.5_f64.to_bits()
        ))))
    );
    assert_eq!(inst.status(), InstanceState::Idle);
    inst.close().unwrap();
    assert_eq!(inst.status(), InstanceState::Closed);
}
