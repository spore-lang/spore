//! Prelink the native application runtimes while building the compiler.
//! The batch crate deliberately consumes the driver without its native feature.
use blake3::Hasher;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn field(hash: &mut Hasher, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes())
        .update(bytes);
}

fn sources(hash: &mut Hasher, path: &Path) {
    if path.is_dir() {
        let mut children: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        children.sort_unstable();
        for child in children {
            if child
                .file_name()
                .unwrap()
                .as_encoded_bytes()
                .starts_with(b".")
            {
                continue;
            }
            if child.is_file() || (child.is_dir() && !child.is_symlink()) {
                sources(hash, &child);
            }
        }
    } else {
        field(hash, path.as_os_str().as_encoded_bytes());
        field(hash, &fs::read(path).unwrap());
    }
}

// Bind the frontend as well as the embedded runtime. A checker-only change
// can invalidate a proof even when it produces exactly the same machine code.
fn compiler_id(runtimes: blake3::Hash) -> blake3::Hash {
    let mut hash = Hasher::new();
    for path in [
        "../../Cargo.toml",
        "../../Cargo.lock",
        "../../stdlib",
        "build.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
        sources(&mut hash, Path::new(path));
    }
    for krate in [
        "spore",
        "spore-batch",
        "spore-numeric",
        "spore-rt",
        "sporec-codegen",
        "sporec-exec",
        "sporec-interp",
        "sporec-typeck",
        "sporec-stdlib",
        "sporec-parser",
        "sporec-diagnostics",
        "sporec-driver",
    ] {
        for input in ["Cargo.toml", "src"] {
            let path = Path::new("..").join(krate).join(input);
            println!("cargo:rerun-if-changed={}", path.display());
            sources(&mut hash, &path);
        }
    }
    for name in [
        "TARGET",
        "PROFILE",
        "OPT_LEVEL",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_CFG_TARGET_FEATURE",
    ] {
        field(&mut hash, env::var(name).unwrap_or_default().as_bytes());
    }
    let rustc = Command::new(env::var_os("RUSTC").unwrap())
        .arg("-vV")
        .output()
        .unwrap();
    assert!(rustc.status.success());
    field(&mut hash, &rustc.stdout);
    hash.update(runtimes.as_bytes()).finalize()
}

fn main() {
    if !cfg!(feature = "native") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    let mut templates = String::from("&[\n");
    let mut runtimes = Hasher::new();
    const MIB: usize = 1024 * 1024;
    for size in [256 * 1024, 4 * MIB, 16 * MIB, 32 * MIB] {
        let runtime = prelink(&target, &out, size);
        field(&mut runtimes, &runtime);
        // Keep the exact linked layout, without embedding megabytes of
        // padding in every compiler binary. No object-file rewriting.
        let marker = b"Spore.Text.Slot1";
        let mut slots = runtime
            .windows(marker.len())
            .enumerate()
            .filter(|(_, w)| *w == marker);
        let start = slots.next().expect("missing application text section").0;
        assert!(slots.next().is_none(), "ambiguous application text section");
        assert!(
            runtime[start + marker.len()..start + size]
                .iter()
                .all(|&b| b == 0)
        );
        fs::write(out.join(format!("prefix-{size}")), &runtime[..start]).unwrap();
        fs::write(out.join(format!("suffix-{size}")), &runtime[start + size..]).unwrap();
        templates.push_str(&format!(
            "Template {{ prefix: include_bytes!(\"prefix-{size}\"), capacity: {size}, suffix: include_bytes!(\"suffix-{size}\") }},\n"
        ));
    }
    templates.push(']');
    fs::write(out.join("templates.rs"), templates).unwrap();
    fs::write(
        out.join("compiler-id"),
        compiler_id(runtimes.finalize()).as_bytes(),
    )
    .unwrap();
}

fn prelink(target: &str, out: &Path, size: usize) -> Vec<u8> {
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
            target,
            "--target-dir",
        ])
        .arg(out)
        .env("SPORE_APP_TEXT_BYTES", size.to_string())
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
    fs::read(out.join(target).join("release").join(exe)).unwrap()
}
