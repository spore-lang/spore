//! Opt-in Unix builder. Run from a trusted compiler checkout, not the app.
#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use sporec_driver::{build::Entry, cli, platform::Snapshot};
    use std::{env, fs, path::PathBuf, process::Command};

    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let (Some(root), Some(output), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: build-web PROJECT OUTPUT.wasm".into());
    };
    let parent = output.parent().ok_or("expected an output filename")?;
    let temp = tempfile::tempdir()?;
    let snapshot = Snapshot::load(&root).map_err(|e| e.to_string())?;
    if !spore_batch::cli::supports(snapshot.origin()) {
        return Err("expected a supported basic-cli project".into());
    }
    let checked = snapshot.check().map_err(|e| e.to_string())?;
    cli::report_warnings(&checked.sources, &checked.warnings, false);
    let program = checked.native(
        &spore_batch::cli::operations()?,
        Entry::Basic {
            read: true,
            output_file: false,
            terminal: false,
            exec: None,
        },
    )?;
    let image = temp.path().join("app");
    fs::write(&image, program.web()?)?;
    // A private target directory prevents concurrent builds from swapping
    // checked inputs or publishing a different application's module.
    let target = temp.path().join("target");
    let status = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "build",
            "--release",
            "--offline",
            "--locked",
            "-p",
            "spore-rt",
            "--example",
            "web",
            "--target",
            "wasm32-unknown-unknown",
            "--target-dir",
        ])
        .arg(&target)
        .env("SPORE_WEB_IMAGE", &image)
        .status()?;
    if !status.success() {
        return Err("could not build WebAssembly runtime".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let mut built =
        fs::File::open(target.join("wasm32-unknown-unknown/release/examples/web.wasm"))?;
    std::io::copy(&mut built, &mut file)?;
    file.persist_noclobber(&output)?;
    Ok(())
}

#[cfg(not(unix))]
fn main() -> Result<(), &'static str> {
    Err("the basic-cli project builder requires a Unix host")
}
