use sporec_parser::{self, Kind, Source, Statement, Term};

#[test]
fn parses_bundled_stdlib_modules() {
    for module in sporec_stdlib::MODULES {
        let parsed = sporec_parser::parse(module.source).unwrap_or_else(|err| {
            panic!(
                "failed to parse {} at {:?}: {}",
                module.file_name, err.span, err.message
            )
        });
        assert!(
            parsed.conflict.is_none(),
            "unexpected operator conflict in {}: {:?}",
            module.file_name,
            parsed.conflict
        );
        assert!(
            !parsed.items.is_empty(),
            "expected declarations in {}",
            module.file_name
        );
    }
}

#[test]
fn declarations_follow_their_immediate_scope() {
    for invalid in [
        "cases { A; }",
        "type T { cases { case A; } }",
        "type T { cases { case@<u> A; } }",
        "type T { cases { pub A; } }",
        "type T { module M; }",
        "type T { cases { A { import m; } } }",
        "type T { field@<u> x: Type@<u>; }",
        "type T { method read() -> Int; }",
        "static t = T { @<u> x: Int };",
        "[erased A: Type] x: A;",
        "open pub fn f() { 0 }",
        "pub open axiom fn f() -> Int;",
        "open primitive static T: Type;",
        "open type T;",
        "type T { open field n: Int; }",
        "axiom fn f() ~> Int;",
        "axiom fn f[p: Purity]() -[p]-> Int;",
    ] {
        assert!(sporec_parser::parse(invalid).is_err(), "{invalid}");
    }
    for prefix in ["pub", "pub(m)", r#"@doc("孢")"#] {
        for item in ["cases {}", "x: Int;", r#"prefix:70 "-" = neg;"#] {
            let source = format!("type T {{ {prefix} {item} }}");
            assert!(sporec_parser::parse(&source).is_err(), "{source}");
        }
    }
    for item in [
        "type T;",
        "module M;",
        "import m;",
        "static x = 1;",
        "primitive fn IO() ~> Int;",
        "x: Int;",
        "pub fn g() { 0 }",
        "open fn g() { 0 }",
        r#"@doc("孢") axiom static x: Int;"#,
    ] {
        let source = format!("fn f() {{ {item} 0 }}");
        assert!(sporec_parser::parse(&source).is_err(), "{source}");
    }
}

#[test]
fn static_binders_allow_contextual_names_but_not_reserved_words_or_wildcards() {
    for name in ["_", "field", "when"] {
        let source = format!("static {name} = 1;");
        assert!(sporec_parser::parse(&source).is_err(), "{source}");
    }
    let module = sporec_parser::parse("static axiom = 1;").unwrap();
    assert_eq!(module.items[0].name.node, "axiom");
    assert_eq!(module.items[0].source, Source::Ordinary);
}

#[test]
fn valid_binders_and_local_declarations_round_trip() {
    let source = r#"
        module M {
            import m;
            type@<u> T[A:Type@<u>] {
                cases { @doc("孢") @<v> C[B:Type@<v>] { pub erased field x:A; } }
                primitive fn io() ~> Int;
                primitive fn apply[p:Purity](f:()-[p]->Int) -[p]-> Int;
                [erased:Type] x: erased;
                pub(m) open fn open(n: Int) -> Int { n }
                open static value = open(0);
            }
            fn run() {
                axiom fn f(erased x:Int) -> Int;
                fn g(x:Int) { x }
                overload id { g; }
                prefix:70 "!" = id;
                let overload = !1;
                g(overload);
                T@<0>[Int].C { x:overload }
            }
        }
    "#;
    let formatted = sporec_parser::format(source).unwrap();
    assert_eq!(
        sporec_parser::parse(&formatted).unwrap(),
        sporec_parser::parse(source).unwrap()
    );
    assert_eq!(sporec_parser::format(&formatted).unwrap(), formatted);
}

#[test]
fn declaration_words_can_name_calls_or_prefix_a_string_in_a_block() {
    for word in [
        "pub",
        "axiom",
        "primitive",
        "where",
        "as",
        "prefix",
        "infix",
        "infixl",
        "infixr",
    ] {
        let source = format!(r#"fn {word}(x: Int) {{ x }} fn f() {{ {word}(1); {word}"ok" }}"#);
        let module = sporec_parser::parse(&source).unwrap();
        assert_eq!(module.items[0].name.node, word);
        let Term::Block(stmts, Some(result)) = &module.items[1].body.as_ref().unwrap().node else {
            panic!("{source}");
        };
        assert!(matches!(&stmts[..], [Statement::Do(call)]
            if matches!(&call.node, Term::Apply(f, _) if f.name() == Some(word))));
        assert_eq!(result.node, Term::Str(format!(r#"{word}"ok""#)));
        let block = format!("static x = {word}\"\"\"\nok\n\"\"\";");
        assert!(sporec_parser::parse(&block).is_err(), "{word}");
    }
}

#[test]
fn contextual_declarations_do_not_capture_membership_heads() {
    let source = r#"
        pub(client.inner) axiom fn pub(x: Int) -> Int;
        pub primitive type where where where: Type {
            as type = where;
            prefix:70 "!" = prefix;
            pub: T;
            pub(client.inner): T;
            pub(1 + 2).as: T;
            axiom: T;
            primitive: T;
            as: T;
            prefix: 70;
        }
    "#;
    let module = sporec_parser::parse(source).unwrap();
    let f = &module.items[0];
    assert_eq!(f.public.as_deref(), Some("client.inner"));
    assert_eq!(f.source, Source::Axiom);
    let ty = &module.items[1];
    assert_eq!(ty.source, Source::Primitive);
    assert_eq!(ty.constraints[0].0.name(), Some("where"));
    assert_eq!(ty.members[0].kind, Kind::AsType);
    assert_eq!(ty.members[1].kind, Kind::Operator);
    for item in &ty.members[2..] {
        assert_eq!(item.kind, Kind::Assertion);
        assert_eq!(item.public, None);
        assert_eq!(item.source, Source::Ordinary);
    }
}

#[test]
fn cases_only_introduces_a_group_before_a_type_member_block() {
    let source = r#"type T {
        cases: Type;
        cases { case; cases { cases {} } }
    }
    fn case(cases: Int) -> Int { cases }
    static cases = case(1);"#;
    let module = sporec_parser::parse(source).unwrap();
    let members = &module.items[0].members;
    assert_eq!(members[0].kind, Kind::Assertion);
    assert_eq!(members[1].kind, Kind::Cases);
    let branches = &members[1].members;
    assert_eq!(branches[0].kind, Kind::Case);
    assert_eq!(branches[0].name.node, "case");
    assert_eq!(branches[1].name.node, "cases");
    assert_eq!(branches[1].members[0].kind, Kind::Cases);
    assert!(branches[1].members[0].members.is_empty());
    let formatted = sporec_parser::format(source).unwrap();
    assert_eq!(sporec_parser::parse(&formatted).unwrap(), module);
    assert_eq!(sporec_parser::format(&formatted).unwrap(), formatted);
}

#[test]
fn cases_in_a_result_block_can_construct_a_record_but_not_declare_branches() {
    let module = sporec_parser::parse("type cases; fn make() -> cases { cases {} }").unwrap();
    let Term::Block(stmts, Some(value)) = &module.items[1].body.as_ref().unwrap().node else {
        panic!("expected a block with a result");
    };
    assert!(stmts.is_empty());
    assert!(matches!(&value.node, Term::Record(ty, fields)
        if ty.name() == Some("cases") && fields.is_empty()));
    assert!(sporec_parser::parse("type cases; fn make() -> cases { cases { A; } }").is_err());
}

#[test]
fn refinement_is_a_contextual_rule_not_a_member_name() {
    let module =
        sporec_parser::parse("type R { pub field from: Int; refines from; fn refines() { 1 } }")
            .unwrap();
    let members = &module.items[0].members;
    assert_eq!(members[1].kind, Kind::Refines);
    assert_eq!(members[1].body.as_ref().unwrap().name(), Some("from"));
    assert_eq!(members[2].name.node, "refines");
    for rule in ["from n;", "refines n + 1;", "pub refines n;"] {
        assert!(sporec_parser::parse(&format!("type R {{ {rule} }}")).is_err());
    }
}

#[test]
fn block_string_blank_lines_must_share_the_closing_prefix() {
    let parse = |line| sporec_parser::parse(&format!("static s = \"\"\"\n{line}\n\t \"\"\";"));
    for line in ["", "\t", "\t  ", "\t text"] {
        parse(line).unwrap();
    }
    for line in [" ", " \t", "\t\t", "\u{a0}"] {
        assert!(parse(line).is_err(), "{line:?}");
    }
}

#[test]
fn a_grouped_constructor_head_can_have_trailers_before_the_record() {
    for (grouped, plain) in [
        ("(F).A {}", "F.A {}"),
        ("(F)[Int].A {}", "F[Int].A {}"),
        ("(F.A {})", "F.A {}"),
    ] {
        let parse =
            |pattern| sporec_parser::parse(&format!("type F {{ match {pattern}; }}")).unwrap();
        assert_eq!(parse(grouped), parse(plain));
    }
}

#[test]
fn parses_doc_attributes_block_strings_purity_and_tasks() {
    let source = r####"
@doc.module("""
Sample module verifying new-edition frontend syntax.
""")

import task;

## Applies a purity-polymorphic callback.
@doc.example("sample-case#result")
pub fn@<u> apply[A: Type@<u>, B: Type@<u>, p: Purity](f: A -[p]-> B, x: A) -[p]-> B {
    f(x)
}

pub fn run_pair(a: task.Task[Int, _ => Int, Int]) -> task.Task[Int, _ => Int, Int] {
    task {
        let x = await a;
        x
    }
}
"####;
    let parsed = sporec_parser::parse(source).expect("new-edition syntax should parse");
    assert!(parsed.conflict.is_none());
    let kinds: Vec<Kind> = parsed.items.iter().map(|item| item.kind).collect();
    assert_eq!(kinds, vec![Kind::Import, Kind::Fn, Kind::Fn]);
}

#[test]
fn parses_extern_functions_and_keeps_extern_contextual() {
    let source = "pub extern fn write(text: Str) ~> Bool;\nstatic extern = 1;";
    let module = sporec_parser::parse(source).unwrap();
    assert_eq!(module.items[0].kind, Kind::Fn);
    assert_eq!(module.items[0].source, Source::Extern);
    assert_eq!(module.items[1].kind, Kind::Static);
    assert_eq!(module.items[1].name.node, "extern");
    assert_eq!(module.items[1].source, Source::Ordinary);
    assert_ne!(
        module,
        sporec_parser::parse("pub fn write(text: Str) ~> Bool;\nstatic extern = 1;").unwrap()
    );
    for (source, levels, generics) in [
        ("pub extern fn write[A: Type](x: A) ~> Bool;", 0, 1),
        ("pub extern fn@<u> stdout_write(text: Str) ~> Int;", 1, 0),
        (
            "pub extern fn stdout_write[A: Type](text: Str) ~> Int;",
            0,
            1,
        ),
    ] {
        let parsed = sporec_parser::parse(source).unwrap();
        let item = &parsed.items[0];
        assert_eq!(item.source, Source::Extern);
        assert_eq!((item.levels.len(), item.generics.len()), (levels, generics));
    }
    for invalid in [
        "pub extern fn write(text: Str) -> Bool;",
        "pub extern fn write(text: Str) ~> Bool { true }",
        "pub open extern fn write(text: Str) ~> Bool;",
        "pub extern static x: Int;",
        "type T { pub extern fn write(text: Str) ~> Bool; }",
        "fn f() -> Unit { extern fn write(text: Str) ~> Bool; () }",
    ] {
        assert!(sporec_parser::parse(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn parse_errors_include_targeted_help_for_common_syntax_differences() {
    let legacy = sporec_parser::parse("type Prio { cases { case P2; } }").unwrap_err();
    assert!(
        legacy.help.as_deref().unwrap_or("").contains("omit `case`"),
        "{legacy:?}"
    );

    let comma = sporec_parser::parse("type Color { cases { Red, Green } }").unwrap_err();
    assert!(
        comma
            .help
            .as_deref()
            .unwrap_or("")
            .contains("terminate branches"),
        "{comma:?}"
    );

    let keyword = sporec_parser::parse("fn match(x: Int) -> Int { x }").unwrap_err();
    assert!(
        keyword
            .help
            .as_deref()
            .unwrap_or("")
            .contains("reserved keyword"),
        "{keyword:?}"
    );

    // Inner errors inside a `cases` branch body must not emit the comma terminator hint.
    let inner_comma =
        sporec_parser::parse("type T { cases { A { fn f(x: , y: Int) -> Int { x } } } }")
            .unwrap_err();
    assert!(
        !inner_comma
            .help
            .as_deref()
            .unwrap_or("")
            .contains("terminate branches"),
        "{inner_comma:?}"
    );

    // Valid contextual uses of `case` as a branch identifier still parse cleanly.
    assert!(sporec_parser::parse("type T { cases { case; } }").is_ok());
    assert!(sporec_parser::parse("type T { cases { case { pub field x: Int; } } }").is_ok());

    let docs = sporec_parser::parse::documentation::extract(
        "demo",
        r#"
@doc.example("bad\nescape")
@doc.example("")
pub fn ok() -> Int { 1 }
pub(client) fn hidden() -> Int { 2 }
"#,
    )
    .unwrap();
    let msgs: Vec<_> = docs.errors.iter().map(|e| e.message.as_str()).collect();
    assert!(
        msgs.iter().any(|m| m.contains("invalid escape")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter().any(|m| m.contains("empty @doc.example")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter().any(|m| m.contains("missing docstring")),
        "{msgs:?}"
    );
}
