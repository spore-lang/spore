//! A host executable plus its checked IR. This is private to the producing
//! runtime, not an interchange format or an untrusted bytecode loader.
#[cfg(target_os = "macos")]
mod macho;

use crate::{cli::Permissions, exec::console, target::project};
use serde::{Deserialize, Serialize};
use sporec_driver::{CheckedFiles, check::Standalone, cli::report_warnings, platform::Checked};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAGIC: &[u8; 12] = b"Spore.App.v1";
const FOOTER: u64 = 24;

#[derive(Serialize, Deserialize)]
enum App {
    Script(Box<Standalone>),
    Project(Box<Checked>, Permissions),
}

impl App {
    fn run(self) -> Result<ExitCode> {
        let mut args = env::args_os();
        let name = args.next();
        match self {
            Self::Script(script) => {
                if args.next().is_some() {
                    return Err("standalone scripts do not accept arguments".into());
                }
                println!("{}", script.run()?);
                Ok(ExitCode::SUCCESS)
            }
            Self::Project(checked, permissions) => {
                let provider = console::link(*checked, &permissions)?;
                Ok(provider.run(name, args.collect(), &permissions))
            }
        }
    }
}

fn read(mut file: File) -> Result<Option<Vec<u8>>> {
    #[cfg(target_os = "macos")]
    let end = macho::payload_end(&mut file)?;
    #[cfg(not(target_os = "macos"))]
    let end = file.metadata()?.len();
    let Some(footer) = end.checked_sub(FOOTER) else {
        return Ok(None);
    };
    file.seek(SeekFrom::Start(footer))?;
    let mut len = [0; 8];
    let mut crc = [0; 4];
    let mut magic = [0; MAGIC.len()];
    file.read_exact(&mut len)?;
    file.read_exact(&mut crc)?;
    file.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Ok(None);
    }
    let len = u64::from_le_bytes(len);
    let offset = footer.checked_sub(len).ok_or("invalid Spore image size")?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0; usize::try_from(len)?];
    file.read_exact(&mut bytes)?;
    if crc32fast::hash(&bytes) != u32::from_le_bytes(crc) {
        return Err("damaged Spore image".into());
    }
    Ok(Some(bytes))
}

pub(crate) fn launch() -> Result<Option<ExitCode>> {
    let Some(bytes) = read(File::open(env::current_exe()?)?)? else {
        return Ok(None);
    };
    let app: App = postcard::from_bytes(&bytes)?;
    app.run().map(Some)
}

pub(crate) fn build(
    file: &str,
    output: Option<PathBuf>,
    permissions: Permissions,
) -> Result<PathBuf> {
    let (name, app) = if let Some(root) = project(file) {
        let checked = Checked::load(root).map_err(|e| e.to_string())?;
        report_warnings(&checked.sources, &checked.warnings, false);
        (
            checked.name().to_owned(),
            App::Project(Box::new(checked), permissions),
        )
    } else {
        if permissions != Permissions::default() {
            return Err("basic-cli permissions require a platform project".into());
        }
        let checked = CheckedFiles::check(&[file]).map_err(|e| e.to_string())?;
        report_warnings(&checked.sources, &checked.warnings, false);
        let name = Path::new(file)
            .file_stem()
            .ok_or("missing script name")?
            .to_string_lossy()
            .into_owned();
        (name, App::Script(Box::new(checked.into_standalone()?)))
    };
    let bytes = postcard::to_allocvec(&app)?;
    // Validate both directions of the native ABI without running the adapter.
    if let App::Project(checked, permissions) = app {
        console::link(*checked, &permissions)?;
    }
    let path = output
        .unwrap_or_else(|| Path::new("target").join(format!("{name}{}", env::consts::EXE_SUFFIX)));
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let temp = tempfile::NamedTempFile::new_in(parent)?.into_temp_path();
    let mut file = File::options().write(true).read(true).open(&temp)?;
    io::copy(&mut File::open(env::current_exe()?)?, &mut file)?;
    #[cfg(target_os = "macos")]
    macho::unsign(&temp, &mut file)?;
    let size = bytes.len() as u64 + FOOTER;
    let offset = file.seek(SeekFrom::End(0))?;
    let end = (offset + size).next_multiple_of(16);
    file.seek(SeekFrom::Start(end - size))?;
    file.write_all(&bytes)?;
    file.write_all(&(bytes.len() as u64).to_le_bytes())?;
    file.write_all(&crc32fast::hash(&bytes).to_le_bytes())?;
    file.write_all(MAGIC)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(target_os = "macos")]
    macho::sign(&temp, file, end)?;
    #[cfg(not(target_os = "macos"))]
    drop(file);
    if read(File::open(&temp)?)?.as_deref() != Some(&bytes) {
        return Err("could not verify bundled image".into());
    }
    if path.try_exists()? {
        if !path.is_file() || path.is_symlink() || read(File::open(&path)?)?.is_none() {
            return Err(format!("refusing to overwrite {}", path.display()).into());
        }
        temp.persist(&path)?;
    } else {
        temp.persist_noclobber(&path)?;
    }
    Ok(path)
}
