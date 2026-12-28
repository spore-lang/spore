//! A single checked basic-cli application with no WebAssembly imports.
//! Only the embedded image is executable. Calls supply argv and stdin bytes.
#![cfg(any(target_arch = "wasm32", test))]

mod io;
use io::{Host, Streams};
use spore_rt::{
    Result, Runtime,
    aot::{
        Frame, Program, SERVICES,
        web::{Image, Op},
    },
};
use std::{cell::RefCell, sync::OnceLock};

static IMAGE: OnceLock<Image> = OnceLock::new();
thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Streams> = RefCell::default();
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn init() -> i32 {
    if IMAGE.get().is_some() {
        return 0;
    }
    let Ok(image) = postcard::from_bytes(include_bytes!(env!("SPORE_WEB_IMAGE"))) else {
        return 1;
    };
    i32::from(IMAGE.set(image).is_err())
}

// Follow the same success, failed-pattern and runtime-error edges as the
// Cranelift emitter. Only a failed pattern can select a different arm.
fn invoke(id: usize, frame: &mut Frame<'_>) {
    let code = &IMAGE.get().expect("initialized").functions[id];
    let mut pc = 0;
    while let Some(&op) = code.get(pc) {
        pc += 1;
        match op {
            Op::Call(api, [x, y, z], alternative) => {
                let result = SERVICES[api as usize](frame, x, y, z);
                if result < 0 {
                    return;
                }
                if result == 0
                    && let Some(next) = alternative
                {
                    pc = next;
                }
            }
            Op::Jump(next) => pc = next,
        }
    }
}

fn execute(argc: u32, packet: &[u8], streams: &mut Streams) -> Result<u8> {
    let program = Program {
        data: &IMAGE.get().ok_or("missing program")?.data,
        invoke,
        request: io::request,
    };
    let mut vm = Runtime::default();
    vm.connect(Host::parse(argc, packet)?);
    let result = program.start(&mut vm);
    *streams = std::mem::take(&mut vm.host::<Host>()?.streams);
    u8::try_from(result?.integer()?).map_err(|_| "exit code outside 0..255".into())
}

/// The caller fills the returned buffer before run. Reacquire memory views
/// after each invocation, which can grow linear memory and replace outputs.
#[unsafe(no_mangle)]
pub extern "C" fn input(n: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|buf| {
        buf.resize(n, 0);
        buf.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn run(argc: u32) -> i32 {
    let mut streams = Streams::default();
    let code = INPUT
        .with_borrow(|buf| execute(argc, buf, &mut streams))
        .unwrap_or_else(|e| {
            streams.stderr.extend_from_slice(e.as_bytes());
            streams.stderr.push(b'\n');
            2
        });
    OUTPUT.set(streams);
    i32::from(code)
}

#[unsafe(no_mangle)]
pub extern "C" fn stdout_ptr() -> *const u8 {
    OUTPUT.with_borrow(|s| s.stdout.as_ptr())
}
#[unsafe(no_mangle)]
pub extern "C" fn stdout_len() -> usize {
    OUTPUT.with_borrow(|s| s.stdout.len())
}
#[unsafe(no_mangle)]
pub extern "C" fn stderr_ptr() -> *const u8 {
    OUTPUT.with_borrow(|s| s.stderr.as_ptr())
}
#[unsafe(no_mangle)]
pub extern "C" fn stderr_len() -> usize {
    OUTPUT.with_borrow(|s| s.stderr.len())
}
