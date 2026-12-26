//! Lower a bounded, pure expression to two lanes. Every operation here is
//! nontrapping. A failed range check, even in a speculative arm, branches
//! to the original scalar code before either lane has written anything.
use super::super::{Arm, Binary, Block, Op};
use super::{Code, Empty, Function, OFFSET, RESULT, STRIDE, WORD, address, advance};

struct Pair<'a> {
    code: Code<'a>,
    next: u32,
    budget: usize,
}

pub(super) fn compile(functions: &[Function]) -> Option<(u32, Vec<u8>)> {
    let main = &functions[0];
    let mut bytes = vec![];
    let mut p = Pair {
        code: Code::new(&mut bytes),
        next: RESULT + 1,
        // Count operands as well as instructions. This bounds the inlining
        // cost even for a chain of tiny functions with many parameters.
        budget: 256,
    };
    p.code.block(Empty);
    p.code
        .local_get(STRIDE)
        .local_get(OFFSET)
        .i32_sub()
        .i32_const(16)
        .i32_lt_u()
        .br_if(0);
    let mut regs = vec![];
    for i in 0..main.params {
        p.charge(1)?;
        address(&mut p.code, i);
        p.code.v128_load(WORD);
        regs.push(p.save());
    }
    let result = p.block(functions, &main.body, &mut regs)?;
    address(&mut p.code, main.params);
    p.code.v128_const(0).v128_store(WORD);
    address(&mut p.code, main.params + 1);
    p.code.local_get(result).v128_store(WORD);
    advance(&mut p.code, 16);
    p.code.br(1).end();
    Some((p.next - (RESULT + 1), bytes))
}

impl Pair<'_> {
    // Cap code size and recursion across inlined calls, guards and arms.
    fn charge(&mut self, n: usize) -> Option<()> {
        self.budget = self.budget.checked_sub(n)?;
        Some(())
    }

    fn save(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        self.code.local_set(id);
        id
    }

    fn block(&mut self, fs: &[Function], b: &Block, regs: &mut Vec<u32>) -> Option<u32> {
        for op in &b.ops {
            self.charge(1)?;
            let value = match op {
                Op::Constant(v) => {
                    self.code.i64_const(*v).i64x2_splat();
                    self.save()
                }
                Op::Binary(op, x, y) => self.binary(*op, regs[*x], regs[*y])?,
                Op::Call(id, args) => {
                    self.charge(args.len())?;
                    let mut inputs = args.iter().map(|&r| regs[r]).collect();
                    self.block(fs, &fs[*id].body, &mut inputs)?
                }
                Op::Match(arms) => self.select(fs, arms, regs)?,
            };
            regs.push(value);
        }
        Some(regs[b.result])
    }

    // Masks are all ones for a matching lane. Select in reverse order so
    // that the first matching arm wins in each lane independently.
    fn select(&mut self, fs: &[Function], arms: &[Arm], regs: &[u32]) -> Option<u32> {
        let mut choices = vec![];
        for (i, arm) in arms.iter().enumerate() {
            self.charge(1)?;
            let mut local = regs.to_vec();
            let mut mask = None;
            for (test, key) in &arm.tests {
                self.charge(1)?;
                let v = self.block(fs, test, &mut local)?;
                self.code
                    .local_get(v)
                    .i64_const(*key)
                    .i64x2_splat()
                    .i64x2_eq();
                if let Some(previous) = mask {
                    self.code.local_get(previous).v128_and();
                }
                mask = Some(self.save());
            }
            let value = self.block(fs, &arm.body, &mut local)?;
            if i + 1 == arms.len() || mask.is_none() {
                let mut result = value;
                for (candidate, active) in choices.into_iter().rev() {
                    self.code
                        .local_get(candidate)
                        .local_get(result)
                        .local_get(active)
                        .v128_bitselect();
                    result = self.save();
                }
                return Some(result);
            }
            choices.push((value, mask?));
        }
        None
    }

    fn binary(&mut self, op: Binary, x: u32, y: u32) -> Option<u32> {
        use Binary::*;
        let c = &mut self.code;
        match op {
            Add | Sub => {
                c.local_get(x).local_get(y);
                if matches!(op, Add) {
                    c.i64x2_add();
                } else {
                    c.i64x2_sub();
                }
                let d = self.save();
                let c = &mut self.code;
                c.local_get(x).local_get(d).v128_xor();
                c.local_get(y)
                    .local_get(if matches!(op, Add) { d } else { x })
                    .v128_xor();
                c.v128_and().i64x2_bitmask().br_if(0);
                return Some(d);
            }
            Mul => {
                // Two signed 32-bit operands always have an exact i64 product.
                for i in [x, y] {
                    c.local_get(i)
                        .i32_const(32)
                        .i64x2_shl()
                        .i32_const(32)
                        .i64x2_shr_s();
                    c.local_get(i).i64x2_ne().v128_any_true().br_if(0);
                    if x == y {
                        break;
                    }
                }
                c.local_get(x).local_get(y).i64x2_mul();
            }
            Div | Rem => return None,
            Eq | Ne | Lt | Le | Ge | Gt => {
                c.local_get(x).local_get(y);
                match op {
                    Eq => c.i64x2_eq(),
                    Ne => c.i64x2_ne(),
                    Lt => c.i64x2_lt_s(),
                    Le => c.i64x2_le_s(),
                    Ge => c.i64x2_ge_s(),
                    Gt => c.i64x2_gt_s(),
                    _ => unreachable!(),
                };
                c.i64x2_neg(); // turn -1/0 masks back into 1/0 scalar booleans
            }
        }
        Some(self.save())
    }
}
