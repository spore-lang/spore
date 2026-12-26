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
        pub fn made() -> (make(1).n ~= 3) { Id.refl(3) }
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
        static same: base.make(1).n ~= 3 = base.made();
        fn main() ~> Int { let r = Ref.new(35); adjust(read(api.load(base.Input { get: () => Ref.get(r) }))) }
    "#,
    );
    for files in [[app, bridge, base], [app, base, bridge]] {
        let p = package(&files).unwrap();
        assert_eq!(p.run().unwrap(), "42");
        assert!(p.signatures.contains_key("app.adjust"));
        assert!(p.signatures.contains_key("base.adjust"));
    }
    rejects(
        &[
            (
                "app.sp",
                "import base; static leak: base.make(1).n ~= 3 = Id.refl(3);",
            ),
            base,
        ],
        "type_mismatch",
    );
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
fn clients_depend_on_exported_laws_not_implementations() {
    let client = (
        "client.sp",
        "import api; fn law(n: Int) -> (api.next(n) ~= n + 1) { api.law(n) } fn main() -> Int { api.next(41) }",
    );
    for body in ["n + 1", "let one = 1; n + one"] {
        let source = format!(
            "pub fn next(n: Int) -> Int {{ {body} }}
            fn local(n: Int) -> (next(n) ~= n + 1) {{ refl(n + 1) }}
            pub fn law(n: Int) -> (next(n) ~= n + 1) {{ local(n) }}"
        );
        let api = ("api.sp", source.as_str());
        assert_eq!(package(&[client, api]).unwrap().run().unwrap(), "42");
        package(&[api, client]).unwrap();
        let leak = (
            "client.sp",
            "import api; static alias = api.next; static p: alias(1) ~= 2 = refl(2);",
        );
        rejects(&[api, leak], "type_mismatch");
        rejects(&[leak, api], "type_mismatch");
        rejects(
            &[("client.sp", "import api; static p = api.local(0);"), api],
            "private_member",
        );
    }
}

#[test]
fn open_unfolds_each_definition_without_exporting_its_name() {
    let api = "open static one = 1;
        open fn step(n: Int) -> Int { n + one }
        pub open fn next(n: Int) -> Int { step(n) }
        pub open static Element = Int;";
    let proof = "import api;
        static open: api.Element = 41;
        static alias = api.next;
        static proof: alias(open) ~= 42 = refl(42);
        fn main() -> Int { alias(open) }";
    let client = ("client.sp", proof);
    assert_eq!(
        package(&[client, ("api.sp", api)]).unwrap().run().unwrap(),
        "42"
    );
    for target in ["api.one", "api.step(1)"] {
        let src = format!("import api; static leak = {target};");
        rejects(&[("api.sp", api), ("client.sp", &src)], "private_member");
    }
    for declaration in ["static one", "fn step", "fn next", "static Element"] {
        let closed = api.replace(&format!("open {declaration}"), declaration);
        rejects(&[client, ("api.sp", &closed)], "type_mismatch");
    }
}

#[test]
fn a_restricted_open_alias_unfolds_exactly_one_step() {
    let api = "module api {
        pub fn step(n: Int) -> Int { n + 1 }
        pub(client) open static next = step;
    }";
    check(&format!(
        "{api} module client {{ static p: api.next(1) ~= api.step(1) = refl(api.step(1)); }}"
    ));
    reject(
        &format!("{api} module client {{ static p: api.next(1) ~= 2 = refl(2); }}"),
        "type_mismatch",
    );
    reject(
        &format!("{api} module client {{}} static x = api.next(1);"),
        "private_member",
    );
}

#[test]
fn open_must_agree_across_declarations_and_definitions() {
    for (signature, body, use_site) in [
        (
            "pub open fn keep(n: Int) -> Int;",
            "pub open fn keep(n: Int) -> Int { n }",
            "static p: m.keep(1) ~= 1 = refl(1);",
        ),
        (
            "pub open static Element: Type@<0>;",
            "pub open static Element = Int;",
            "static n: m.Element = 1;",
        ),
    ] {
        check(&format!("module m {{ {signature} {body} }} {use_site}"));
        for (a, b) in [(signature, body), (body, signature)] {
            reject(
                &format!("{a} {}", b.replace("open ", "")),
                "incompatible_signature",
            );
        }
    }
}

#[test]
fn nested_modules_own_their_equations_even_within_one_file() {
    let source = "module m {
        pub static k = 42;
        pub fn id[A: Type](x: A) -> A { x }
        pub type Box[A: Type] {
            pub field x: A;
            pub method read() -> A { x }
            pub method reads_x() -> (read() ~= x) { refl(x) }
            pub fn keep(x: A) -> A { x }
            pub fn kept(x: A) -> (Box[A].keep(x) ~= x) { refl(x) }
        }
        pub fn law() -> (id(k) ~= 42) { refl(42) }
    }
    static b = m.Box[Int] { x: 42 };";
    let program = format!(
        "{source}
        static p: m.id(m.k) ~= 42 = m.law();
        static q: b.read() ~= 42 = b.reads_x();
        static r: m.Box[Int].keep(42) ~= 42 = m.Box[Int].kept(42);
        fn main() -> Int {{ m.Box[Int].keep(b.read()) }}"
    );
    assert_eq!(run(&program), "42");
    let open = source.replace("pub fn keep", "pub open fn keep");
    check(&format!(
        "{open} static p: m.Box[Int].keep(42) ~= 42 = refl(42);"
    ));
    for term in ["m.k", "m.id(42)", "b.read()", "m.Box[Int].keep(42)"] {
        reject(
            &format!("{source} static leak: {term} ~= 42 = refl(42);"),
            "type_mismatch",
        );
    }
    reject(
        "module a { pub fn f() -> Int { 42 } } module b { static p: a.f() ~= 42 = refl(42); }",
        "type_mismatch",
    );
}

#[test]
fn an_open_wrapper_keeps_the_current_family_arguments_on_opaque_references() {
    let source = "module m {
        pub type Tag[n: Int] {
            pub static value: Int = n;
            pub open fn get() -> Int { Tag.value }
            pub fn law() -> (Tag.value ~= n) { refl(n) }
        }
    }";
    reject(
        &format!("{source} static bad: m.Tag[1].get() ~= m.Tag[2].get() = refl(m.Tag[1].get());"),
        "type_mismatch",
    );
    let program = format!(
        "{source}
        static proof: m.Tag[42].get() ~= 42 = m.Tag[42].law();
        fn main() -> Int {{ m.Tag[42].get() }}"
    );
    assert_eq!(run(&program), "42");
}

#[test]
fn public_inputs_project_but_defaults_properties_and_evidence_stay_opaque() {
    let source = "module m {
        pub type Item {
            pub field n: Int = 21;
            pub property twice: Int = n + n;
        }
        pub fn allowed(n: Int) -> Bool { true }
        pub fn evidence(n: Int) -> when (allowed(n)) { () }
    }
    static a = m.Item { n: 21 };
    static b = m.Item {};
    static explicit: a.n ~= 21 = refl(21);
    static proof: when (m.allowed(1)) = m.evidence(1);";
    assert_eq!(run(&format!("{source} static main = b.twice;")), "42");
    for claim in [
        "b.n ~= 21 = refl(21)",
        "a.twice ~= 42 = refl(42)",
        "when (m.allowed(1)) = ()",
    ] {
        reject(&format!("{source} static leak: {claim};"), "type_mismatch");
    }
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
fn the_standard_byte_range_is_public_but_a_user_refinement_is_not() {
    check("import os; static b: os.Byte = 255; static p: b.value ~= 255 = refl(255);");
    reject(
        "module m { pub static Byte = Int when (self >= 0, self < 256); }
         static b: m.Byte = 255;",
        "type_mismatch",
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

#[test]
fn opacity_is_enforced_across_all_post_elaboration_passes() {
    // 1. Variance: opaque type-level function cannot certify covariance
    //    (otherwise Bad[Wrapper] coerces to Bad[Int] without mapping x).
    let variance = r#"
        module api {
            pub fn Wrap(A: Type) -> Type { A }
            pub fn wrap[A: Type](x: A) -> Wrap(A) { x }
            pub fn unwrap[A: Type](x: Wrap(A)) -> A { x }
        }
        type Wrapper { pub field raw: Int; as super = raw; }
        type Bad[+A: Type] { pub field x: api.Wrap(A); }
        fn coerce(b: Bad[Wrapper]) -> Bad[Int] { b }
        fn main() -> Int {
            api.unwrap[Int](coerce(Bad[Wrapper] { x: api.wrap[Wrapper](Wrapper { raw: 42 }) }).x)
        }
    "#;
    reject(variance, "invalid_variance");
    assert_eq!(
        run(&variance.replace("pub fn Wrap", "pub open fn Wrap")),
        "42"
    );

    // 2. Positivity: opaque type-level function cannot certify strict positivity,
    //    while inheriting a type whose own module proved positivity remains valid.
    let positivity = r#"
        module api {
            pub fn Keep(A: Type) -> Type { A }
        }
        type Loop { pub field next: api.Keep(Loop); }
    "#;
    reject(positivity, "negative_recursion");
    check(&positivity.replace("pub fn Keep", "pub open fn Keep"));
    check(
        r#"
        module api {
            fn Keep(A: Type) -> Type { A }
            pub type Base[A: Type] { pub field x: Keep(A); }
        }
        type Good <: api.Base[Good] {}
    "#,
    );
    reject(
        r#"
        module api {
            pub fn Keep(A: Type) -> Type { A }
            pub type Base[A: Type] { pub field x: A; }
        }
        type BadSub <: api.Base[api.Keep(BadSub)] {}
    "#,
        "negative_recursion",
    );

    // 3. Deferred layout_bounds and projections: opaque projection target
    //    must not satisfy api.Box <: Int during deferred bound checking.
    let deferred_bound = r#"
        module api {
            pub static Secret = Int;
            pub type Box {
                pub field raw: Secret;
                as super = raw;
            }
        }
        type Check {
            pub field proof: api.Box <: Int;
        }
    "#;
    reject(deferred_bound, "invalid_bound");
    check(&deferred_bound.replace("pub static Secret", "pub open static Secret"));

    // 4. Termination measures & inductor aliases: opaque definitions must not
    //    unfold inside decreases comparisons or inductor recognition.
    let measures = r#"
        module api {
            pub fn pred(n: Nat) -> Nat {
                match n {
                    Nat.Zero {} => Nat.Zero {},
                    Nat.Succ { previous: let k } => k,
                }
            }
        }
        fn down(n: Nat) -> Int decreases n {
            match n {
                Nat.Zero {} => 0,
                Nat.Succ { ... } => down(api.pred(n)),
            }
        }
    "#;
    reject(measures, "invalid_decreases");
    check(&measures.replace("pub fn pred", "pub open fn pred"));
    check(
        r#"
        module api {
            static Target = Tree;
            pub type Tree {
                cases {
                    Leaf;
                    Fork { pub field grow: Int -> Target; }
                }
            }
            pub fn depth(t: Tree) -> Int {
                match t {
                    Tree.Leaf {} => 0,
                    Tree.Fork { grow: let f } => depth(f(0)),
                }
            }
        }
    "#,
    );
    let inductor_alias = r#"
        module api {
            pub static fold = List.induct;
        }
        fn run(xs: List[Int]) -> Int {
            api.fold[Int](_ => Int -> Int, x => x, (_, _, ih) => x => ih(x), xs)(0)
        }
    "#;
    reject(inductor_alias, "purity_mismatch");
    check(&inductor_alias.replace("pub static fold", "pub open static fold"));

    // 5. Kan carriers: direct aliases, field types, and higher-order callbacks
    //    must respect module opacity during check_carriers.
    let kan_direct = r#"
        module api {
            pub static Secret = Int;
            pub static value: Secret = 0;
        }
        static bad: Path[api.Secret, api.value, api.value] = @i => api.value;
    "#;
    reject(kan_direct, "non_kan_carrier");
    check(&kan_direct.replace("pub static Secret", "pub open static Secret"));

    let kan_callback = r#"
        module api {
            pub static Const = (_: Type) => Int;
        }
        fn use_family(F: Type -> Type, x: F(Ref[Int])) -> Path[F(Ref[Int]), x, x] { @i => x }
        fn client(x: api.Const(Ref[Int])) -> Path[api.Const(Ref[Int]), x, x] {
            use_family(api.Const, x)
        }
    "#;
    reject(kan_callback, "non_kan_carrier");
    check(&kan_callback.replace("pub static Const", "pub open static Const"));

    let kan_field = r#"
        module api {
            pub static Secret = Int;
            pub type Box { pub field x: Secret; }
        }
        fn bad(b: api.Box) -> Path[api.Box, b, b] { @i => b }
    "#;
    reject(kan_field, "non_kan_carrier");
    check(&kan_field.replace("pub static Secret", "pub open static Secret"));

    // 6. Implicit inferability warnings: opaque type-level functions must not
    //    unfold to leak whether their body ignores an implicit type parameter.
    let inferability = r#"
        module api {
            pub fn Hide(A: Type) -> Type { Int }
        }
        fn f[A: Type](x: api.Hide(A)) -> Int { 0 }
    "#;
    let checked = package(&[("example.sp", inferability)]).unwrap();
    assert!(
        checked.warnings.is_empty(),
        "opaque Hide must not unfold to warn: {:?}",
        checked.warnings
    );
    let open_inferability = inferability.replace("pub fn Hide", "pub open fn Hide");
    let open_checked = package(&[("example.sp", &open_inferability)]).unwrap();
    assert!(
        open_checked
            .warnings
            .iter()
            .any(|w| w.code == "W_IMPLICIT_UNINFERABLE"),
        "open Hide should expose missing inference source: {:?}",
        open_checked.warnings
    );
}

#[test]
fn specialized_runtime_members_do_not_reduce_in_definitional_equality() {
    let base = r#"
        type Box[A: Type] {
            pub field x: A;
            pub fn pure_fn(n: Int) -> Int { n + 1 }
            pub fn eff(n: Int) ~> Int { n + 1 }
            pub fn eff2(n: Int) ~> Int { n + 1 }
            pub method read_eff() ~> A { x }
            pub method read_eff2() ~> A { x }
            pub fn spin() ~> Int { Box[A].spin() }
        }
        static b = Box[Int] { x: 1 };
    "#;
    check(&format!(
        "{base}
        static ok_val: Box[Int].pure_fn(1) ~= 2 = refl(2);
        static ok_eta: Box[Int].pure_fn ~= ((n: Int) => n + 1) = refl(Box[Int].pure_fn);
        static ok_spin: Box[Int].spin ~= Box[Int].spin = refl(Box[Int].spin);"
    ));
    for bad in [
        "static bad: Box[Int].eff ~= ((n: Int) => n + 1) = refl(Box[Int].eff);",
        "static bad: Box[Int].eff ~= Box[Int].eff2 = refl(Box[Int].eff);",
        "static bad: b.read_eff ~= (() => 1) = refl(b.read_eff);",
        "static bad: b.read_eff ~= b.read_eff2 = refl(b.read_eff);",
    ] {
        reject(&format!("{base} {bad}"), "type_mismatch");
    }
}

#[test]
fn family_arguments_survive_mutual_recursion_and_axioms() {
    // Mutual recursion inside a generic type must keep owner arguments even
    // while the target definition is still in progress (cannot prove 1 ~= 2).
    reject(
        r#"
        type Box[n: Int] {
            pub fn f(k: Nat) -> Int decreases k {
                let _ = Box[n].bad();
                match k {
                    Nat.Zero {} => n,
                    Nat.Succ { previous: _ } => n,
                }
            }
            pub fn bad() -> (Box[1].f(Nat.Zero {}) ~= Box[2].f(Nat.Zero {})) {
                refl(Box[1].f(Nat.Zero {}))
            }
        }
    "#,
        "type_mismatch",
    );

    let mutual = r#"
        type Box[n: Int] {
            pub fn even(k: Nat) -> Int decreases k {
                match k {
                    Nat.Zero {} => n,
                    Nat.Succ { previous: let m } => Box.odd(m),
                }
            }
            pub fn odd(k: Nat) -> Int decreases k {
                match k {
                    Nat.Zero {} => 0,
                    Nat.Succ { previous: let m } => Box.even(m),
                }
            }
        }
    "#;
    reject(
        &format!(
            "{mutual} static bad: Box[1].even(Nat.Succ {{ previous: Nat.Succ {{ previous: Nat.Zero {{}} }} }}) ~= Box[2].even(Nat.Succ {{ previous: Nat.Succ {{ previous: Nat.Zero {{}} }} }}) = refl(1);"
        ),
        "type_mismatch",
    );
    assert_eq!(
        run(&format!(
            "{mutual}
            static two: Nat = Nat.Succ {{ previous: Nat.Succ {{ previous: Nat.Zero {{}} }} }};
            static proof: Box[42].even(two) ~= 42 = refl(42);
            fn main() -> Int {{ Box[42].even(two) }}"
        )),
        "42"
    );

    // Axiom members inside a generic type must keep their family arguments.
    let axioms = r#"
        module m {
            pub type Tag[n: Int] {
                pub axiom static value: Int;
                pub open fn get() -> Int { Tag.value }
            }
        }
    "#;
    check(&format!(
        "{axioms}
        static ok1: m.Tag[1].value ~= m.Tag[1].value = refl(m.Tag[1].value);
        static ok2: m.Tag[1].get() ~= m.Tag[1].value = refl(m.Tag[1].value);"
    ));
    reject(
        &format!("{axioms} static bad: m.Tag[1].value ~= m.Tag[2].value = refl(m.Tag[1].value);"),
        "type_mismatch",
    );
    reject(
        &format!("{axioms} static bad: m.Tag[1].get() ~= m.Tag[2].get() = refl(m.Tag[1].get());"),
        "type_mismatch",
    );
}
