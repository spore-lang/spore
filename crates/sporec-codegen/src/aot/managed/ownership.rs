//! Transfer last uses at the existing runtime call. A local can still be
//! needed for its tag or a different field after one field has been moved.
use super::{Api, Function, Inst};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default)]
struct Reads {
    whole: bool,
    fields: BTreeSet<u32>,
}

type Live = BTreeMap<u32, Reads>;

fn join(live: &mut Live, alternative: &Live) {
    for (&slot, reads) in alternative {
        let uses = live.entry(slot).or_default();
        uses.whole |= reads.whole;
        uses.fields.extend(&reads.fields);
    }
}

pub(super) fn lower_ownership(func: &mut Function, keys: &[Vec<u32>]) {
    use Api::*;

    // The lowering emits only forward branches. Leave a future loop alone
    // until its liveness has a fixed-point analysis.
    let mut seen = vec![false; func.labels as usize];
    for inst in &func.body {
        match *inst {
            Inst::Label(i) => seen[i as usize] = true,
            Inst::Jump(i) | Inst::Call(_, _, Some(i)) if seen[i as usize] => return,
            _ => {}
        }
    }

    // Only labels need snapshots. Each instruction sees its success path
    // first. A failed field lookup leaves the receiver untouched.
    let mut labels = vec![Live::new(); func.labels as usize];
    let mut live = Live::new();
    for inst in func.body.iter_mut().rev() {
        let (op, x, y, z, fail) = match inst {
            Inst::Jump(i) => {
                live.clone_from(&labels[*i as usize]);
                continue;
            }
            Inst::Label(i) => {
                labels[*i as usize].clone_from(&live);
                continue;
            }
            Inst::Call(op, [x, y, z], fail) => (op, *x, y, z, *fail),
        };
        match *op {
            Return | Tail | Fail => live.clear(),
            Push | Tag | IsBool | IsInt | IsMachineInt => {}
            _ => {
                live.remove(&x);
            }
        }
        let mut read = |slot| {
            live.insert(
                slot,
                Reads {
                    whole: true,
                    fields: BTreeSet::new(),
                },
            )
            .is_none()
        };
        match *op {
            Push => *y = u32::from(read(x)),
            Copy => *z = u32::from(read(*y) && x != *y),
            Field | LastField | TakeField => {
                let last = !live.contains_key(y);
                let uses = live.entry(*y).or_default();
                *op = match (uses.fields.insert(*z), last, uses.whole) {
                    (_, true, _) => LastField,
                    (true, _, false) => TakeField,
                    _ => Field,
                };
            }
            Tag => {
                live.entry(x).or_default();
            }
            Return | Tail | IsBool | IsInt | IsMachineInt => {
                read(x);
            }
            Record | TakeRecord => {
                // Repeated slots or subsequent reads require a shared record.
                // Visit all inputs, including the label's universe levels.
                let slots = &keys[*z as usize];
                let mut take = !slots.is_empty();
                for &slot in slots {
                    take &= read(slot);
                }
                *op = if take { TakeRecord } else { Record };
            }
            Call | TakeCall => {
                // A getter can own the last reference to a byte window.
                *op = if read(*y) { TakeCall } else { Call };
            }
            Specialize | MapBytes => {
                read(*y);
            }
            IntAdd | IntSubtract | IntMultiply | IntDivide | IntRemainder | IntSame | IntLe
            | IntGe | IntLt | IntGt => {
                read(*y);
                read(*z);
            }
            Unit | Bool | Int | Nat | Text | Type | Level | Parameter | Arg | Capture | Closure
            | Recur | Primitive | Import | Global | Fail | Rational | Scalar | MachineInt
            | Float | ByteArray => {}
        }
        if let Some(label) = fail {
            join(&mut live, &labels[label as usize]);
        }
    }
}
