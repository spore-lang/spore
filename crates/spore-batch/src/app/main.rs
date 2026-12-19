//! Prelinked application runtime. The compiler fills this executable's text
//! reservation before signing it. No file lookup, dynamic loading, or writable
//! executable mapping is needed at startup.
mod provider;
use spore_rt::{
    Result, Runtime,
    aot::{
        Entry, Frame, Program, SERVICES, Service,
        text::{self, CAPACITY, HEADER},
    },
};
use std::{env, io::Write, process::ExitCode};

core::arch::global_asm!(
    ".text",
    ".p2align 6",
    ".globl spore_text",
    ".globl _spore_text",
    "spore_text:",
    "_spore_text:",
    ".ascii \"Spore.Text.Slot1\"",
    ".space {rest}",
    rest = const CAPACITY - 16,
);

unsafe extern "C" {
    static spore_text: [u8; CAPACITY];
}

fn invoke(offset: usize, frame: &mut Frame<'_>) {
    type Function = extern "C" fn(&mut Frame<'_>, *const Service);
    // SAFETY: this is a private static link, not a user-provided address.
    // Only the compiler writes the table. Each entry is an aligned, relocation-
    // free Cranelift function with this target's C ABI, in the same text block.
    let f: Function = unsafe { std::mem::transmute(spore_text[HEADER + offset..].as_ptr()) };
    f(frame, SERVICES.as_ptr());
}

fn run() -> Result<u8> {
    // SAFETY: the assembly symbol reserves exactly CAPACITY immutable bytes.
    let data = text::load(unsafe { &spore_text })?;
    // One immutable constant pool lives as long as the application and all
    // closures, including suspended callbacks retaining record labels.
    let program = Program {
        data: Box::leak(Box::new(data)),
        invoke,
        request: provider::request,
    };
    let mut vm = Runtime::default();
    match &program.data.entry {
        Entry::Console | Entry::Basic { .. } => provider::launch(program, &mut vm),
        Entry::Script(_) => {
            if env::args_os().len() > 1 {
                return Err("standalone scripts do not accept arguments".into());
            }
            let result = program.start(&mut vm)?;
            let text = program.render(&result)?;
            let mut out = std::io::stdout().lock();
            writeln!(out, "{text}")
                .and_then(|()| out.flush())
                .map_err(|e| e.to_string())?;
            Ok(0)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}
