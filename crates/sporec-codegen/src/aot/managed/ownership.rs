//! The lowering emits only forward branches. A slot with no later read
//! anywhere in the instruction suffix is dead on both sides of every test.
//! Keep the conservative answer across joins, including failed patterns.
use super::{Api, Function, Inst};

impl Function {
    pub(super) fn transfer_last_uses(&mut self, keys: &[Vec<u32>]) {
        use Api::*;
        // A future lowering with loops would need a fixed point instead.
        let mut seen = vec![false; self.labels as usize];
        for inst in &self.body {
            match inst {
                Inst::Label(i) => seen[*i as usize] = true,
                Inst::Jump(i) | Inst::Call(_, _, Some(i)) if seen[*i as usize] => return,
                _ => {}
            }
        }
        let mut used = vec![false; self.slots as usize];
        let mut last = |i: u32| !std::mem::replace(&mut used[i as usize], true);
        for inst in self.body.iter_mut().rev() {
            let Inst::Call(op, [x, y, z], _) = inst else {
                continue;
            };
            match *op {
                Push => *y = u32::from(last(*x)),
                Inputs => {
                    // Only the last occurrence can move. Arguments beyond the
                    // mask still count as reads and are passed by cloning.
                    for (position, &slot) in keys[*x as usize].iter().enumerate().rev() {
                        if last(slot) && position < u32::BITS as usize {
                            *y |= 1 << position;
                        }
                    }
                }
                Field | LastField => {
                    if last(*y) {
                        *op = LastField;
                    }
                }
                Record => {
                    // Both field values and the trailing label levels are locals.
                    for &slot in &keys[*z as usize] {
                        last(slot);
                    }
                }
                Copy | Specialize | Call | MapBytes => {
                    last(*y);
                }
                Return | Tail | Tag | IsInt | IsMachineInt | IsBool => {
                    last(*x);
                }
                IntAdd | IntSubtract | IntMultiply | IntDivide | IntRemainder | IntSame | IntLe
                | IntGe | IntLt | IntGt => {
                    last(*y);
                    last(*z);
                }
                Unit | Bool | Int | Nat | Rational | MachineInt | Scalar | Float | Text | Type
                | Level | Parameter | Args | Capture | Closure | Recur | Primitive | Import
                | Global | Fail => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_pattern_tests_read_slots_and_literal_metadata_does_not() {
        let mut f = Function {
            slots: 2,
            ..Function::default()
        };
        let miss = f.label();
        f.call(Api::Push, 0, 0, 0);
        f.test(Api::IsMachineInt, [0, 7, 200], miss);
        f.body.push(Inst::Label(miss));
        f.call(Api::Push, 1, 0, 0);
        f.call(Api::MachineInt, 0, 7, 1);
        f.call(Api::Scalar, 0, 0x10ffff, 0);
        f.call(Api::Rational, 0, 200, 1);
        f.call(Api::Float, 0, 1, 200);
        f.transfer_last_uses(&[]);
        assert!(matches!(f.body[0], Inst::Call(Api::Push, [0, 0, 0], _)));
        assert!(matches!(f.body[3], Inst::Call(Api::Push, [1, 1, 0], _)));
    }

    #[test]
    fn moves_respect_failed_patterns_label_levels_and_repeated_inputs() {
        let mut f = Function {
            slots: 8,
            ..Function::default()
        };
        let miss = f.label();
        f.test(Api::Field, [3, 0, 0], miss);
        f.call(Api::Inputs, 0, 0, 0);
        f.call(Api::Call, 4, 2, 0);
        f.call(Api::Record, 5, 2, 1);
        f.call(Api::Return, 5, 0, 0);
        f.body.push(Inst::Label(miss));
        let fail = f.label();
        f.test(Api::Field, [6, 0, 1], fail);
        f.body.push(Inst::Label(fail));
        f.transfer_last_uses(&[vec![0, 1, 2, 1, 3, 7], vec![4, 7]]);
        assert!(matches!(f.body[0], Inst::Call(Api::Field, ..)));
        assert!(matches!(
            f.body[1],
            Inst::Call(Api::Inputs, [0, 0b011000, 0], _)
        ));
        assert!(matches!(f.body[6], Inst::Call(Api::LastField, ..)));
    }

    #[test]
    fn later_reads_beyond_the_mask_and_in_loops_do_not_move() {
        let mut f = Function {
            slots: 2,
            ..Function::default()
        };
        f.call(Api::Inputs, 0, 0, 0);
        let mut slots = vec![0; 33];
        slots[31] = 1;
        f.transfer_last_uses(&[slots]);
        assert!(matches!(
            f.body[0],
            Inst::Call(Api::Inputs, [0, 0x8000_0000, 0], _)
        ));
        let mut f = Function {
            slots: 1,
            ..Function::default()
        };
        let start = f.label();
        f.body.push(Inst::Label(start));
        f.inputs(&[0]);
        f.body.push(Inst::Jump(start));
        f.transfer_last_uses(&[]);
        assert!(matches!(f.body[1], Inst::Call(Api::Push, [0, 0, 0], _)));
    }
}
