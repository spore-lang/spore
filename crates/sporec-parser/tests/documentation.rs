use sporec_parser::parse::documentation::{bindings, extract};

#[test]
fn comments_belong_only_to_the_adjacent_declaration_and_never_escape_a_literal() {
    let source = "## 🌱\r\n\r\nstatic s = \"example\n## not prose\"; ## trailing\u{2028}pub type A;\n## detached\n\npub type B;\n## Body\n@since(\"1\") pub type C { cases { @doc(\"Leaf\") Leaf; } }";
    let docs = extract("m", source).unwrap();
    let entries = &docs.declarations;
    assert_eq!(
        entries.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
        ["🌱", "", "", "Body", "Leaf"]
    );
    assert_eq!(entries[1].line, 5);
    assert_eq!(entries[3].since.as_deref(), Some("1"));
    assert_eq!(entries[3].span.start, source.find("@since").unwrap());
    assert_eq!(entries[4].name, "m.C.Leaf");
    assert_eq!(entries[4].kind, "case");
    assert_eq!(entries[4].signature, "Leaf");
    assert_eq!(entries[4].tokens, ["Leaf"]);
    let first = extract("m", "## Not a module\npub type T;").unwrap();
    assert!(first.declarations[0].text.is_empty());
    assert_eq!(first.declarations[1].text, "Not a module");
}

#[test]
fn signatures_omit_bodies_but_retain_contract_defaults_and_inferred_initializers() {
    let source = r#"pub type T {
    pub field x: Int = 3;
    pub method f() -> F(T {}) { 1 }
    pub static a = T {x: 4};
    pub static b: T = T {x: 5};
    pub axiom static c: T;
}"#;
    let docs = extract("m", source).unwrap();
    let entries = &docs.declarations;
    assert_eq!(entries[2].signature, "pub field x: Int");
    assert_eq!(entries[2].tokens.last(), Some(&"3"));
    assert_eq!(entries[3].signature, "pub method f() -> F(T {})");
    assert_eq!(entries[4].signature, "pub static a");
    assert!(entries[4].tokens.contains(&"4"));
    assert_eq!(entries[5].tokens, ["static", "b", ":", "T"]);
    assert_eq!(entries[6].origin, Some("axiom"));
}

#[test]
fn metadata_errors_do_not_change_program_recognition() {
    let doc = extract("m", "## First\n@doc(\"Again\") @since(\" \") @doc.example(\"x\") @doc.example(\"x\") pub type T;").unwrap();
    assert_eq!(
        doc.errors
            .iter()
            .map(|e| e.message.as_str())
            .collect::<Vec<_>>(),
        ["duplicate @doc", "empty @since", "duplicate @doc.example"]
    );
}

#[test]
fn example_ranges_use_utf8_bytes_and_only_top_level_functions_and_values() {
    let source = "# 🌱\nstatic a = 1; # static b = 2;\ntype T { pub fn b() { 2 } }\nfn f() { 3 }";
    let names = bindings(source).unwrap();
    let snippets: Vec<_> = names
        .iter()
        .map(|n| &source[n.span.start..n.span.end])
        .collect();
    assert_eq!(snippets, ["static a = 1;", "fn f() { 3 }"]);
}
