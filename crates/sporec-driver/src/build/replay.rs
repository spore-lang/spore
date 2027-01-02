//! Observe the final signed artifact, using the same slot and ABI as spore-app.
//! Instruction semantics and closure application live in the Agda replay.
use super::{APP, CheckedFiles, Host, Result, Target, build, link, slots, text};
use spore_rt::aot::{Api, Data, SERVICES};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

fn create(dir: &Path, module: &str, body: &str) -> Result<()> {
    let mut file = File::create_new(dir.join(format!("{module}.agda")))?;
    writeln!(
        file,
        "{{-# OPTIONS --safe --without-K #-}}\nmodule {module} where\n{body}"
    )?;
    Ok(())
}

fn api() -> String {
    let mut declarations = format!(
        "open import Foundation using (ℕ; suc; zero)\nservice-count : ℕ\nservice-count = {}\n",
        SERVICES.len()
    );
    macro_rules! emit {
        ($($name:ident),+) => {
            $(
                let i = Api::$name as usize;
                writeln!(declarations, "pattern {} = {}zero{}", stringify!($name),
                    "suc (".repeat(i), ")".repeat(i)).unwrap();
            )+
        }
    }
    emit!(
        Unit,
        Bool,
        Int,
        Level,
        Parameter,
        Arg,
        Capture,
        Copy,
        Push,
        Closure,
        Global,
        Call,
        Tail,
        Return,
        Record,
        Field,
        Tag,
        IsBool,
        IntAdd,
        IntSubtract
    );
    declarations
}

fn literal(s: &str) -> String {
    assert!(
        s.bytes()
            .all(|c| (32..=126).contains(&c) || matches!(c, b'\t' | b'\r' | b'\n'))
    );
    format!("{s:?}")
}

fn list<T: std::fmt::Display>(xs: impl IntoIterator<Item = T>) -> String {
    let mut out = String::from("(");
    for x in xs {
        write!(out, "{x} ∷ ").unwrap();
    }
    out.push_str("[])");
    out
}

fn words(code: &[u8]) -> String {
    assert!(code.len().is_multiple_of(4));
    code.chunks(64)
        .map(|chunk| {
            list(
                chunk
                    .chunks_exact(4)
                    .map(|w| format!("0x{:08x}", u32::from_le_bytes(w.try_into().unwrap()))),
            )
        })
        .collect::<Vec<_>>()
        .join(" ++\n  ")
}

fn observe(binary: &[u8]) -> Result<String> {
    let (slot, data) = slots(binary.len())
        .find_map(|range| {
            let slot = &binary[range];
            text::load(slot).ok().map(|data| (slot, data))
        })
        .ok_or("no linked application in this runtime")?;
    let metadata = text::metadata(slot)?;
    let size = u32::from_le_bytes(slot[16..20].try_into()?) as usize;
    let code = &slot[text::HEADER..text::HEADER + size];
    let Data {
        strings,
        keys,
        functions,
        ..
    } = data;
    assert_eq!(functions[0].offset, 0);
    let mut out = String::from("open import ManagedImage\n");
    for (i, f) in functions.iter().enumerate() {
        let end = functions.get(i + 1).map_or(size, |next| next.offset);
        let block = code
            .get(f.offset..end)
            .filter(|b| !b.is_empty())
            .ok_or("invalid block")?;
        writeln!(
            out,
            "\nf{i} : Function\nf{i} = function {} (\n  {})",
            f.slots,
            words(block)
        )?;
    }
    writeln!(
        out,
        "\nprogram : Image\nprogram = image (pool {} {})\n  {}",
        list(strings.iter().map(|s| literal(s))),
        list(keys.iter().map(list)),
        list((0..functions.len()).map(|i| format!("f{i}")))
    )?;
    // Independently print the physical bytes without consulting the
    // function table. Agda checks byte order, offsets and postcard data.
    let physical = code
        .chunks(64)
        .map(|chunk| {
            list(
                chunk
                    .chunks_exact(4)
                    .map(|w| format!("le32 {} {} {} {}", w[0], w[1], w[2], w[3])),
            )
        })
        .collect::<Vec<_>>()
        .join(" ++\n  ");
    writeln!(
        out,
        "\ncode data-bytes prefix : List ℕ\ncode =\n  {physical}\ndata-bytes = {}\nprefix = {}",
        list(metadata),
        list(&slot[..32])
    )?;
    writeln!(
        out,
        "\ncapacity : ℕ\ncapacity = {}\n\nloaded : Mounted program capacity prefix\nloaded = mounted refl refl",
        slot.len()
    )?;
    writeln!(
        out,
        "\nexact : Matches program code data-bytes\nexact = matches refl refl"
    )?;
    Ok(out)
}

#[test]
fn slot_bytes_and_decoded_words_are_independent_observations() -> Result<()> {
    use spore_rt::aot::{Entry, Function, Script, encode};

    let table = encode(&Data {
        entry: Entry::Script(Script::Function),
        strings: vec!["line\n\"quoted\"".into()],
        keys: vec![],
        view: Default::default(),
        functions: vec![Function {
            offset: 0,
            slots: 2,
        }],
    })?;
    // No execution. This also exercises extraction on non-Arm CI hosts.
    let mut binary = super::assemble(&[120, 86, 52, 18], &table)?;
    let observed = observe(&binary)?;
    assert!(observed.contains("function 2 (\n  (0x12345678 ∷ [])"));
    assert!(observed.contains("le32 120 86 52 18"));
    assert!(observed.contains(r#""line\n\"quoted\"""#));
    binary[super::TEMPLATES[0].slot().start + text::HEADER] ^= 1;
    assert!(observe(&binary).is_err());
    Ok(())
}

#[test]
#[ignore = "requires an Apple Silicon program via mise run replay:native"]
fn emit() -> Result<()> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err("native replay requires an Apple Silicon Mac".into());
    }
    let dir =
        PathBuf::from(std::env::var_os("SPORE_REPLAY_DIR").ok_or("missing private directory")?);
    let source = dir.join("main.sp");
    let path = source.to_str().ok_or("non-UTF-8 path")?;
    let input = fs::read_to_string(&source)?;
    let checked = CheckedFiles::check(&[path]).map_err(|_| "application was not accepted")?;
    let interpreted = checked.run()?;
    let app = dir.join(APP);
    assert_eq!(build(path, &app, Target::Managed), ExitCode::SUCCESS);
    let binary = fs::read(&app)?;
    let mut facts = observe(&binary)?;

    // Replay the uncached link from the image used by the interpreter.
    // Include the runtime, code signature and padding in this comparison.
    let fresh = tempfile::tempdir_in(&dir)?;
    link(fresh.path(), checked.native(Host::Pure)?)?;
    if fs::read(fresh.path().join(APP))? != binary {
        return Err("published executable differs from the fresh link".into());
    }
    let output = Command::new(&app).output()?;
    assert!(output.status.success() && output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout)?;
    assert_eq!(stdout, format!("{interpreted}\n"));
    assert_eq!(input, fs::read_to_string(source)?);
    assert!(fs::read(app)? == binary);
    writeln!(
        facts,
        "\nsource interpreted stdout : String\nsource = {}\ninterpreted = {}\nstdout = {}",
        literal(&input),
        literal(&interpreted),
        literal(&stdout)
    )?;
    create(&dir, "ManagedApi", &api())?;
    create(&dir, "ObservedImage", &facts)?;
    eprintln!(
        "Replayed {} bytes, BLAKE3 {}, output {interpreted}",
        binary.len(),
        blake3::hash(&binary)
    );
    Ok(())
}
