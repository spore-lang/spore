use super::ir::{Arm, Binary, Block, Function, Op};
use cranelift_codegen::{
    ir::{
        AbiParam, InstBuilder, MemFlagsData, Value,
        condcodes::IntCC,
        types::{I32, I64},
    },
    isa,
    settings::{self, Configurable},
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{FuncId, Linkage, Module, ModuleReloc, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};

pub(super) fn object(
    functions: &[Function],
    mut cache: Option<&mut dyn super::CacheKvStore>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut flags = settings::builder();
    flags.set("is_pic", "true")?;
    flags.set("opt_level", "speed")?;
    let isa = isa::lookup(target_lexicon::HOST)?.finish(settings::Flags::new(flags))?;
    let mut module = ObjectModule::new(ObjectBuilder::new(isa, "spore", default_libcall_names())?);
    let config = module.target_config();
    let mut ids = vec![];
    for (index, f) in functions.iter().enumerate() {
        let mut sig = module.make_signature();
        sig.params.push(AbiParam::new(config.pointer_type()));
        sig.params
            .extend(std::iter::repeat_n(AbiParam::new(I64), f.params));
        sig.returns.push(AbiParam::new(I32));
        let id = if index == 0 {
            module.declare_function("spore_main", Linkage::Export, &sig)?
        } else {
            module.declare_function(&format!("spore_{index}"), Linkage::Local, &sig)?
        };
        ids.push(id);
    }
    let mut ctx = module.make_context();
    let mut frontend = FunctionBuilderContext::new();
    for (f, &id) in functions.iter().zip(&ids) {
        ctx.func.signature = module
            .declarations()
            .get_function_decl(id)
            .signature
            .clone();
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut frontend);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let out = b.block_params(entry)[0];
        let mut regs = b.block_params(entry)[1..].to_vec();
        let mut emitter = Emitter {
            ids: &ids,
            out,
            module: &mut module,
        };
        let result = emitter.block(&mut b, &mut regs, &f.body);
        b.ins().store(MemFlagsData::new(), result, out, 0);
        let ok = b.ins().iconst(I32, 0);
        b.ins().return_(&[ok]);
        b.seal_all_blocks();
        b.finalize(config);
        if let Some(store) = cache.as_deref_mut() {
            // A reusable stencil does not own symbol numbers. Resolve every
            // relocation against this module, including on an exact hit.
            ctx.compile_with_cache(module.isa(), store, &mut Default::default())
                .map_err(|e| e.inner)?;
            let buffer = &ctx.compiled_code().unwrap().buffer;
            let relocs = buffer
                .relocs()
                .iter()
                .map(|r| ModuleReloc::from_mach_reloc(r, &ctx.func, id))
                .collect::<Vec<_>>();
            module.define_function_bytes(id, buffer.alignment.into(), buffer.data(), &relocs)?;
        } else {
            module.define_function(id, &mut ctx)?;
        }
        module.clear_context(&mut ctx);
    }
    Ok(module.finish().emit()?)
}

struct Emitter<'a> {
    ids: &'a [FuncId],
    out: Value,
    module: &'a mut ObjectModule,
}

impl Emitter<'_> {
    fn block(&mut self, b: &mut FunctionBuilder, regs: &mut Vec<Value>, block: &Block) -> Value {
        for op in &block.ops {
            let v = match op {
                Op::Constant(n) => b.ins().iconst(I64, *n),
                Op::Binary(kind, left, right) => binary(b, *kind, regs[*left], regs[*right]),
                Op::Call(id, args) => {
                    let callee = self.module.declare_func_in_func(self.ids[*id], b.func);
                    // Values live in SSA registers. All calls can share one
                    // result slot, read only after checking the callee status.
                    let mut inputs = vec![self.out];
                    inputs.extend(args.iter().map(|&i| regs[i]));
                    let call = b.ins().call(callee, &inputs);
                    guard(b, b.inst_results(call)[0]);
                    b.ins().load(I64, MemFlagsData::new(), self.out, 0)
                }
                Op::Match(arms) => self.branches(b, regs, arms),
            };
            regs.push(v);
        }
        regs[block.result]
    }

    fn branches(&mut self, b: &mut FunctionBuilder, regs: &mut Vec<Value>, arms: &[Arm]) -> Value {
        let join = b.create_block();
        let result = b.append_block_param(join, I64);
        let base = regs.len();
        for (i, arm) in arms.iter().enumerate() {
            // The last reachable arm cannot fail: unguarded patterns cover the input.
            let next = (!arm.tests.is_empty() && i + 1 < arms.len()).then(|| b.create_block());
            for (test, key) in &arm.tests {
                let value = self.block(b, regs, test);
                if let Some(next) = next {
                    let yes = b.create_block();
                    let equal = b.ins().icmp_imm_s(IntCC::Equal, value, *key);
                    b.ins().brif(equal, yes, &[], next, &[]);
                    b.switch_to_block(yes);
                }
            }
            let value = self.block(b, regs, &arm.body);
            regs.truncate(base);
            b.ins().jump(join, &[value.into()]);
            let Some(next) = next else { break };
            b.switch_to_block(next);
        }
        b.switch_to_block(join);
        result
    }
}

fn guard(b: &mut FunctionBuilder, failed: Value) {
    let error = b.create_block();
    let next = b.create_block();
    b.ins().brif(failed, error, &[], next, &[]);
    b.set_cold_block(error);
    b.switch_to_block(error);
    let code = b.ins().iconst(I32, 1);
    b.ins().return_(&[code]);
    b.switch_to_block(next);
}

fn binary(b: &mut FunctionBuilder, kind: Binary, x: Value, y: Value) -> Value {
    use Binary::*;
    let (value, overflow) = match kind {
        Add => b.ins().sadd_overflow(x, y),
        Sub => b.ins().ssub_overflow(x, y),
        Mul => b.ins().smul_overflow(x, y),
        Div | Rem => return division(b, matches!(kind, Rem), x, y),
        _ => {
            let cc = match kind {
                Eq => IntCC::Equal,
                Ne => IntCC::NotEqual,
                Lt => IntCC::SignedLessThan,
                Le => IntCC::SignedLessThanOrEqual,
                Gt => IntCC::SignedGreaterThan,
                Ge => IntCC::SignedGreaterThanOrEqual,
                _ => unreachable!(),
            };
            let result = b.ins().icmp(cc, x, y);
            return b.ins().uextend(I64, result);
        }
    };
    guard(b, overflow);
    value
}

fn division(b: &mut FunctionBuilder, remainder: bool, x: Value, y: Value) -> Value {
    let zero = b.ins().icmp_imm_s(IntCC::Equal, y, 0);
    guard(b, zero);
    let minus_one = b.ins().icmp_imm_s(IntCC::Equal, y, -1);
    let one = b.ins().iconst(I64, 1);
    // MIN / -1 is out of range but MIN % -1 is exactly zero.
    let divisor = if remainder {
        b.ins().select(minus_one, one, y)
    } else {
        let min = b.ins().icmp_imm_s(IntCC::Equal, x, i64::MIN);
        let overflow = b.ins().band(min, minus_one);
        guard(b, overflow);
        y
    };
    // Native signed division truncates. Spore requires a nonnegative remainder.
    let r = b.ins().srem(x, divisor);
    let negative = b.ins().icmp_imm_s(IntCC::SignedLessThan, r, 0);
    if remainder {
        let magnitude = b.ins().iabs(divisor);
        let adjusted = b.ins().iadd(r, magnitude);
        b.ins().select(negative, adjusted, r)
    } else {
        let q = b.ins().sdiv(x, divisor);
        let sign = b.ins().sshr_imm_u(divisor, 63);
        let delta = b.ins().bor(sign, one);
        let adjusted = b.ins().isub(q, delta);
        b.ins().select(negative, adjusted, q)
    }
}
