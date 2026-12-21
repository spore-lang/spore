//! Link the native application runtime once, while building the compiler.
//! The batch crate deliberately consumes the driver without its native feature.
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    if !cfg!(feature = "native") {
        return;
    }
    for path in [
        "../../Cargo.toml",
        "../../Cargo.lock",
        "../../stdlib",
        "../spore-batch",
        "../spore-rt",
        "../sporec-codegen",
        "../sporec-typeck",
        "../sporec-stdlib",
        "../sporec-parser",
        "../sporec-diagnostics",
        "Cargo.toml",
        "src",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    // Separate target directories avoid the outer Cargo build lock. Explicitly
    // select the target so that packaging also works with a host-side builder.
    let status = Command::new(env::var_os("CARGO").unwrap())
        .args([
            "build",
            "--offline",
            "--locked",
            "--release",
            "--manifest-path",
            "../spore-batch/Cargo.toml",
            "--bin",
            "spore-app",
            "--target",
            &target,
            "--target-dir",
        ])
        .arg(&out)
        .env_remove("OUT_DIR")
        .env_remove("CARGO_FEATURE_NATIVE")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .env("CARGO_PROFILE_RELEASE_STRIP", "symbols")
        .status()
        .expect("build the native application runtime");
    assert!(
        status.success(),
        "could not link the native application runtime"
    );
    let exe = if target.contains("windows") {
        "spore-app.exe"
    } else {
        "spore-app"
    };
    let runtime = fs::read(out.join(target).join("release").join(exe)).unwrap();
    let marker = b"Spore.Text.Slot1";
    let mut slots = runtime
        .windows(marker.len())
        .enumerate()
        .filter(|(_, w)| *w == marker);
    let offset = slots.next().expect("missing application text section").0;
    assert!(slots.next().is_none(), "ambiguous application text section");
    fs::write(out.join("runtime"), runtime).unwrap();
    fs::write(out.join("offset"), offset.to_string()).unwrap();
}
