//! Column-major memory32 interface. Inputs, statuses and results are separate
//! arrays of n i64 words. The caller owns memory and grows it between calls.
mod pair;
use super::{Code, Function};
use wasm_encoder::{
    BlockType::Empty,
    MemArg,
    ValType::{I32, I64, V128},
};

const COUNT: u32 = 0;
const OFFSET: u32 = 1;
const STRIDE: u32 = 2;
const STATUS: u32 = 3;
const RESULT: u32 = 4;
const WORD: MemArg = MemArg {
    offset: 0,
    align: 3,
    memory_index: 0,
};

fn address(c: &mut Code<'_>, column: usize) {
    c.local_get(STRIDE)
        .i32_const(column as i32)
        .i32_mul()
        .local_get(OFFSET)
        .i32_add();
}

fn advance(c: &mut Code<'_>, bytes: i32) {
    c.local_get(OFFSET)
        .i32_const(bytes)
        .i32_add()
        .local_set(OFFSET);
}

pub(super) fn entry(functions: &[Function]) -> wasm_encoder::Function {
    let arity = functions[0].params;
    let (locals, vector) = pair::compile(functions).unwrap_or_default();
    let mut declarations = vec![(3, I32), (1, I64)];
    if locals > 0 {
        declarations.push((locals, V128));
    }
    let mut entry = wasm_encoder::Function::new(declarations);
    let mut c = entry.instructions();
    // Compare in i64 before any access. No row count can wrap the check.
    // With at least two columns, even the largest stride fits in a u32.
    c.local_get(COUNT).i64_extend_i32_u();
    c.memory_size(0).i64_extend_i32_u().i64_const(16).i64_shl();
    c.i64_const((arity as i64 + 2) * 8).i64_div_u();
    c.i64_gt_u().if_(Empty).i32_const(1).return_().end();
    c.local_get(COUNT).i32_const(3).i32_shl().local_set(STRIDE);
    c.block(Empty).loop_(Empty);
    c.local_get(OFFSET).local_get(STRIDE).i32_eq().br_if(1);

    entry.raw(vector);
    let mut c = entry.instructions();
    // Keep the scalar entry as the authority for every individual failure.
    for i in 0..arity {
        address(&mut c, i);
        c.i64_load(WORD);
    }
    c.call(0).local_set(RESULT).local_set(STATUS);
    address(&mut c, arity);
    c.local_get(STATUS).i64_extend_i32_u().i64_store(WORD);
    address(&mut c, arity + 1);
    c.local_get(RESULT).i64_store(WORD);
    advance(&mut c, 8);
    c.br(0).end().end().i32_const(0).end();
    entry
}
