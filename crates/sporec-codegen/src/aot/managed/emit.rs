//! Position-independent functions call the prelinked runtime through its
//! service table. No address in the output depends on the builder's process.
use super::{Inst, Program};
use cranelift_codegen::{
    Context,
    ir::{AbiParam, InstBuilder, MemFlagsData, Signature, condcodes::IntCC, types::I32},
    isa, settings,
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use spore_rt::aot::Function;

pub(super) fn compile(program: &mut Program) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let isa =
        isa::lookup(target_lexicon::HOST)?.finish(settings::Flags::new(settings::builder()))?;
    let config = isa.frontend_config();
    let ptr = config.pointer_type();
    let mut service = Signature::new(isa.default_call_conv());
    service.params.push(AbiParam::new(ptr));
    service.params.extend([AbiParam::new(I32); 3]);
    service.returns.push(AbiParam::new(I32));
    let mut ctx = Context::new();
    let mut frontend = FunctionBuilderContext::new();
    let mut code = vec![];
    for function in &program.functions {
        ctx.clear();
        ctx.func.signature = Signature::new(isa.default_call_conv());
        ctx.func.signature.params.extend([AbiParam::new(ptr); 2]);
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut frontend);
        let sig = b.import_signature(service.clone());
        let start = b.create_block();
        let exit = b.create_block();
        let labels = (0..function.labels)
            .map(|_| b.create_block())
            .collect::<Vec<_>>();
        b.append_block_params_for_function_params(start);
        b.switch_to_block(start);
        let frame = b.block_params(start)[0];
        let table = b.block_params(start)[1];
        let mut terminated = false;
        for inst in &function.body {
            if let Inst::Label(id) = *inst {
                let block = labels[id as usize];
                if !terminated {
                    b.ins().jump(block, &[]);
                }
                b.switch_to_block(block);
                terminated = false;
            } else if !terminated {
                match *inst {
                    Inst::Jump(id) => {
                        b.ins().jump(labels[id as usize], &[]);
                        terminated = true;
                    }
                    Inst::Call(op, args, fail) => {
                        let offset = (op as u32 * ptr.bytes()) as i32;
                        let target = b.ins().load(ptr, MemFlagsData::new(), table, offset);
                        let [x, y, z] = args.map(|i| b.ins().iconst(I32, i64::from(i)));
                        let call = b.ins().call_indirect(sig, target, &[frame, x, y, z]);
                        let status = b.inst_results(call)[0];
                        let error = b.ins().icmp_imm_s(IntCC::SignedLessThan, status, 0);
                        let ok = b.create_block();
                        b.ins().brif(error, exit, &[], ok, &[]);
                        b.switch_to_block(ok);
                        if let Some(id) = fail {
                            let pass = b.create_block();
                            b.ins().brif(status, pass, &[], labels[id as usize], &[]);
                            b.switch_to_block(pass);
                        }
                    }
                    Inst::Label(_) => unreachable!(),
                }
            }
        }
        if !terminated {
            b.ins().jump(exit, &[]);
        }
        b.switch_to_block(exit);
        b.ins().return_(&[]);
        b.seal_all_blocks();
        b.finalize(config);
        let buffer = &ctx
            .compile(&*isa, &mut Default::default())
            .map_err(|e| e.inner)?
            .buffer;
        if !buffer.relocs().is_empty() || buffer.alignment > 64 {
            return Err("unsupported native function relocation or alignment".into());
        }
        let offset = code
            .len()
            .next_multiple_of((buffer.alignment as usize).max(16));
        code.resize(offset, 0);
        code.extend_from_slice(buffer.data());
        program.data.functions.push(Function {
            offset,
            slots: function.slots as usize,
        });
    }
    Ok(code)
}
