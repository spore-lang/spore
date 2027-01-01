use super::*;
use sporec_typeck::core::{ArmHead, Definition, Slot};
use std::rc::Rc;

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
        ByteArray(Rc::new(vec![1, 2, 3])),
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

#[test]
fn ownership_lowering_moves_last_uses_and_drops_dead_option_wrappers() {
    use sporec_typeck::numeric::MachineInt::U8;

    let mut dup_image = Image::default();
    let dup_body: T = Call(
        T::global("builtin.ByteArray.append"),
        vec![T::local("b"), T::local("b")],
    )
    .into();
    dup_image.definitions.insert(
        "dup".into(),
        Definition {
            body: dup_body.lambda(&[Slot::new("b", T::builtin("ByteArray"))]),
            ty: T::builtin("ByteArray"),
            levels: vec![],
        },
    );
    dup_image.definitions.insert(
        "main".into(),
        Definition {
            body: Call(
                T::global("dup"),
                vec![ByteArray(Rc::new(vec![1, 2])).into()],
            )
            .into(),
            ty: T::builtin("ByteArray"),
            levels: vec![],
        },
    );
    let dup_prog = Lower::new(&dup_image, "main", Entry::Script(aot::Script::Value), None)
        .unwrap()
        .program;
    let dup_pushes: Vec<[u32; 3]> = dup_prog
        .functions
        .iter()
        .flat_map(|f| {
            f.body.iter().filter_map(|inst| match *inst {
                Inst::Call(Api::Push, args, None) => Some(args),
                _ => None,
            })
        })
        .collect();
    assert!(
        dup_pushes
            .windows(2)
            .any(|w| w[0][0] == w[1][0] && w[0][1] == 0 && w[1][1] == 1),
        "expected clone then move push for dup(b), got {dup_pushes:?}"
    );

    let mut chain_image = Image::default();
    let opt_none = T::from(Nominal(
        "builtin.Option.None".into(),
        vec![T::builtin("ByteArray")],
    ));
    let chain_scrutinee: T = Call(
        T::global("builtin.ByteArray.set"),
        vec![
            T::local("b"),
            Integer(0.into()).into(),
            MachineInt(U8(1)).into(),
        ],
    )
    .into();
    let chain_next: T = Call(
        T::global("builtin.ByteArray.set"),
        vec![
            T::local("next"),
            Integer(1.into()).into(),
            MachineInt(U8(2)).into(),
        ],
    )
    .into();
    let chain_match: T = Match(
        chain_scrutinee,
        vec![
            (
                ArmHead {
                    pattern: Pat::Record("builtin.Option.None".into(), vec![]),
                    guards: vec![],
                },
                Record(opt_none.clone(), vec![]).into(),
            ),
            (
                ArmHead {
                    pattern: Pat::Record(
                        "builtin.Option.Some".into(),
                        vec![("value".into(), Pat::Bind("next".into()))],
                    ),
                    guards: vec![],
                },
                chain_next,
            ),
        ],
    )
    .into();
    chain_image.definitions.insert(
        "chain".into(),
        Definition {
            body: chain_match.lambda(&[Slot::new("b", T::builtin("ByteArray"))]),
            ty: opt_none.clone(),
            levels: vec![],
        },
    );
    chain_image.definitions.insert(
        "main".into(),
        Definition {
            body: Call(
                T::global("chain"),
                vec![ByteArray(Rc::new(vec![0, 0])).into()],
            )
            .into(),
            ty: opt_none,
            levels: vec![],
        },
    );
    let chain_prog = Lower::new(
        &chain_image,
        "main",
        Entry::Script(aot::Script::Value),
        None,
    )
    .unwrap()
    .program;
    let has_field_drop_and_move = chain_prog.functions.iter().any(|f| {
        let mut saw_drop_opt = false;
        let mut saw_moved_push = false;
        for w in f.body.windows(2) {
            if let [
                Inst::Call(Api::Field, [_, opt, _], Some(_)),
                Inst::Call(Api::Drop, [dropped, 0, 0], None),
            ] = w
                && opt == dropped
            {
                saw_drop_opt = true;
            }
            if let Inst::Call(Api::Push, [_, 1, 0], None) = w[0] {
                saw_moved_push = true;
            }
        }
        saw_drop_opt && saw_moved_push
    });
    assert!(
        has_field_drop_and_move,
        "expected Api::Drop on Option wrapper after Api::Field and take=1 Push"
    );
}
