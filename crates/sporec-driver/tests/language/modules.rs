use super::*;

fn package(files: &[(&str, &str)]) -> Result<CheckedFiles, CheckFailure> {
    CheckedFiles::from_sources(
        files
            .iter()
            .map(|(name, src)| source_file(*name, *src))
            .collect(),
    )
}

fn rejects(files: &[(&str, &str)], code: &str) {
    let Err(CheckFailure::Diagnostics { diagnostics, .. }) = package(files) else {
        panic!("expected {code} for {files:?}")
    };
    assert_eq!(diagnostics[0].code, code, "{files:?}\n{diagnostics:?}");
}

#[test]
fn qualified_members_keep_their_identity_across_files() {
    let base = (
        "base.sp",
        r#"
        pub type Token { pub field n: Int; }
        fn adjust(x:Int) -> Int { x+2 }
        pub fn make(n:Int) -> Token { Token { n: adjust(n) } }
        pub type Input { pub field get: () ~> Int; }
        pub fn load(input: Input) ~> Token { make(input.get()) }
    "#,
    );
    let bridge = (
        "api.sp",
        "import base; pub fn load(input: base.Input) ~> base.Token { base.load(input) }",
    );
    let app = (
        "app.sp",
        r#"
        import api;
        import base;
        fn adjust(x:Int) -> Int { x+5 }
        fn read(x: base.Token) -> Int { x.n }
        static same: base.make(1).n ~= 3 = Id.refl(3);
        fn main() ~> Int { let r = Ref.new(35); adjust(read(api.load(base.Input { get: () => Ref.get(r) }))) }
    "#,
    );
    for files in [[app, bridge, base], [app, base, bridge]] {
        let p = package(&files).unwrap();
        assert_eq!(p.run().unwrap(), "42");
        assert!(p.signatures.contains_key("app.adjust"));
        assert!(p.signatures.contains_key("base.adjust"));
    }
    rejects(&[("app.sp", "static main=make(5);"), base], "unknown_value");
    rejects(
        &[("app.sp", "import base; static main=make(1);"), base],
        "unknown_value",
    );
    rejects(
        &[("app.sp", "import base; static main=base.adjust(1);"), base],
        "private_member",
    );
}

#[test]
fn imports_bind_only_the_named_module_and_stay_private() {
    for source in [
        "import task.Task;",
        "import builtin.Id.refl;",
        "import pkg.tools;",
        "import task.*;",
        "import task as work;",
        "pub import task;",
        "pub(pkg) import task;",
        "@doc(\"x\") import task;",
        "module m { import task.Task; }",
        "fn f() -> Int { import task; 1 }",
    ] {
        reject(source, "parse-error");
    }
    check(
        "import task; fn P(n:Int) -> Type { Int } fn work() -> task.Task[Int,P,Int] { task.Task.request[Int,P](1) }",
    );
    reject("import task; static t = Task;", "unknown_value");
    reject("import task; pub static other = task;", "not_value");
    reject("import absent;", "invalid_import");
    reject("import os; overload os { Int.subtract; }", "duplicate_name");
    reject("import task; import task;", "duplicate_name");

    let data = (
        "data.sp",
        "pub static shown=1; module detail { pub static hidden = 9; }",
    );
    let facade = ("api.sp", "import data; pub static value = data.shown;");
    rejects(
        &[
            ("app.sp", "import api; static main=api.data.shown;"),
            facade,
            data,
        ],
        "private_member",
    );
    rejects(
        &[
            ("app.sp", "import data; static main=data.detail.hidden;"),
            data,
        ],
        "private_member",
    );
}

#[test]
fn a_single_letter_tree_name_belongs_to_the_user() {
    reject(
        "fn inspect(tree: W[Bool, _ => Unit]) -> Unit { () }",
        "unknown_type",
    );
    check("type W { pub field size: Int; } static tree = W { size: 3 };");
}

#[test]
fn preloaded_reflexivity_is_a_transparent_polymorphic_binding() {
    check(
        r#"
        import builtin;
        static same: 1 ~= 1 = refl(1);
        static higher: Int ~= Int = builtin.refl(Int);
        static functions: refl[Int] ~= Id.refl[Int] = Id.refl(Id.refl[Int]);
        static witness: same ~= Id.refl(1) = refl(same);
    "#,
    );
}

#[test]
fn induction_reduces_through_transparent_aliases_but_not_a_shadowing_axiom() {
    check(
        r#"
        static@<u> witness = refl@<u>;
        static@<u> proof = witness@<u>;
        fn@<u, v> beta[A: Type@<u>, a: A](
            C[x: A]: (q: Id[A, a, x]) -> Type@<v>, d: C(refl(a))
        ) -> (Id.induct(C, d, proof[A](a)) ~= d) { refl(d) }

        static at_int = Id.refl[Int];
        static concrete: Id.induct[Int,1,1]([x] => q => Int, 42, at_int(1)) ~= 42 = refl(42);
    "#,
    );
    reject(
        r#"
        axiom fn refl(a: Int) -> Id[Int,a,a];
        static forged: Id.induct[Int,1,1]([x] => q => Int, 42, refl(1)) ~= 42 = Id.refl(42);
    "#,
        "type_mismatch",
    );
}

#[test]
fn files_cannot_complete_other_files_or_reuse_module_names() {
    rejects(
        &[
            ("a.sp", "fn make() -> Int;"),
            ("b.sp", "fn make() -> Int { 1 }"),
        ],
        "missing_definition",
    );
    rejects(
        &[("x/a.sp", "static n=1;"), ("y/a.sp", "static m=2;")],
        "duplicate_module",
    );
}

#[test]
fn a_local_module_named_like_a_library_does_not_own_its_primitives() {
    assert_eq!(
        run("module builtin {pub static answer=42;} static main=builtin.answer;"),
        "42"
    );
    reject(
        "module builtin {pub primitive type Str;}",
        "unknown_primitive",
    );
    assert_eq!(
        run("module os {pub static zero=0;} static main=os.zero;"),
        "0"
    );
}

#[test]
fn tuple_values_are_not_type_annotations() {
    check("fn pair(a:Int,b:Bool) -> (:Int,:Bool) { (a,b) } fn u() -> (:) { () }");
    reject(
        "fn pair(a:Int,b:Bool) -> (Int,Bool) { (a,b) }",
        "unknown_type",
    );
    reject("fn u() -> () { () }", "unknown_type");
}
