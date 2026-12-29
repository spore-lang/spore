//! Scalar WebAssembly. Reuse the checked first-order IR and its register
//! numbering. Every call carries an explicit status, including nested calls.
mod batch;
use super::Wasm;
use super::ir::{Arm, Binary, Block, Function, Op};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, FunctionSection, InstructionSink as Code,
    Module, TypeSection,
    ValType::{I32, I64},
};

pub(super) fn module(functions: &[Function], target: Wasm) -> Vec<u8> {
    let mut types = TypeSection::new();
    let mut declarations = FunctionSection::new();
    let mut bodies = CodeSection::new();
    for (id, f) in functions.iter().enumerate() {
        types
            .ty()
            .function(std::iter::repeat_n(I64, f.params), [I32, I64]);
        declarations.function(id as u32);
        let mut body = vec![];
        let mut code = Code::new(&mut body);
        let mut peak = f.params;
        let result = block(&mut code, &mut peak, &f.body, f.params);
        code.i32_const(0).local_get(result).end();
        let locals = (peak - f.params) as u32;
        let mut function = wasm_encoder::Function::new([(locals, I64)]);
        function.raw(body);
        bodies.function(&function);
    }
    let mut exports = ExportSection::new();
    exports.export("spore_main", ExportKind::Func, 0);
    let mut memory = wasm_encoder::MemorySection::new();
    if let Wasm::Batch = target {
        let id = functions.len() as u32;
        types.ty().function([I32], [I32]);
        declarations.function(id);
        bodies.function(&batch::entry(functions));
        memory.memory(wasm_encoder::MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        exports.export("memory", ExportKind::Memory, 0);
        exports.export("spore_batch", ExportKind::Func, id);
    }
    let mut module = Module::new();
    module.section(&types).section(&declarations);
    if !memory.is_empty() {
        module.section(&memory);
    }
    module.section(&exports).section(&bodies);
    module.finish()
}

fn block(c: &mut Code<'_>, peak: &mut usize, b: &Block, base: usize) -> u32 {
    *peak = (*peak).max(base + b.ops.len());
    for (i, op) in b.ops.iter().enumerate() {
        let d = (base + i) as u32;
        match op {
            Op::Constant(v) => {
                c.i64_const(*v).local_set(d);
            }
            Op::Binary(op, x, y) => binary(c, *op, *x as u32, *y as u32, d),
            Op::Call(id, args) => {
                for &arg in args {
                    c.local_get(arg as u32);
                }
                c.call(*id as u32).local_set(d);
                guard(c);
            }
            Op::Match(arms) => {
                branches(c, peak, arms, base + i);
                c.local_set(d);
            }
        }
    }
    b.result as u32
}

// A failed guard skips the rest of its arm. Guard bindings are visible
// within the arm, but sibling arms start with the same register file.
fn branches(c: &mut Code<'_>, peak: &mut usize, arms: &[Arm], base: usize) {
    c.block(BlockType::Result(I64));
    for (i, arm) in arms.iter().enumerate() {
        c.block(BlockType::Empty);
        let mut offset = base;
        for (test, key) in &arm.tests {
            let value = block(c, peak, test, offset);
            offset += test.ops.len();
            if i + 1 < arms.len() {
                c.local_get(value).i64_const(*key).i64_ne().br_if(0);
            }
        }
        let value = block(c, peak, &arm.body, offset);
        c.local_get(value).br(1).end();
        if arm.tests.is_empty() {
            break;
        }
    }
    // Checked matches are exhaustive.
    c.unreachable().end();
}

fn guard(c: &mut Code<'_>) {
    c.if_(BlockType::Empty)
        .i32_const(1)
        .i64_const(0)
        .return_()
        .end();
}

fn binary(c: &mut Code<'_>, kind: Binary, x: u32, y: u32, d: u32) {
    use Binary::*;
    match kind {
        Add | Sub => {
            c.local_get(x).local_get(y);
            if matches!(kind, Add) {
                c.i64_add();
            } else {
                c.i64_sub();
            }
            c.local_set(d);
            // Sign bits for signed overflow: (x ^ result) & (y ^ result)
            // on addition, (x ^ result) & (y ^ x) on subtraction.
            c.local_get(x).local_get(d).i64_xor();
            c.local_get(y)
                .local_get(if matches!(kind, Add) { d } else { x })
                .i64_xor();
            c.i64_and().i64_const(0).i64_lt_s();
            guard(c);
        }
        Mul => {
            c.local_get(x).local_get(y).i64_mul().local_set(d);
            // Recover x from the product, guarding the two divisors for
            // which the inverse check itself could trap.
            c.local_get(y).i64_const(0).i64_ne().if_(BlockType::Empty);
            c.local_get(y)
                .i64_const(-1)
                .i64_eq()
                .if_(BlockType::Result(I32));
            c.local_get(x).i64_const(i64::MIN).i64_eq().else_();
            c.local_get(d)
                .local_get(y)
                .i64_div_s()
                .local_get(x)
                .i64_ne()
                .end();
            guard(c);
            c.end();
        }
        Div | Rem => division(c, matches!(kind, Rem), x, y, d),
        _ => {
            c.local_get(x).local_get(y);
            match kind {
                Eq => c.i64_eq(),
                Ne => c.i64_ne(),
                Lt => c.i64_lt_s(),
                Le => c.i64_le_s(),
                Gt => c.i64_gt_s(),
                Ge => c.i64_ge_s(),
                _ => unreachable!(),
            };
            c.i64_extend_i32_u().local_set(d);
        }
    }
}

fn division(c: &mut Code<'_>, remainder: bool, x: u32, y: u32, d: u32) {
    c.local_get(y).i64_eqz();
    guard(c);
    if !remainder {
        c.local_get(x).i64_const(i64::MIN).i64_eq();
        c.local_get(y).i64_const(-1).i64_eq().i32_and();
        guard(c);
        c.local_get(x).local_get(y).i64_div_s().local_set(d);
    }
    // rem_s is defined even for MIN % -1. Adjust negative remainders
    // and the corresponding truncated quotient to Euclidean division.
    c.local_get(x).local_get(y).i64_rem_s();
    if remainder {
        c.local_tee(d);
    }
    c.i64_const(0).i64_lt_s().if_(BlockType::Empty).local_get(d);
    if remainder {
        // Select |y| as a bit pattern so MIN is handled without a trap.
        c.i64_const(0).local_get(y).i64_sub().local_get(y);
        c.local_get(y).i64_const(0).i64_lt_s().select().i64_add();
    } else {
        c.local_get(y)
            .i64_const(63)
            .i64_shr_s()
            .i64_const(1)
            .i64_or()
            .i64_sub();
    }
    c.local_set(d).end();
}
