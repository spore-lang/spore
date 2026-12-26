use crate::{Code, Next, Value as V, divide};

pub fn primitive(name: &str) -> Option<Code> {
    macro_rules! op {
        ($vm:ident, $a:ident, $value:expr) => {
            |$vm, _, $a| Ok(Next::Done($value))
        };
    }
    Some(match name {
        "builtin.Ref.new" => op!(vm, a, vm.allocate(a[0].clone())),
        "builtin.Ref.get" => op!(vm, a, vm.cell(&a[0])?.clone()),
        "builtin.Ref.set" => op!(vm, a, {
            *vm.cell(&a[0])? = a[1].clone();
            V::unit()
        }),
        "builtin.ByteBuffer.new" => op!(_vm, a, V::new_buffer(a[0].integer()?)),
        "builtin.ByteBuffer.length" => op!(_vm, a, V::int(a[0].buffer()?.length())),
        "builtin.ByteBuffer.write" => op!(
            _vm,
            a,
            V::boolean(a[0].buffer()?.write(a[1].integer()?, &a[2])?)
        ),
        "builtin.ByteBuffer.write_u32_le" => op!(
            _vm,
            a,
            V::boolean(
                a[0].buffer()?
                    .write_u32_le(a[1].integer()?, a[2].integer()?)
            )
        ),
        "builtin.ByteBuffer.snapshot" => {
            op!(_vm, a, a[0].snapshot(a[1].integer()?, a[2].integer()?)?)
        }
        "task.run" => op!(vm, a, vm.run_task(a[0].clone(), a[1].clone())?),
        "builtin.Str.same" => op!(_vm, a, V::boolean(a[0].as_str()? == a[1].as_str()?)),
        "builtin.Str.scalars" => op!(_vm, a, a[0].scalars()?),
        "builtin.Array.index" => op!(_vm, a, a[0].array_index()?),
        "builtin.List.fold_left" => op!(vm, a, vm.fold_left(&a[0], a[1].clone(), a[2].clone())?),
        "builtin.List.induct" => op!(vm, a, vm.fold(a[1].clone(), a[2].clone(), a[3].clone())?),
        "builtin.Id.refl" => op!(_vm, _a, V::unit()),
        "builtin.Id.induct" | "builtin.Path.induct" => op!(_vm, a, a[1].clone()),
        "builtin.Path.transport" => op!(_vm, a, a[2].clone()),
        "builtin.Path.transport_refl" | "builtin.Path.induct_refl" => {
            op!(
                _vm,
                a,
                V::closure(
                    |_, env, _| Ok(Next::Done(env[0].clone())),
                    vec![a[1].clone()]
                )
            )
        }
        "builtin.Nat.induct" => op!(vm, a, vm.fold_nat(a[1].clone(), &a[2], a[3].nat()?)?),
        "builtin.Nat.plus" => op!(_vm, a, V::natural(a[0].nat()? + a[1].nat()?)),
        "builtin.Nat.multiply" => op!(_vm, a, V::natural(a[0].nat()? * a[1].nat()?)),
        "builtin.Nat.same" => op!(_vm, a, V::boolean(a[0].nat()? == a[1].nat()?)),
        "builtin.Nat.le" => op!(_vm, a, V::boolean(a[0].nat()? <= a[1].nat()?)),
        "builtin.Nat.ge" => op!(_vm, a, V::boolean(a[0].nat()? >= a[1].nat()?)),
        "builtin.Nat.lt" => op!(_vm, a, V::boolean(a[0].nat()? < a[1].nat()?)),
        "builtin.Nat.gt" => op!(_vm, a, V::boolean(a[0].nat()? > a[1].nat()?)),
        "builtin.Int.of_nat" => op!(_vm, a, V::int(a[0].nat()?.clone())),
        "builtin.Int.neg_succ" => op!(_vm, a, V::int(-a[0].nat()? - 1)),
        "builtin.Int.induct" => op!(vm, a, vm.split_int(&a[1], &a[2], a[3].integer()?)?),
        "builtin.Int.add" => op!(_vm, a, V::int(a[0].integer()? + a[1].integer()?)),
        "builtin.Int.subtract" => op!(_vm, a, V::int(a[0].integer()? - a[1].integer()?)),
        "builtin.Int.multiply" => op!(_vm, a, V::int(a[0].integer()? * a[1].integer()?)),
        "builtin.Int.negate" => op!(_vm, a, V::int(-a[0].integer()?)),
        "builtin.Int.divide" => op!(_vm, a, V::int(divide(a[0].integer()?, a[1].integer()?)?.0)),
        "builtin.Int.remainder" => op!(_vm, a, V::int(divide(a[0].integer()?, a[1].integer()?)?.1)),
        "builtin.Int.is_nonzero" => op!(_vm, a, V::boolean(a[0].integer()?.bits() != 0)),
        "builtin.Int.same" => op!(_vm, a, V::boolean(a[0].integer()? == a[1].integer()?)),
        "builtin.Int.le" => op!(_vm, a, V::boolean(a[0].integer()? <= a[1].integer()?)),
        "builtin.Int.ge" => op!(_vm, a, V::boolean(a[0].integer()? >= a[1].integer()?)),
        "builtin.Int.lt" => op!(_vm, a, V::boolean(a[0].integer()? < a[1].integer()?)),
        "builtin.Int.gt" => op!(_vm, a, V::boolean(a[0].integer()? > a[1].integer()?)),
        _ => return None,
    })
}
