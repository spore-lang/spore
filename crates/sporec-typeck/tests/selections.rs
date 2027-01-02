use sporec_parser::{Kind, parse};
use sporec_typeck::{MemberSelection, check_package, check_package_with_selections};

fn views(selection: &MemberSelection) -> Vec<String> {
    selection.path.iter().map(ToString::to_string).collect()
}

#[test]
fn inherited_method_specializes_self_at_the_use_and_preserves_the_report() {
    let source = r#"
        type Counter { pub field value: Int; pub method same() -> Self { self } }
        type Child <: Counter;
        static child = Child { value: 1 };
        static view: Counter = child;
        static label = "孢";
        static kept = child.same();
        static widened = view.same();
        fn retry(stop: Bool) { if stop {0} else {retry(stop)} }
    "#;
    let names = ["sample".into()];
    let modules = [parse(source).unwrap()];
    let ordinary = check_package(&names, &modules).unwrap();
    let (report, selected) = check_package_with_selections(&names, &modules).unwrap();
    assert_eq!(ordinary.instance_members, report.instance_members);
    assert_eq!(ordinary.signatures, report.signatures);
    assert_eq!(report.signatures["retry"].to_string(), "Bool ~> Int");
    assert_eq!(selected.len(), 2);
    for (s, text, path, receiver) in [
        (
            &selected[0],
            "child.same",
            vec!["Child", "Counter"],
            "Child",
        ),
        (&selected[1], "view.same", vec!["Counter"], "Counter"),
    ] {
        assert_eq!(&source[s.span.start..s.span.end], text);
        assert_eq!(s.file, 0);
        assert_eq!(s.key, "Counter.same");
        assert_eq!(s.key, report.instance_members[&(s.file, s.span.end)].key);
        assert_eq!(s.kind, Kind::Method);
        assert_eq!(views(s), path);
        assert_eq!(s.self_type.to_string(), receiver);
        assert_eq!(s.ty.to_string(), format!("() -> {receiver}"));
    }
}

#[test]
fn winning_path_keeps_instantiated_parents_and_the_source_file() {
    let base =
        parse("pub type Root[A: Type] { pub field n: A; } pub type Via[A: Type] <: Root[A];")
            .unwrap();
    let use_site = "import base; type Leaf <: base.Via[Int]; fn read(l: Leaf) -> Int { l.n }";
    let (_, selected) = check_package_with_selections(
        &["base".into(), "use_site".into()],
        &[base, parse(use_site).unwrap()],
    )
    .unwrap();
    assert_eq!(selected.len(), 1);
    let s = &selected[0];
    assert_eq!(s.file, 1);
    assert_eq!(&use_site[s.span.start..s.span.end], "l.n");
    assert_eq!(s.key, "base.Root.n");
    assert_eq!(
        views(s),
        ["use_site.Leaf", "base.Via[Int]", "base.Root[Int]"]
    );
    assert_eq!(s.ty.to_string(), "Int");
}

#[test]
fn only_the_winning_parent_is_recorded() {
    for parents in ["Leaf <: Fixed, Leaf <: Open", "Leaf <: Open, Leaf <: Fixed"] {
        let module = parse(&format!(
            "type Root {{ pub field n: Int; }}
             type Open <: Root;
             type Fixed <: Root {{ pub property n: Int = 9; pub fn n() -> Int {{ 1 }} }}
             type Leaf where {parents};
             fn get(x: Leaf) -> Int {{ x.n + Fixed.n() }}"
        ))
        .unwrap();
        let (_, selected) = check_package_with_selections(&["sample".into()], &[module]).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].key, "Fixed.#instance:n");
        assert_eq!(selected[0].kind, Kind::Property);
        assert_eq!(views(&selected[0]), ["Leaf", "Fixed"]);
    }
}

#[test]
fn implicit_interpretations_do_not_replace_navigation_entries() {
    let source = r#"
        type F {
            pub field carrier: Type@<0>;
            pub field op: carrier -> carrier;
            as type = self.carrier;
            as fn = op;
        }
        type Holder { pub field f: F; }
        fn use(h: Holder, x: h.f) -> h.f { h.f(x) }
    "#;
    let (report, selected) =
        check_package_with_selections(&["sample".into()], &[parse(source).unwrap()]).unwrap();
    for (key, kind) in [("F.as type", Kind::AsType), ("F.as fn", Kind::AsFn)] {
        let s = selected.iter().find(|s| s.kind == kind).unwrap();
        assert_eq!(s.key, key);
        assert_eq!(views(s), ["F"]);
        assert_eq!(&source[s.span.start..s.span.end], "h.f");
        assert_eq!(
            report.instance_members[&(s.file, s.span.end)].key,
            "Holder.f"
        );
    }
}

#[test]
fn invalid_packages_fail_with_the_original_diagnostic() {
    let module = parse("type T { pub field n: Int; } fn bad(t: T) -> Bool { t.n }").unwrap();
    for names in [vec![], vec!["sample".into()]] {
        let modules = std::slice::from_ref(&module);
        let err = check_package(&names, modules).unwrap_err();
        let traced = check_package_with_selections(&names, modules).unwrap_err();
        assert_eq!(err.code, traced.code);
        assert_eq!(err.span, traced.span);
        assert_eq!(err.message, traced.message);
    }
}

#[test]
fn retrying_a_list_element_keeps_one_selection_per_role() {
    let source = r#"
        type F { pub field op: Int -> Int; as fn = op; }
        type Holder { pub field f: F; }
        fn use(h: Holder) { [(h.f(1), []), (2, [3])] }
    "#;
    let (_, selected) =
        check_package_with_selections(&["sample".into()], &[parse(source).unwrap()]).unwrap();
    // The empty list needs the second element to fix its type. Both attempts
    // visit the field and its call interpretation at exactly the same span.
    let keys: Vec<_> = selected
        .iter()
        .filter(|s| &source[s.span.start..s.span.end] == "h.f")
        .map(|s| s.key.as_str())
        .collect();
    assert_eq!(keys, ["Holder.f", "F.as fn"]);
}
