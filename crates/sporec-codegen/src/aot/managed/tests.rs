use super::*;
use sporec_typeck::core::Definition;

// Inspect the emitted flag: recomputing a literal and sharing one have
// identical observable results in a source-level test.
fn shares(mut image: Image, body: T, levels: Vec<String>, args: Vec<T>) -> bool {
    let entry = Global("value".into(), args).into();
    for (name, body, levels) in [("main", entry, vec![]), ("value", body, levels)] {
        image.definitions.insert(
            name.into(),
            Definition {
                body,
                ty: T::builtin("Unit"),
                levels,
            },
        );
    }
    let lower = Lower::new(&image, "main", Entry::Script(aot::Script::Value), None).unwrap();
    lower.program.functions[0]
        .body
        .iter()
        .find_map(|inst| match inst {
            Inst::Call(Api::Global, [_, _, flag], _) => Some(*flag != 0),
            _ => None,
        })
        .unwrap()
}

fn closed(body: T) -> bool {
    shares(Image::default(), body, vec![], vec![])
}

fn wrap(value: T) -> T {
    Record(T::named("Box"), vec![("item".into(), value)]).into()
}

#[test]
fn shares_monomorphic_data_and_preserves_lambda_sharing() {
    use sporec_typeck::numeric::{self, FloatBits, MachineInt::*};

    assert!(closed(Lambda(vec![], Unit.into()).into()));
    for atom in [
        Unit,
        Bool(true),
        Integer(7.into()),
        Natural(4.into()),
        Text("雪".into()),
        Scalar('雪'),
        Rational(numeric::Rational::from_pair(1.into(), 3.into()).unwrap()),
        Float(FloatBits::F32(0x8000_0000)),
        Float(FloatBits::F64(0x7ff8_0000_0000_0042)),
        MachineInt(U8(255)),
        MachineInt(U16(255)),
        MachineInt(U32(255)),
        MachineInt(U64(255)),
        MachineInt(I8(-1)),
        MachineInt(I16(-1)),
        MachineInt(I32(-1)),
        MachineInt(I64(-1)),
    ] {
        assert!(closed(atom.clone().into()), "{atom:?}");
        assert!(closed(wrap(wrap(atom.into()))));
    }
    assert!(!shares(
        Image::default(),
        Bool(true).into(),
        vec!["u".into()],
        vec![]
    ));
    assert!(!shares(
        Image::default(),
        Bool(true).into(),
        vec![],
        vec![T::universe(0)]
    ));
}

#[test]
fn checks_construction_including_hidden_and_strict_fields() {
    let call: T = Call(
        T::global("builtin.Int.negate"),
        vec![Integer(7.into()).into()],
    )
    .into();
    assert!(!closed(call.clone()));
    assert!(!closed(wrap(wrap(call.clone()))));
    let field = |execute| {
        Argument {
            value: Unit.into(),
            execute,
            erased: true,
        }
        .into()
    };
    assert!(closed(wrap(field(false))));
    assert!(!closed(wrap(field(true))));
    assert!(!closed(wrap(T::global("builtin.Int.negate"))));
    assert!(!closed(wrap(Lambda(vec![], Unit.into()).into())));
    for tag in [
        "builtin.Ref",
        "builtin.HostHandle",
        "task.Task.Done",
        "task.Ticket",
    ] {
        assert!(!closed(wrap(Record(T::named(tag), vec![]).into())));
    }
    let mut image = Image::default();
    image.types.insert("Box".into(), vec![]);
    image
        .case_indices
        .insert("Box".into(), vec![("#index:Box:0".into(), call)]);
    assert!(!shares(image, wrap(Unit.into()), vec![], vec![]));
}
