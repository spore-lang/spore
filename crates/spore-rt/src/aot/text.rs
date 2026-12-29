//! The header, machine code and constant pool belong to the same executable.
//! This checksum detects accidental damage; it is not an authenticity check.
use super::{Data, Result};

pub const CAPACITY: usize = 4 * 1024 * 1024;
pub const HEADER: usize = 64;
const MAGIC: &[u8; 16] = b"Spore.Program.v1";

fn checksum(text: &[u8]) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&text[..32]);
    let payload = &text[HEADER..];

    // Keep startup independent of the global pool, including its thread
    // count and lifetime. Restricted hosts can still verify sequentially.
    #[cfg(feature = "parallel-verification")]
    if payload.len() >= 2 * 1024 * 1024
        && let Ok(cpus) = std::thread::available_parallelism()
        && cpus.get() > 1
        && let Ok(pool) = rayon_core::ThreadPoolBuilder::new()
            .num_threads(cpus.get().min(4))
            .build()
    {
        return pool.install(|| hasher.update_rayon(payload).finalize());
    }
    hasher.update(payload).finalize()
}

pub fn install(text: &mut [u8], code: &[u8], data: &[u8]) -> Result<()> {
    let end = HEADER + code.len() + data.len();
    if end > text.len() {
        return Err(format!(
            "native program requires {end} bytes, exceeds {CAPACITY}-byte text reservation"
        ));
    }
    text[..16].copy_from_slice(MAGIC);
    text[16..20].copy_from_slice(&(code.len() as u32).to_le_bytes());
    text[20..24].copy_from_slice(&(data.len() as u32).to_le_bytes());
    text[HEADER..HEADER + code.len()].copy_from_slice(code);
    text[HEADER + code.len()..end].copy_from_slice(data);
    let hash = checksum(&text[..end]);
    text[32..HEADER].copy_from_slice(hash.as_bytes());
    Ok(())
}

pub fn metadata(text: &[u8]) -> Result<&[u8]> {
    if text.len() < HEADER || &text[..16] != MAGIC {
        return Err("unlinked Spore runtime".into());
    }
    let length = |pos| u32::from_le_bytes(text[pos..pos + 4].try_into().unwrap()) as usize;
    let start = HEADER + length(16);
    let end = start + length(20);
    if end > text.len() || checksum(&text[..end]).as_bytes() != &text[32..HEADER] {
        return Err("damaged native application".into());
    }
    Ok(&text[start..end])
}

pub fn load(text: &[u8]) -> Result<Data> {
    let pool = metadata(text)?;
    let size = u32::from_le_bytes(text[16..20].try_into().unwrap()) as usize;
    let data: Data = postcard::from_bytes(pool).map_err(|e| e.to_string())?;
    if data.functions.is_empty()
        || data
            .functions
            .iter()
            .any(|f| f.offset >= size || f.offset % 16 != 0)
    {
        return Err("invalid native function table".into());
    }
    Ok(data)
}

#[test]
fn large_native_payloads_keep_the_original_checksum_and_validate_the_last_byte() {
    let code = vec![0x73; 2 * 1024 * 1024];
    let data = b"pool";
    let mut slot = vec![0; CAPACITY];
    install(&mut slot, &code, data).unwrap();
    let expected = blake3::Hasher::new()
        .update(&slot[..32])
        .update(&code)
        .update(data)
        .finalize();
    assert_eq!(&slot[32..HEADER], expected.as_bytes());
    assert_eq!(metadata(&slot).unwrap(), data);
    slot[HEADER + code.len() + data.len() - 1] ^= 1;
    assert!(metadata(&slot).is_err());
}

#[test]
fn damaged_code_lengths_and_constants_are_not_accepted_for_execution_or_rebuild() {
    let mut slot = [0; HEADER + 5];
    assert!(install(&mut slot, b"code", b"xy").is_err());
    install(&mut slot, b"code", b"x").unwrap();
    assert_eq!(metadata(&slot).unwrap(), b"x");
    for i in [16, 20, HEADER, HEADER + 4] {
        let mut damaged = slot;
        damaged[i] ^= 1;
        assert!(metadata(&damaged).is_err());
    }
}
