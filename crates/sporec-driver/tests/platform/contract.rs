use super::*;

#[test]
fn a_fill_checks_the_project_snapshot_without_editing_its_dependencies() {
    let project = Project::new();
    let root = project.0.path();
    let report = || {
        let Err(CheckFailure::Diagnostics { diagnostics, .. }) = Checked::load(root) else {
            panic!("expected a project diagnostic");
        };
        diagnostics[0].hole.as_ref().unwrap().id.clone()
    };
    let draft = "import api; fn main(text: Str) ~> Int { @{} }";
    project.write("src/main.sp", draft);
    let id = report();
    let edit = Checked::check_fill(root, &id, "api.print(text)").unwrap();
    assert_eq!(fs::read_to_string(edit.file).unwrap(), draft);
    project.write("spore.toml", &format!("{APP}\n# changed"));
    assert!(Checked::check_fill(root, &id, "api.print(text)").is_err());
    let locked = r#"format = 1
[root]
device = { path = "third-party" }
[inputs.device]
[packages]
"#;
    project.write("spore.lock", locked);
    let id = report();
    project.write("spore.lock", &format!("{locked}# changed"));
    assert!(Checked::check_fill(root, &id, "api.print(text)").is_err());
    Checked::check_fill(root, &report(), "api.print(text)").unwrap();
    project.write("src/main.sp", MAIN);
    project.write(
        "third-party/src/api.sp",
        &API.replace("native.write(s)", "@{}"),
    );
    assert!(Checked::check_fill(root, &report(), "native.write(s)").is_err());
}

#[test]
fn one_image_binds_two_outputs_and_keeps_permissions_per_instance() {
    let p = Project::new();
    let program = p.link(bindings()).unwrap();
    // Instantiation and dispatch never reopen the checked package.
    drop(p);
    let mut a = program.instantiate(Output::default()).unwrap();
    let mut b = program.instantiate(Output::default()).unwrap();
    assert!(a.state().buffer.is_empty() && b.state().buffer.is_empty());
    for (instance, input) in [(&mut a, "1"), (&mut b, "2")] {
        assert_eq!(
            instance.start("send", vec![text(input)]).unwrap(),
            Progress::Returned(number(0))
        );
    }
    assert_eq!(
        a.start("send", vec![text("3")]).unwrap(),
        Progress::Returned(number(0))
    );
    assert_eq!(a.state().buffer, "13");
    assert_eq!(b.state().buffer, "2");
    b.state_mut().deny = true;
    assert_eq!(
        b.start("send", vec![text("4")]).unwrap(),
        Progress::Returned(number(13))
    );
    assert_eq!(b.state().buffer, "2");
    assert!(a.start("write", vec![text("x")]).is_err());
    assert!(a.start("send", vec![number(3)]).is_err());
    assert!(a.start("send", vec![]).is_err());
    a.close().unwrap();
    assert!(a.start("send", vec![text("x")]).is_err());
    assert_eq!(a.state().buffer, "13");
}

#[test]
fn an_app_can_be_a_private_record_and_only_public_fields_are_exported() {
    let p = Project::new();
    p.write(
        "third-party/src/api.sp",
        &API.replace(
            "pub open static App = Str ~> Int;",
            "pub type App { pub field on_message: Str ~> Int; pub field ready: () -> Bool; }",
        ),
    );
    p.write(
        "src/main.sp",
        "import api; static main = api.App { on_message: api.print, ready: () => true };",
    );
    p.write(
        "third-party/src/bridge.sp",
        r#"import api;
        type Exports {
            pub field send: Str ~> Int;
            pub field alive: () -> Bool;
            field hidden: () -> Int;
        }
        fn connect(app: api.App) -> Exports {
            Exports { send: app.on_message, alive: app.ready, hidden: () => 7 }
        }"#,
    );
    let mut host = bindings();
    host.export(
        "alive",
        Signature {
            inputs: vec![],
            result: Abi::Bool,
            runtime: false,
        },
    )
    .unwrap();
    let program = p.link(host).unwrap();
    let mut instance = program.instantiate(Output::default()).unwrap();
    assert_eq!(
        instance.start("alive", vec![]).unwrap(),
        Progress::Returned(DataValue::Bool(true))
    );
    assert!(instance.start("hidden", vec![]).is_err());
    assert_eq!(
        instance.start("send", vec![text("ok")]).unwrap(),
        Progress::Returned(number(0))
    );
    assert_eq!(instance.state().buffer, "ok");
}

#[test]
fn the_selected_module_cannot_supply_pure_or_unchecked_implementations() {
    let p = Project::new();
    for (src, reason) in [
        ("pub fn write(s: Str) -> Int;", "platform_host"),
        ("pub fn write(s: Str) ~> Int { 0 }", "platform_host"),
        ("pub fn write[A](s: A) ~> Int;", "platform_host"),
        (
            "pub extern fn write[A: Type](x: A) ~> Bool;",
            "platform_host",
        ),
        (
            "pub extern fn write[A: Type](s: Str) ~> Int;",
            "platform_host",
        ),
        ("pub extern fn@<u> write(s: Str) ~> Int;", "platform_host"),
        ("pub static write: Str ~> Int;", "platform_host"),
        ("fn write(s: Str) ~> Int;", "platform_host"),
        (
            "pub fn write(s: Str) ~> Int; pub fn other(i: List[Int]) ~> Str;",
            "platform_abi",
        ),
        (
            "pub fn write(s: Str) ~> Int; pub fn write(s: Str) ~> Int;",
            "duplicate_name",
        ),
    ] {
        p.write("third-party/src/native.sp", src);
        p.reject(reason);
    }
    p.write("third-party/src/native.sp", HOST);
    p.write("src/native.sp", HOST);
    p.reject("missing_definition");
    p.write("src/native.sp", "pub fn write(s: Str) ~> Int { 123 }");
    p.write(
        "src/main.sp",
        "import native; fn main(s: Str) ~> Int { native.write(s) }",
    );
    let program = p.link(bindings()).unwrap();
    let mut instance = program.instantiate(Output::default()).unwrap();
    assert_eq!(
        instance.start("send", vec![text("x")]).unwrap(),
        Progress::Returned(number(123))
    );
    assert!(instance.state().buffer.is_empty());
}

#[test]
fn reject_private_import_wrong_app_impure_connect_and_malformed_exports() {
    let p = Project::new();
    for (src, reason) in [
        (
            "import native; fn main(s: Str) ~> Int { native.write(s) }",
            "invalid_import",
        ),
        (
            "import bridge; fn main(s: Str) ~> Int { 0 }",
            "invalid_import",
        ),
        (
            "import api; fn main(s: Str) ~> Int { api.native.write(s) }",
            "private_member",
        ),
        ("fn main(n: Int) ~> Int { n }", "platform_entry"),
        (
            "import api; fn main(s: Str) -> Int { api.print(s) }",
            "purity_mismatch",
        ),
        ("fn main(s: Str) ~> Int;", "missing_definition"),
    ] {
        p.write("src/main.sp", src);
        p.reject(reason);
    }
    p.write("src/main.sp", MAIN);
    for (src, reason) in [
        (
            BRIDGE.replace(" -> Exports", " ~> Exports"),
            "platform_contract",
        ),
        (
            BRIDGE.replace("{ Exports {", "{ api.print(\"eager\"); Exports {"),
            "purity_mismatch",
        ),
        (BRIDGE.replace("pub field", "field"), "platform_exports"),
        (
            "import api; fn connect(app: api.App) -> Int { 1 }".into(),
            "platform_exports",
        ),
        (
            "import api; fn connect() -> Int { 1 }".into(),
            "platform_contract",
        ),
    ] {
        p.write("third-party/src/bridge.sp", &src);
        p.reject(reason);
    }
}

#[test]
fn link_does_not_reveal_a_third_modules_abstract_entry_type() {
    let p = Project::new();
    p.write(
        "third-party/src/api.sp",
        &API.replace("pub open static App", "pub static App"),
    );
    p.write(
        "third-party/src/bridge.sp",
        r#"import api;
        type Exports { pub field send: Str ~> Int; }
        fn connect(app: api.App) -> Exports { Exports { send: api.print } }"#,
    );
    p.reject("platform_entry");
}

#[test]
fn link_requires_exact_source_target_and_both_directions_of_the_abi() {
    let p = Project::new();
    let mut missing = Bindings::<Output>::new();
    missing.export("send", message()).unwrap();
    let mut extra = bindings();
    extra.operation("other", message(), write).unwrap();
    let mut wrong = Bindings::new();
    wrong
        .operation("write", Signature::runtime([Abi::Str], Abi::Str), write)
        .unwrap();
    let mut no_export = Bindings::new();
    no_export.operation("write", message(), write).unwrap();
    let mut bad_export = Bindings::new();
    bad_export.operation("write", message(), write).unwrap();
    bad_export
        .export("send", Signature::runtime([], Abi::Int))
        .unwrap();
    for (host, reason) in [
        (missing, "missing host operation"),
        (extra, "unexpected host operation"),
        (wrong, "wrong signature for host operation"),
        (no_export, "missing export"),
        (bad_export, "wrong signature for export"),
    ] {
        let Err(e) = p.link(host) else {
            panic!("{reason}")
        };
        assert!(e.to_string().contains(reason), "{e}");
    }
    assert!(bindings().operation("write", message(), write).is_err());
    assert!(bindings().export("send", message()).is_err());
    for provider in [
        Origin {
            target: "other".into(),
            ..p.origin()
        },
        Origin {
            root: p.0.path().into(),
            ..p.origin()
        },
        Origin {
            module: "fake".into(),
            ..p.origin()
        },
        Origin {
            version: "0".into(),
            ..p.origin()
        },
        Origin {
            package: "app".into(),
            ..p.origin()
        },
    ] {
        assert!(
            Checked::load(p.0.path())
                .unwrap()
                .link(&provider, bindings())
                .is_err()
        );
    }
}

#[test]
fn only_the_final_package_can_grant_libraries_platform_access() {
    let p = Project::new();
    let app = format!("{APP}\nlogger = {{ path = 'lib' }}");
    p.write("spore.toml", &app);
    let lib = "[package]\nname='logger'\nversion='0.1'\ntype='package'";
    p.write("lib/spore.toml", lib);
    p.write(
        "lib/src/log.sp",
        "import api; pub fn log(s: Str) ~> Int { api.print(s) }",
    );
    p.write(
        "src/main.sp",
        "import log; fn main(s: Str) ~> Int { log.log(s) }",
    );
    p.reject("invalid_import");
    p.write(
        "lib/spore.toml",
        &format!(
            "{lib}\n[project]\nplatform='device'\n[dependencies]\ndevice={{path='../third-party'}}"
        ),
    );
    p.reject("not granted");
    p.write(
        "spore.toml",
        &app.replace("[project]", "[project]\nplatform-packages=['logger']"),
    );
    let program = p.link(bindings()).unwrap();
    let mut instance = program.instantiate(Output::default()).unwrap();
    assert_eq!(
        instance.start("send", vec![text("x")]).unwrap(),
        Progress::Returned(number(0))
    );
    assert_eq!(instance.state().buffer, "x");
}

#[test]
fn package_instances_not_identical_source_text_determine_type_identity() {
    let p = Project::new();
    p.write(
        "spore.toml",
        &format!("{APP}\nleft={{path='left'}}\nright={{path='right'}}"),
    );
    p.write(
        "src/main.sp",
        "import send; import receive; fn main(s: Str) ~> Int { receive.read(send.make()) }",
    );
    let package = |name: &str| format!("[package]\nname='{name}'\nversion='1'\ntype='package'");
    let client = |name: &str, dep: &str, dir: &str| {
        p.write(
            &format!("{name}/spore.toml"),
            &format!(
                "{}\n[dependencies]\n{dep}={{path='../{dir}'}}",
                package(name)
            ),
        );
    };
    for dir in ["shared", "copy"] {
        p.write(&format!("{dir}/spore.toml"), &package("shared"));
        p.write(
            &format!("{dir}/src/model.sp"),
            "pub type Token { pub field value: Int; }",
        );
    }
    p.write(
        "left/src/send.sp",
        "import model; pub fn make() -> model.Token { model.Token { value: 7 } }",
    );
    p.write(
        "right/src/receive.sp",
        "import model; pub fn read(x: model.Token) -> Int { x.value }",
    );
    client("left", "shared", "shared");
    client("right", "shared", "shared");
    p.link(bindings()).unwrap();

    client("right", "shared", "copy");
    p.reject("conflicting sources");
    p.write("copy/spore.toml", &package("copy"));
    client("right", "copy", "copy");
    p.reject("type_mismatch");
}

#[test]
fn reject_conflicting_owners_and_invalid_manifest_selections() {
    let p = Project::new();
    p.write("other/spore.toml", &PLATFORM.replace("device", "alternate"));
    p.write("other/src/native.sp", HOST);
    p.write("spore.toml", &format!("{APP}\nalternate={{path='other'}}"));
    p.reject("second platform");
    p.write(
        "spore.toml",
        &APP.replace("[project]", "[project]\nplatform='also'"),
    );
    p.reject("invalid manifest");
    p.write("spore.toml", APP);
    p.write(
        "third-party/spore.toml",
        &PLATFORM.replace("[\"api\"]", "[\"native\"]"),
    );
    p.reject("invalid exposed module");
    p.write(
        "third-party/spore.toml",
        &PLATFORM.replace("device", "another"),
    );
    p.reject("invalid package identity");
}

#[test]
fn application_arguments_use_the_same_view_conversion_as_ordinary_calls() {
    let p = Project::new();
    p.write(
        "src/main.sp",
        r#"import api;
        type Wrapped { pub field value: Int; as super = value; }
        fn main(text: Str) ~> Wrapped { Wrapped { value: api.print(text) } }"#,
    );
    let program = p.link(bindings()).unwrap();
    let mut instance = program.instantiate(Output::default()).unwrap();
    assert_eq!(
        instance.start("send", vec![text("once")]).unwrap(),
        Progress::Returned(number(0))
    );
    assert_eq!(instance.state().buffer, "once");
}

#[test]
fn a_host_that_breaks_its_return_contract_cannot_restart_the_failed_stack() {
    let p = Project::new();
    let mut host = Bindings::<Output>::new();
    host.export("send", message()).unwrap();
    host.operation("write", message(), |out, _, _| {
        out.buffer.push('!');
        Ok(Poll::Ready(DataValue::Bool(true)))
    })
    .unwrap();
    let program = p.link(host).unwrap();
    let mut instance = program.instantiate(Output::default()).unwrap();
    let error = instance.start("send", vec![text("x")]).unwrap_err();
    assert!(error.contains("invalid reply"), "{error}");
    assert!(
        instance
            .start("send", vec![text("y")])
            .unwrap_err()
            .contains("failed")
    );
    assert_eq!(instance.state().buffer, "!");
}

#[test]
fn explicit_extern_fn_is_accepted_only_in_the_selected_host_module() {
    let p = Project::new();
    p.write(
        "third-party/src/native.sp",
        "pub extern fn write(s: Str) ~> Int;",
    );
    let program = p.link(bindings()).unwrap();
    let mut instance = program.instantiate(Output::default()).unwrap();
    assert_eq!(
        instance.start("send", vec![text("ok")]).unwrap(),
        Progress::Returned(number(0))
    );
    assert_eq!(instance.state().buffer, "ok");

    let bad = Project::new();
    bad.write(
        "third-party/src/api.sp",
        &format!("{API}\npub extern fn extra(s: Str) ~> Int;"),
    );
    bad.reject("platform_host");
}
