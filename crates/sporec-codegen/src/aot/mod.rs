//! Ahead-of-time compilation of the pure scalar subset. Compilation consumes
//! the same checked image as the evaluator but never runs the entry point.
mod emit;
mod ir;
mod managed;
pub use cranelift_codegen::incremental_cache::CacheKvStore;
pub use managed::{basic_cli, standalone};

use super::Result;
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
    let functions = ir::lower(image, super::entry_name(image, entry))?;
    Ok(Object {
        bytes: emit::object(&functions, cache).map_err(|e| e.to_string())?,
        params: functions[0].params,
        result: functions[0].result,
    })
}
