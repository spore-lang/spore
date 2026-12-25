use sporec_parser::{self, Kind};

#[test]
fn parses_verbatim_spore_spec_stdlib_modules() {
    for module in sporec_stdlib::MODULES {
        let parsed = sporec_parser::parse(module.source).unwrap_or_else(|err| {
            panic!(
                "failed to parse verbatim stdlib {} at {:?}: {}",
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
        "type T { cases { pub A; } }",
        "type T { module M; }",
        "type T { cases { A { import m; } } }",
        "type T { field@<u> x: Type@<u>; }",
        "static t = T { @<u> x: Int };",
        "[erased A: Type] x: A;",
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
        "cases {}",
        "static x = 1;",
        "primitive fn IO() ~> Int;",
        "x: Int;",
        "pub fn g() { 0 }",
        r#"@doc("孢") axiom static x: Int;"#,
    ] {
        let source = format!("fn f() {{ {item} 0 }}");
        assert!(sporec_parser::parse(&source).is_err(), "{source}");
    }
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
