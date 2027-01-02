use super::*;
use sporec_typeck::core::{ArmHead, Definition, Slot};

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
        ByteArray(vec![1, 2, 3].into()),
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
            body: Call(T::global("dup"), vec![ByteArray(vec![1, 2].into()).into()]).into(),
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
                vec![ByteArray(vec![0, 0].into()).into()],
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
    assert!(chain_prog.functions.iter().any(|f| {
        f.body.iter().enumerate().any(|(i, inst)| {
            let Inst::Call(Api::LastField, [field, ..], Some(_)) = inst else {
                return false;
            };
            f.body[i + 1..].iter().any(
                |next| matches!(next, Inst::Call(Api::Push, [arg, 1, 0], None) if arg == field),
            )
        })
    }));
}

#[test]
fn a_record_can_release_one_field_but_not_an_observed_field_or_an_escaped_owner() {
    fn lowered(next: Inst) -> bool {
        let mut f = Function::default();
        let owner = f.slot();
        let field = f.slot();
        f.slot();
        f.call(Api::Arg, owner, 0, 0);
        f.call(Api::Field, field, owner, 4);
        f.body.push(next);
        f.call(Api::Return, field, 0, 0);
        lower_ownership(&mut f, &[vec![owner]]);
        f.body.iter().any(|inst| {
            matches!(
                inst,
                Inst::Call(Api::TakeField | Api::LastField, [1, 0, 4], _)
            )
        })
    }
    assert!(lowered(Inst::Call(Api::Field, [2, 0, 5], None)));
    assert!(!lowered(Inst::Call(Api::Field, [2, 0, 4], None)));
    assert!(!lowered(Inst::Call(Api::Push, [0, 0, 0], None)));
    assert!(!lowered(Inst::Call(Api::Copy, [2, 0, 0], None)));
    assert!(!lowered(Inst::Call(Api::Record, [2, 0, 0], None)));
}

#[test]
fn failed_guards_and_back_edges_keep_the_record_available() {
    for back_edge in [false, true] {
        let mut f = Function::default();
        let owner = f.slot();
        let field = f.slot();
        let sibling = f.slot();
        let failed = f.label();
        f.call(Api::Arg, owner, 0, 0);
        if back_edge {
            f.body.push(Inst::Label(failed));
        }
        f.call(Api::Field, field, owner, 4);
        f.test(Api::IsBool, [field, 1, 0], failed);
        f.call(Api::Field, sibling, owner, 5);
        f.call(Api::Return, sibling, 0, 0);
        if !back_edge {
            f.body.push(Inst::Label(failed));
            f.call(Api::Return, owner, 0, 0);
        }
        lower_ownership(&mut f, &[]);
        assert!(!f.body.iter().any(|inst| matches!(
            inst,
            Inst::Call(Api::TakeField | Api::LastField, [_, _, 4], _)
        )));
    }
}

#[test]
fn moving_on_one_arm_does_not_consume_the_other_arms_owner() {
    let mut f = Function::default();
    let input = f.slot();
    let condition = f.slot();
    let other = f.label();
    f.test(Api::IsBool, [condition, 1, 0], other);
    f.call(Api::Push, input, 0, 0);
    f.call(Api::Tail, condition, 0, 0);
    f.body.push(Inst::Label(other));
    f.call(Api::Return, input, 0, 0);
    let len = f.body.len();
    lower_ownership(&mut f, &[]);
    assert_eq!(len, f.body.len());
    assert!(matches!(f.body[1], Inst::Call(Api::Push, [_, 1, 0], _)));
}

#[test]
fn a_failed_field_lookup_leaves_the_owner_for_fallback() {
    let mut f = Function::default();
    let receiver = f.slot();
    let field = f.slot();
    let missing = f.label();
    f.test(Api::Field, [field, receiver, 4], missing);
    f.call(Api::Return, field, 0, 0);
    f.body.push(Inst::Label(missing));
    f.call(Api::Return, receiver, 0, 0);
    lower_ownership(&mut f, &[]);
    assert!(matches!(f.body[0], Inst::Call(Api::LastField, ..)));
}

#[test]
fn a_record_can_take_only_distinct_last_inputs() {
    fn takes(slots: Vec<u32>, result: u32) -> bool {
        let mut f = Function::default();
        let a = f.slot();
        f.slot();
        let record = f.slot();
        f.call(Api::Push, a, 0, 0);
        f.call(Api::Record, record, 0, 0);
        f.call(Api::Return, result, 0, 0);
        lower_ownership(&mut f, &[slots]);
        assert!(matches!(f.body[0], Inst::Call(Api::Push, [_, 0, 0], _)));
        matches!(f.body[1], Inst::Call(Api::TakeRecord, ..))
    }
    assert!(takes(vec![0, 1], 2));
    assert!(!takes(vec![1, 0], 1));
    assert!(!takes(vec![1, 1, 0], 2));
}

#[test]
fn transfer_a_getter_only_on_its_final_call() {
    let mut f = Function::default();
    let getter = f.slot();
    let result = f.slot();
    f.call(Api::Call, result, getter, 0);
    f.call(Api::Call, result, getter, 0);
    f.call(Api::Return, result, 0, 0);
    lower_ownership(&mut f, &[]);
    assert!(matches!(f.body[0], Inst::Call(Api::Call, ..)));
    assert!(matches!(f.body[1], Inst::Call(Api::TakeCall, ..)));
}
