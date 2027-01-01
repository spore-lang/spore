use sporec_parser::{format, parse, parse::documentation::extract};
use std::path::{Path, PathBuf};

fn collect_sp_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_sp_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("sp") {
            out.push(path);
        }
    }
}

#[test]
fn formats_spacing_indentation_and_preserves_comments_and_attributes() {
    let raw = r#"
@doc.module("""
Demo module docs.
""")

  # leading comment
type   Box[+A:Type@<0>]{
## doc comment
pub(package)   field value:A;
    pub   fn   get(self:Box[A])->A{self.value}
}


fn   twice[p:Purity](tick:()-[p]->Int)-[p]->Int{
    let   x=tick()+tick();   # inline note
    x- -1
}

static  pair_ty:Type@<0> = (:Int,:Int);
static  unit_ty:Type@<0> = (:);
prefix:70   "-"=Int.negate;
fn   raise(p:Path[Int,8,8])->Int{(@i=>p@i)@1}
static  bd = @i->Int@[i=0=>0,i=1=>1];
"#;

    let formatted = format(raw).expect("format succeeds");
    let expected = concat!(
        "@doc.module(\"\"\"\n",
        "Demo module docs.\n",
        "\"\"\")\n",
        "\n",
        "# leading comment\n",
        "type Box[+A: Type@<0>] {\n",
        "    ## doc comment\n",
        "    pub(package) field value: A;\n",
        "    pub fn get(self: Box[A]) -> A { self.value }\n",
        "}\n",
        "\n",
        "fn twice[p: Purity](tick: () -[p]-> Int) -[p]-> Int {\n",
        "    let x = tick() + tick(); # inline note\n",
        "    x - -1\n",
        "}\n",
        "\n",
        "static pair_ty: Type@<0> = (: Int, : Int);\n",
        "static unit_ty: Type@<0> = (:);\n",
        "prefix:70 \"-\" = Int.negate;\n",
        "fn raise(p: Path[Int, 8, 8]) -> Int { (@i => p@i)@1 }\n",
        "static bd = @i -> Int @[i = 0 => 0, i = 1 => 1];\n",
    );
    assert_eq!(formatted, expected);
    assert_eq!(format(&formatted).expect("idempotent"), formatted);
    assert_eq!(
        parse(&formatted).expect("formatted parses"),
        parse(raw).expect("raw parses")
    );
}

#[test]
fn formats_contextual_markers_without_reformatting_names_as_declarations() {
    let raw = r#"pub(client) fn pub(prefix:Int)->Int{
where(prefix)+pub(1)
}
type T
where T:Base{
prefix:Int;
infix:70;
prefix: 70 # split registration
"!"=prefix;
as
fn=pub;
}
"#;
    let formatted = format(raw).unwrap();
    assert_eq!(
        formatted,
        r#"pub(client) fn pub(prefix: Int) -> Int {
    where(prefix) + pub(1)
}
type T
    where T: Base {
    prefix: Int;
    infix: 70;
    prefix:70 # split registration
    "!" = prefix;
    as
        fn = pub;
}
"#
    );
    assert_eq!(parse(&formatted).unwrap(), parse(raw).unwrap());
    assert_eq!(format(&formatted).unwrap(), formatted);
}

#[test]
fn reindenting_nested_docs_preserves_text_and_updates_byte_offsets() {
    let raw = concat!(
        "pub type Demo {\r\n",
        "@doc(\"\"\"\r\n",
        "First 🌱.  \r\n",
        "\r\n",
        "  Indented line.\r\n",
        "\"\"\")\r\n",
        "pub fn id(x: Int) -> Int { x }\r\n",
        "}\r\n",
    );
    let formatted = format(raw).expect("format nested block string");
    let expected = concat!(
        "pub type Demo {\n",
        "    @doc(\"\"\"\n",
        "    First 🌱.  \n",
        "\n",
        "      Indented line.\n",
        "    \"\"\")\n",
        "    pub fn id(x: Int) -> Int { x }\n",
        "}\n",
    );
    assert_eq!(formatted, expected);
    let docs = extract("m", &formatted).unwrap();
    assert!(docs.errors.is_empty());
    let entry = docs
        .declarations
        .iter()
        .find(|d| d.name == "m.Demo.id")
        .unwrap();
    assert_eq!(entry.text, "First 🌱.  \n\n  Indented line.");
    assert_eq!(
        entry.offsets,
        [
            expected.find("First 🌱").unwrap(),
            expected.find("\n\n").unwrap() + 1,
            expected.find("  Indented line.").unwrap(),
        ]
    );
    assert_eq!(format(&formatted).expect("idempotent"), formatted);
    assert_eq!(
        parse(&formatted).expect("parses"),
        parse(raw).expect("raw parses")
    );
}

#[test]
fn only_when_introduces_a_match_guard() {
    let source = "fn f(n:Int)->Int{match n{let x when x>0=>x,_=>0}}";
    let formatted = format(source).unwrap();
    assert_eq!(parse(&formatted).unwrap(), parse(source).unwrap());
    assert_eq!(format(&formatted).unwrap(), formatted);
    assert!(parse(&source.replace("when", "if")).is_err());
}

#[test]
fn keeps_prefix_tokens_and_literal_whitespace_distinct() {
    for raw in [
        "static\u{a0}main = - -1;",
        "static main = \"\"\"\nabc  \n  \n\"\"\";",
        "static x = 0x_FF;\r\n# note\u{2028}static y = - -x;",
    ] {
        let formatted = format(raw).unwrap();
        assert_eq!(parse(&formatted).unwrap(), parse(raw).unwrap());
        assert_eq!(format(&formatted).unwrap(), formatted);
    }
}

#[test]
fn rejects_invalid_syntax() {
    assert!(format("fn broken(x: Int -> Int { x }").is_err());
}

#[test]
fn formats_continuation_arrow_opening_function_body() {
    let raw = concat!(
        "pub fn scope(x: Int)\n",
        "    -> Int {\n",
        "    x + 1\n",
        "}\n",
    );
    assert_eq!(format(raw).expect("formats continuation body"), raw);
}

#[test]
fn round_trips_and_is_idempotent_on_all_examples_and_stdlib() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    collect_sp_files(&root.join("examples"), &mut files);
    collect_sp_files(&root.join("stdlib"), &mut files);
    assert!(files.len() >= 15, "expected examples and stdlib .sp files");

    for path in files {
        let source = std::fs::read_to_string(&path).expect("read .sp file");
        let original_ast = parse(&source)
            .unwrap_or_else(|e| panic!("original {} failed to parse: {e:?}", path.display()));
        let once =
            format(&source).unwrap_or_else(|e| panic!("format {} failed: {e:?}", path.display()));
        let formatted_ast = parse(&once).unwrap_or_else(|e| {
            panic!(
                "formatted {} failed to parse: {e:?}\n{once}",
                path.display()
            )
        });
        assert_eq!(
            formatted_ast,
            original_ast,
            "AST mismatch after formatting {}",
            path.display()
        );
        let twice = format(&once)
            .unwrap_or_else(|e| panic!("second format {} failed: {e:?}", path.display()));
        assert_eq!(
            twice,
            once,
            "formatter is not idempotent on {}",
            path.display()
        );
    }
}

#[test]
fn extern_is_a_contextual_runtime_signature() {
    let src = "pub extern fn write(s:Str)~>Bool; static extern = 1;";
    let module = parse(src).unwrap();
    let formatted = format(src).unwrap();
    assert_eq!(parse(&formatted).unwrap(), module);
    assert_eq!(format(&formatted).unwrap(), formatted);
    for invalid in [
        "extern fn f() -> Bool;",
        "extern fn f() ~> Bool { true }",
        "type T { extern fn f() ~> Int; }",
        "fn f() { extern fn g() ~> Int; }",
        "extern static x: Int;",
    ] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn formats_guard_and_return_distinguishing_contextual_calls() {
    let src = r#"
        fn guard(n:Int)->Int{n}
        fn f(x:Int)->Int{
            let a=guard(x);
            guard (x>0) else {return a;};
            guard -x<0 else {return;};
            x
        }
    "#;
    let formatted = format(src).unwrap();
    assert!(formatted.contains("guard(x);"), "{formatted}");
    assert!(
        formatted.contains("guard (x > 0) else { return a; };"),
        "{formatted}"
    );
    assert!(
        formatted.contains("guard -x < 0 else { return; };"),
        "{formatted}"
    );
    assert_eq!(parse(&formatted).unwrap(), parse(src).unwrap());
    assert_eq!(format(&formatted).unwrap(), formatted);

    let ret_tuple = format("fn f()->(:Int,:Int){return(1,2);}").unwrap();
    assert!(ret_tuple.contains("return (1, 2);"), "{ret_tuple}");
    let ret_neg = format("fn f()->Int{return -1;}").unwrap();
    assert!(ret_neg.contains("return -1;"), "{ret_neg}");
}
