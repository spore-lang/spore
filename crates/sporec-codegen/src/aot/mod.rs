//! The native and WebAssembly backends consume the same checked image as the evaluator without
//! running the entry point.
mod emit;
mod ir;
mod managed;
mod wasm;
pub use cranelift_codegen::incremental_cache::CacheKvStore;
pub use managed::{Program, TestPlan, project, standalone, tests};

use spore_rt::Result;
use sporec_typeck::core::Image;

#[derive(Debug, Clone, Copy)]
pub enum Scalar {
    Int,
    Bool,
    Unit,
}

/// The object exports `int32_t spore_main(int64_t *out, ...int64_t inputs)`.
/// `out` must be writable and is meaningful only on success (status zero).
pub struct Object {
    pub bytes: Vec<u8>,
    pub params: usize,
    pub result: Scalar,
}

pub fn compile(image: &Image, entry: &str) -> Result<Object> {
    compile_with_cache(image, entry, None)
}

pub fn compile_with_cache(
    image: &Image,
    entry: &str,
    cache: Option<&mut dyn CacheKvStore>,
) -> Result<Object> {
    let functions = ir::lower(image, sporec_exec::entry_name(image, entry))?;
    Ok(Object {
        bytes: emit::object(&functions, cache).map_err(|e| e.to_string())?,
        params: functions[0].params,
        result: functions[0].result,
    })
}

#[derive(Clone, Copy, Debug)]
pub enum Wasm {
    Scalar,
    Batch,
}

/// spore_main accepts signed i64 inputs and returns (i32 status, i64 value).
/// Only batch modules also expose linear memory and spore_batch.
pub fn compile_wasm(image: &Image, entry: &str, target: Wasm) -> Result<Vec<u8>> {
    let functions = ir::lower(image, sporec_exec::entry_name(image, entry))?;
    Ok(wasm::module(&functions, target))
}
