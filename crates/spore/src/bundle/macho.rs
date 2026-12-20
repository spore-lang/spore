//! macOS signs the whole Mach-O up to LC_CODE_SIGNATURE. Keep the image
//! inside __LINKEDIT, before the new signature, on thin 64-bit hosts.
use super::*;
use std::process::Command;

fn command(file: &mut File, kind: u32) -> Result<Option<u64>> {
    file.rewind()?;
    let mut header = [0; 32];
    file.read_exact(&mut header)?;
    if header[..4] != 0xfeedfacf_u32.to_le_bytes() {
        return Err("expected a thin 64-bit Mach-O executable".into());
    }
    let mut pos = 32;
    for _ in 0..u32::from_le_bytes(header[16..20].try_into()?) {
        file.seek(SeekFrom::Start(pos))?;
        let mut cmd = [0; 8];
        file.read_exact(&mut cmd)?;
        let size = u32::from_le_bytes(cmd[4..].try_into()?);
        if size < 8 {
            return Err("invalid Mach-O load command".into());
        }
        if cmd[..4] == kind.to_le_bytes() {
            if kind == 0x1d {
                return Ok(Some(pos));
            }
            let mut name = [0; 16];
            file.read_exact(&mut name)?;
            if &name[..11] == b"__LINKEDIT\0" {
                return Ok(Some(pos));
            }
        }
        pos += u64::from(size);
    }
    Ok(None)
}

pub(super) fn payload_end(file: &mut File) -> Result<u64> {
    if command(file, 0x1d)?.is_none() {
        return Ok(file.metadata()?.len());
    }
    let mut offset = [0; 4];
    file.read_exact(&mut offset)?;
    Ok(u32::from_le_bytes(offset).into())
}

fn codesign(path: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new("/usr/bin/codesign")
        .args(args)
        .arg(path)
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(())
}

pub(super) fn unsign(path: &Path, file: &mut File) -> Result<()> {
    if command(file, 0x1d)?.is_some() {
        codesign(path, &["--remove-signature"])?;
        *file = File::options().read(true).write(true).open(path)?;
    }
    Ok(())
}

pub(super) fn sign(path: &Path, mut file: File, end: u64) -> Result<()> {
    let segment = command(&mut file, 0x19)?.ok_or("missing Mach-O __LINKEDIT")?;
    file.seek(SeekFrom::Start(segment + 40))?;
    let mut offset = [0; 8];
    file.read_exact(&mut offset)?;
    let size = end
        .checked_sub(u64::from_le_bytes(offset))
        .ok_or("invalid __LINKEDIT range")?;
    file.write_all(&size.to_le_bytes())?;
    file.seek(SeekFrom::Start(segment + 32))?;
    file.write_all(&size.next_multiple_of(16384).to_le_bytes())?;
    drop(file);
    codesign(path, &["--sign", "-", "--identifier", "org.spore-lang.app"])?;
    codesign(path, &["--verify", "--strict"])
}
