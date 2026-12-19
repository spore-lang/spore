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
