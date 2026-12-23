//! Private to the two executables that statically define `spore_text`.
use spore_rt::{
    Result, Runtime, Value,
    aot::{Frame, Program, SERVICES, Service, text},
};

unsafe extern "C" {
    static spore_text: [u8; super::TEXT_SIZE];
}

fn invoke(offset: usize, frame: &mut Frame<'_>) {
    type Function = extern "C" fn(&mut Frame<'_>, *const Service);
    // SAFETY: this is a private static link, not a user-provided address.
    // Only the compiler writes the table. Each entry is an aligned, relocation-
    // free Cranelift function with this target's C ABI, in the same text block.
    let f: Function = unsafe { std::mem::transmute(spore_text[text::HEADER + offset..].as_ptr()) };
    f(frame, SERVICES.as_ptr());
}

pub(super) fn load(
    request: fn(&mut Runtime, &str, Vec<Value>) -> Result<Value>,
) -> Result<Program> {
    // SAFETY: the assembly symbol reserves exactly TEXT_SIZE immutable bytes.
    let data = text::load(unsafe { &spore_text })?;
    // All closures, including suspended callbacks, share this constant pool.
    Ok(Program {
        data: Box::leak(Box::new(data)),
        invoke,
        request,
    })
}
