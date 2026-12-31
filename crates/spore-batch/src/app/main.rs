//! Prelinked application runtime. The compiler fills this executable's text
//! reservation before signing it. No file lookup, dynamic loading, or writable
//! executable mapping is needed at startup.
mod linked;
mod provider;
use spore_rt::{Result, Runtime, aot::Entry};
use std::{env, io::Write, process::ExitCode};

// The driver's build script sets this only while prelinking its templates.
// A standalone workspace build still produces the original application shell.
const TEXT_SIZE: usize = match option_env!("SPORE_APP_TEXT_BYTES") {
    Some(n) => match usize::from_str_radix(n, 10) {
        Ok(size) => size,
        Err(_) => panic!("invalid application text size"),
    },
    None => spore_rt::aot::text::CAPACITY,
};

core::arch::global_asm!(
    ".text",
    ".p2align 6",
    ".globl spore_text",
    ".globl _spore_text",
    "spore_text:",
    "_spore_text:",
    ".ascii \"Spore.Text.Slot1\"",
    ".space {rest}",
    rest = const TEXT_SIZE - 16,
);

fn run() -> Result<u8> {
    let program = linked::load(provider::request)?;
    let mut vm = Runtime::default();
    match &program.data.entry {
        Entry::Console | Entry::Stdout | Entry::Worker(_) | Entry::Basic { .. } => {
            provider::launch(program, &mut vm)
        }
        Entry::Tests(cases) => {
            let results = cases
                .iter()
                .map(|(name, root)| (name, root.clone().and_then(|id| program.test(id))));
            Ok(sporec_driver::cli::report_tests(results))
        }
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
