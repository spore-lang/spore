//! Validate a standard module against the embedded primitive registry.
//! A source file's spelling never grants it this authority. Replacement
//! modules can be checked but cannot be executed with native implementations.
use super::*;

/// Higher-order behaviour of primitives without Spore bodies. The
/// termination pass must observe every call layer,
/// including when a primitive is passed as a value or partially applied.
#[derive(Clone, Copy)]
pub(super) enum CallablePrimitive {
    Sign,
    Return(usize),
    ConstantLine(usize),
}

impl CallablePrimitive {
    pub(super) fn lookup(name: &str) -> Option<Self> {
        Some(match name {
            "builtin.Int.induct" => Self::Sign,
            "builtin.Id.induct" | "builtin.Path.induct" => Self::Return(1),
            "builtin.Path.transport" => Self::Return(2),
            "builtin.Path.transport_refl" | "builtin.Path.induct_refl" => Self::ConstantLine(1),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
pub enum StandardModule {
    Builtin,
    Os,
    Task,
    Numeric,
    Bytes,
}

pub fn check_standard(module: StandardModule, input: &ast::Module) -> Result<()> {
    let (name, platform) = match module {
        StandardModule::Builtin => ("builtin", None),
        StandardModule::Os => ("os", None),
        StandardModule::Task => ("task", Some("task.run")),
        StandardModule::Numeric => ("numeric", None),
        StandardModule::Bytes => ("bytes", None),
    };
    if let Some(op) = &input.conflict {
        return Err(error(
            op.span,
            "operator_grouping",
            "unresolved operator in library",
        ));
    }
    let mut world = World::default();
    if name == "builtin" {
        if input
            .items
            .iter()
            .any(|i| i.kind == Kind::Import && i.name.node == "numeric")
        {
            let numeric = sporec_stdlib::MODULES[3];
            let dependency = ast::parse(numeric.source).expect("invalid embedded numeric");
            world.collect_scope(numeric.logical_name, &dependency.items, 0, true)?;
        }
    } else {
        let builtin = sporec_stdlib::MODULES[0];
        let dependency = ast::parse(builtin.source).expect("invalid embedded prelude");
        world.collect_scope(builtin.logical_name, &dependency.items, 0, true)?;
        if name != "numeric" {
            let numeric = sporec_stdlib::MODULES[3];
            let dependency = ast::parse(numeric.source).expect("invalid embedded numeric");
            world.collect_scope(numeric.logical_name, &dependency.items, 0, true)?;
        }
    }
    world.collect_scope(name, &input.items, 0, true)?;
    if let Some(q) = platform
        && !world.defs.contains_key(q)
    {
        return Err(error(
            Span::new(0, 0),
            "missing_definition",
            format!("missing platform declaration '{q}'"),
        ));
    }
    let mut registered = Checker {
        world: World::collect(&[])?,
        ..Checker::default()
    };
    let mut contracts = vec![];
    for (q, d) in &mut world.defs {
        if q.split('.').next() != Some(name) {
            continue;
        }
        // Bodyless platform implementations are registered by module and contract.
        d.trusted = platform == Some(q.as_str());
        if d.trusted && (d.item.body.is_some() || d.signature.is_some()) {
            return Err(d.error(
                "duplicate_name",
                format!("'{q}' already has a platform implementation"),
            ));
        }
        let declaration = registered.world.defs.get(q);
        let intrinsic = declaration.is_some_and(|r| r.item.source == Source::Primitive);
        if !intrinsic && d.item.source != Source::Primitive && !d.trusted {
            continue;
        }
        if !declaration.is_some_and(|r| {
            r.item.kind == d.item.kind
                && r.item.source == d.item.source
                && r.item.levels.len() == d.item.levels.len()
                && r.item.public == d.item.public
        }) || d.item.parent.is_some()
            || d.item.body.is_some()
        {
            return Err(d.error(
                "unknown_primitive",
                format!("unregistered declaration '{q}'"),
            ));
        }
        contracts.push(q.clone());
    }
    for q in world.defs.keys() {
        world.validate(q)?;
    }
    let mut supplied = Checker {
        world: world.clone(),
        ..Checker::default()
    };
    for q in contracts {
        let actual = supplied.primitive_contract(&q)?;
        let expected = registered.primitive_contract(&q)?;
        if actual != expected {
            return Err(world.defs[&q].error(
                "primitive_signature",
                format!("'{q}' must have type {expected}, found {actual}"),
            ));
        }
    }
    check_world(world).map(|_| ())
}

impl Checker {
    fn primitive_contract(&mut self, q: &str) -> Result<T> {
        let h = self.header(q)?;
        let d = &self.world.defs[q];
        let levels = d
            .item
            .levels
            .iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    n.clone(),
                    Universe(Height::variable(&format!("#level:{i}"))).into(),
                )
            })
            .collect();
        let sig = if d.item.kind == Kind::Type {
            let inferred = if matches!(q, "builtin.Id" | "builtin.Path" | "builtin.Ref") {
                Universe(Height::variable(&d.item.levels[0])).into()
            } else {
                T::universe(0)
            };
            h.result.unwrap_or(inferred).abstract_over(&h.generics)
        } else {
            h.ty(true).ok_or_else(|| {
                d.error("missing_type", "an intrinsic needs an explicit signature")
            })?
        };
        Ok(Image::default().canonical(&self.resolve_levels(&sig).sub(&levels)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_share_embedded_items_but_keep_package_declarations_local() {
        let input = ast::parse("static value: Bool = true;").unwrap();
        let first = World::package(&[input], &["example".into()]).unwrap();
        let invalid = ast::parse("import missing;").unwrap();
        assert!(matches!(World::collect(&[invalid]), Err(e) if e.code == "invalid_import"));

        let next = World::collect(&[]).unwrap();
        assert!(Rc::ptr_eq(
            &first.defs["builtin.Bool"].item,
            &next.defs["builtin.Bool"].item,
        ));
        assert!(first.defs.contains_key("#root.value"));
        assert!(!next.defs.contains_key("#root.value"));
        assert!(next.single.is_none() && next.files.is_empty());
    }

    #[test]
    fn short_preloaded_names_require_explicit_review() {
        let world = World::collect(&[]).unwrap();
        for key in world.children_of("builtin") {
            let item = &world.defs[key].item;
            if item.public.is_some() && item.kind != Kind::Operator {
                let name = &item.name.node;
                assert!(name == "Id" || name.chars().count() > 2, "{key}");
            }
        }
    }

    #[test]
    fn alpha_renaming_preserves_contracts_but_spelling_cannot_grant_authority() {
        let source = r#"
            pub primitive type@<i> Id[A:Type@<i>,start:A,end:A]: Type@<i> {
                pub primitive fn@<v> refl[T:Type@<v>](point:T) -> Id[T,point,point];
                pub primitive fn@<u,v> induct[T:Type@<u>,l:T,r:T](
                    family[z:T]: (p:Id[T,l,z]) -> Type@<v>,
                    initial:family(Id.refl(l)),proof:Id[T,l,r]
                ) -> family(proof);
            }
        "#;
        let module = ast::parse(source).unwrap();
        check_standard(StandardModule::Builtin, &module).unwrap();
        assert_eq!(
            check_standard(StandardModule::Os, &module)
                .unwrap_err()
                .code,
            "unknown_primitive"
        );
        assert_eq!(check(&[module]).err().unwrap().code, "unknown_primitive");
        for (from, to, code) in [
            ("family(proof);", "12;", "unknown_type"),
            ("family(proof);", "Id[T,l,l];", "primitive_signature"),
            ("]: Type@<i>", "]: Type@<i+1>", "primitive_signature"),
            ("point:T", "erased point:T", "primitive_signature"),
        ] {
            let input = ast::parse(&source.replace(from, to)).unwrap();
            assert_eq!(
                check_standard(StandardModule::Builtin, &input)
                    .unwrap_err()
                    .code,
                code
            );
        }
        let declaration = ast::parse("pub primitive static Id: Type;").unwrap();
        assert_eq!(
            check_standard(StandardModule::Builtin, &declaration)
                .unwrap_err()
                .code,
            "unknown_primitive"
        );
    }

    #[test]
    fn float_primitives_require_the_registered_width_and_name() {
        let source = sporec_stdlib::get("numeric").unwrap().source;
        for (signature, code) in [
            ("sqrt(x: F64) -> F32", "primitive_signature"),
            ("sqrt(x: F32) -> F64", "primitive_signature"),
            ("square(x: F32) -> F32", "unknown_primitive"),
        ] {
            let input = ast::parse(&source.replace("sqrt(x: F32) -> F32", signature)).unwrap();
            assert_eq!(
                check_standard(StandardModule::Numeric, &input)
                    .unwrap_err()
                    .code,
                code
            );
        }
    }

    #[test]
    fn path_transport_must_return_the_destination_fibre() {
        let source = r#"
            pub primitive type@<k> Path[T: Type@<k>, x: T, y: T] {
                pub primitive fn@<u, v> transport[A: Type@<u>, a: A, b: A](
                    F: A -> Type@<v>, p: Path[A, a, b], value: F(a)
                ) -> F(a);
            }
        "#;
        let module = ast::parse(source).unwrap();
        assert_eq!(
            check_standard(StandardModule::Builtin, &module)
                .unwrap_err()
                .code,
            "primitive_signature"
        );
    }

    #[test]
    fn ordinary_standard_bodies_cannot_skip_formation_or_termination() {
        let source = sporec_stdlib::MODULES[0].source;
        for (body, code) in [
            ("fn extra() -> Int { extra() }", "purity_mismatch"),
            ("fn extra() -> Int { false }", "type_mismatch"),
            ("fn extra() -> Int { 1 / 0 }", "missing_evidence"),
            ("fn extra() -> Int;", "missing_definition"),
        ] {
            let m = ast::parse(&format!("{source}\n{body}")).unwrap();
            assert_eq!(
                check_standard(StandardModule::Builtin, &m)
                    .unwrap_err()
                    .code,
                code
            );
        }
    }

    #[test]
    fn only_task_run_has_an_external_implementation() {
        let os = sporec_stdlib::MODULES[1].source;
        let task = sporec_stdlib::MODULES[2].source;
        let builtin = sporec_stdlib::MODULES[0].source;
        let start = os.find("fn encode_utf8(").unwrap();
        let end = os[start..].find("\n}").unwrap() + start + 2;
        for (module, input, code) in [
            (
                StandardModule::Os,
                os.replace(&os[start..end], "fn encode_utf8(text: Str) -> List[Byte];"),
                "missing_definition",
            ),
            (
                StandardModule::Builtin,
                builtin.replace(
                    "scalars(text: Str) -> List[Scalar]",
                    "scalars(text: Str) -> List[Str]",
                ),
                "primitive_signature",
            ),
            (
                StandardModule::Task,
                task.replace(" run[", " execute["),
                "missing_definition",
            ),
            (
                StandardModule::Task,
                task.replace(") ~> A;", ") -> A;"),
                "primitive_signature",
            ),
        ] {
            let m = ast::parse(&input).unwrap();
            assert_eq!(check_standard(module, &m).unwrap_err().code, code);
        }
    }

    #[test]
    fn the_os_module_can_prove_its_private_computation_laws() {
        let source = sporec_stdlib::MODULES[1].source;
        let laws = r#"
            static bytes: Path.from_text("中").bytes ~= [228u8,184u8,173u8] = refl([228u8,184u8,173u8]);
            static out: Either[Int, List[Byte]] = Either[Int, List[Byte]].Right { value: [228u8,184u8,173u8] };
            static encoded: encode_scalars([20013]) ~= out = refl(out);
        "#;
        let input = ast::parse(&format!("{source}\n{laws}")).unwrap();
        check_standard(StandardModule::Os, &input).unwrap();
    }

    #[test]
    fn embedded_contracts_and_bodies_are_checked() {
        for (module, source) in [
            StandardModule::Builtin,
            StandardModule::Os,
            StandardModule::Task,
            StandardModule::Numeric,
            StandardModule::Bytes,
        ]
        .into_iter()
        .zip(sporec_stdlib::MODULES)
        {
            let m = ast::parse(source.source).unwrap();
            if let Err(e) = check_standard(module, &m) {
                panic!(
                    "{}:{} {e:?}",
                    source.file_name,
                    source.source[..e.span.start].lines().count()
                )
            }
        }
    }

    #[test]
    fn numeric_module_is_not_preloaded_and_rejects_user_primitives() {
        let unqualified = ast::parse("static x: U8 = 1u8;").unwrap();
        assert_eq!(check(&[unqualified]).unwrap_err().code, "unknown_type");

        let wrong =
            ast::parse("pub primitive type F32 { pub primitive fn from_int(x: Int) -> F32; }")
                .unwrap();
        assert_eq!(
            check_standard(StandardModule::Builtin, &wrong)
                .unwrap_err()
                .code,
            "unknown_primitive"
        );

        let user_numeric = ast::parse(
            "pub primitive type U8 { pub primitive static min: U8; pub primitive fn to_int(x: U8) -> Int; }",
        )
        .unwrap();
        assert_eq!(
            check_package(&["numeric".into()], &[user_numeric])
                .unwrap_err()
                .code,
            "unknown_primitive"
        );
    }

    #[test]
    fn bytes_module_codecs_reduce_definitionally_for_clients() {
        let source = ast::parse(
            r#"
            import bytes;
            import numeric;

            static init: ByteArray = match ByteArray.new(12) {
                Option.Some { value: let b } => b,
                Option.None {} => ByteArray.from_list([])
            };
            static after_u32: ByteArray = match bytes.write_u32_le(init, 0, 0x04030201u32) {
                Option.Some { value: let b } => b,
                Option.None {} => init
            };
            static after_u64: ByteArray = match bytes.write_u64_be(after_u32, 4, 0x0102030405060708u64) {
                Option.Some { value: let b } => b,
                Option.None {} => after_u32
            };
            static want_u32: Option[numeric.U32] = Option[numeric.U32].Some { value: 0x04030201u32 };
            static want_u64: Option[numeric.U64] = Option[numeric.U64].Some { value: 0x0102030405060708u64 };
            static want_none: Option[numeric.U32] = Option[numeric.U32].None {};
            static check_u32: bytes.read_u32_le(after_u64, 0) ~= want_u32 = refl(want_u32);
            static check_u64: bytes.read_u64_be(after_u64, 4) ~= want_u64 = refl(want_u64);
            static check_oob: bytes.read_u32_le(after_u64, 10) ~= want_none = refl(want_none);
            fn float_codec_checks(b: ByteArray) -> Option[numeric.F64] {
                match bytes.write_f64_be(b, 0, 1.0f64) {
                    Option.None {} => Option[numeric.F64].None {},
                    Option.Some { value: let next } => bytes.read_f64_be(next, 0)
                }
            }
            "#,
        )
        .unwrap();
        check(&[source]).unwrap();
    }
}
