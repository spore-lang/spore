use std::process::{Command, Output};

fn invoke(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spore"))
        .current_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/write-cli"
        ))
        .env("SPORE_CACHE", "off")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn extern_write_runs_through_a_spore_provider() {
    let bare = invoke(&["run", "app"]);
    assert!(!bare.status.success());
    assert!(
        String::from_utf8_lossy(&bare.stderr).contains("no compatible provider"),
        "{bare:?}"
    );
    for args in [
        &["run", "app", "--host", "host.toml"][..],
        &["run", "--interpret", "--host", "host.toml", "app"],
    ] {
        let result = invoke(args);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(result.stdout, "Hi, 孢子!\n".as_bytes());
        assert!(result.stderr.is_empty(), "{result:?}");
    }
}

#[test]
fn audit_follows_bindings_without_executing_them() {
    let output = invoke(&["audit", "app", "--host", "host.toml", "--json"]);
    assert!(output.status.success(), "{output:?}");
    let flags_first = invoke(&["audit", "--json", "--host", "host.toml", "app"]);
    assert!(flags_first.status.success(), "{flags_first:?}");
    assert_eq!(flags_first.stdout, output.stdout);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["externs"][0]["name"], "write-cli::native.write");
    assert_eq!(report["externs"][0]["runtime"], true);
    assert_eq!(report["externs"][0]["implicit"], false);
    assert_eq!(report["externs"][0]["provider"], "provider.provide.write");
    assert_eq!(report["host_operations"][0]["name"], "stdout.write_some");
    assert_eq!(report["host_operations"][0]["runtime"], true);
    assert_eq!(report["unresolved"], 0);
    assert_eq!(
        report["required_capabilities"],
        serde_json::json!(["stdout.write"])
    );
    let bare = invoke(&["audit", "app", "--json"]);
    assert!(bare.status.success(), "{bare:?}");
    let bare: serde_json::Value = serde_json::from_slice(&bare.stdout).unwrap();
    assert_eq!(bare["unresolved"], 1);
    assert!(bare["externs"][0]["provider"].is_null());
}

#[test]
fn text_audit_shows_the_binding_and_the_underlying_effect() {
    let out = invoke(&["audit", "app", "--host", "host.toml"]);
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    for expected in [
        "Entry  connect(app)",
        "write-cli::native.write : Str ~> Bool",
        "native.sp:1",
        "bound to provider.provide.write",
        "write-cli::native.write -> provider instance -> stdout.write_some",
        "Required capabilities  stdout.write",
        "Unresolved bindings  0",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(
        !text.contains("Hi, 孢子!") && !text.contains("#provider"),
        "{text}"
    );

    let bare = invoke(&["audit", "app"]);
    assert!(bare.status.success(), "{bare:?}");
    let text = String::from_utf8(bare.stdout).unwrap();
    assert!(text.contains("Unresolved bindings  1"), "{text}");
    assert!(
        !text.contains("bound to") && !text.contains("Host I/O"),
        "{text}"
    );
}

#[test]
fn text_audit_identifies_implicit_operations_bound_by_the_launcher() {
    let out = invoke(&["audit", "../platform"]);
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    for op in ["argv", "stdout_write"] {
        assert!(
            text.contains(&format!("console::native.{op} (implicit extern)")),
            "{text}"
        );
        assert!(
            text.contains(&format!("bound to spore-console-v1.{op}")),
            "{text}"
        );
    }
    assert!(text.contains("Unresolved bindings  0"), "{text}");
    assert!(
        text.contains("Required capabilities  stdout.write"),
        "{text}"
    );
}

#[test]
fn an_incompatible_launcher_keeps_the_unbound_inventory() {
    let root = fixture();
    let manifest = root.path().join("platform/spore.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(manifest, text.replace("write-cli-v1", "spore-console-v1")).unwrap();
    let out = in_project(root.path(), &["audit", "app", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(error["status"], "error");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("host operation"), "{message}");
    let audit = &error["audit"];
    assert_eq!(audit["unresolved"], 1);
    assert_eq!(audit["externs"][0]["name"], "write-cli::native.write");
    assert!(audit["externs"][0]["provider"].is_null());
    assert_eq!(audit["required_capabilities"], serde_json::json!([]));

    let plain = in_project(root.path(), &["audit", "app"]);
    assert_eq!(plain.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&plain.stdout).contains("write-cli::native.write"));
    assert!(String::from_utf8_lossy(&plain.stderr).contains(message));
}

#[test]
fn a_library_without_an_entry_has_unknown_reachability_and_cannot_bind_a_host() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("library.sp");
    std::fs::write(&file, "axiom static premise: (1 ~= 1);").unwrap();
    let path = file.to_str().unwrap();
    let out = invoke(&["audit", path]);
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.lines()
            .any(|line| line.split_whitespace().eq(["Axioms", "1", "unknown"])),
        "{text}"
    );
    assert!(
        text.contains("premise") && !text.contains("runtime false"),
        "{text}"
    );

    let rejected = invoke(&["audit", path, "--host", "host.toml"]);
    assert!(!rejected.status.success(), "{rejected:?}");
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("--host requires a platform project"),
        "{rejected:?}"
    );
}

#[test]
fn audit_includes_unused_and_erased_assumptions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("proof.sp");
    std::fs::write(
        &file,
        r#"
        axiom static assumed: (1 ~= 1);
        axiom static unused: (1 ~= 1);
        fn known(x: Int, erased h: 1 ~= 1) -> Int { x }
        static answer = known(42, assumed);
    "#,
    )
    .unwrap();
    let out = invoke(&["audit", file.to_str().unwrap(), "--json"]);
    assert!(out.status.success(), "{out:?}");
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let axioms = r["axioms"].as_array().unwrap();
    assert_eq!(axioms.len(), 2);
    assert_eq!(axioms[0]["logical"], true);
    assert_eq!(axioms[0]["runtime"], false);
    assert_eq!(axioms[1]["logical"], false);

    std::fs::write(
        &file,
        r#"
        axiom static premise: (1 ~= 1);
        fn known(x: Int, erased proof: 1 ~= 1) -> Int { x }
        type Item {
            pub field n: Int;
            pub erased field checked: known(1, premise) ~= 1;
        }
        fn main() -> Int { Item { n: 1, checked: refl(1) }.n }
    "#,
    )
    .unwrap();
    let out = invoke(&["audit", file.to_str().unwrap(), "--json"]);
    assert!(out.status.success(), "{out:?}");
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["axioms"][0]["logical"], true, "{r}");
    assert_eq!(r["axioms"][0]["runtime"], false);
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for file in [
        "app/spore.toml",
        "app/src/main.sp",
        "platform/spore.toml",
        "platform/src/bridge.sp",
        "platform/src/native.sp",
        "platform/src/cli.sp",
        "host.toml",
        "provider.sp",
    ] {
        let dest = root.path().join(file);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/write-cli")
                .join(file),
            dest,
        )
        .unwrap();
    }
    root
}

fn in_project(root: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spore"))
        .current_dir(root)
        .env("SPORE_CACHE", "check,native")
        .env("SPORE_CACHE_DIR", root.join("cache"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_application_cannot_select_or_import_its_own_provider() {
    let root = fixture();
    let d = root.path();
    let profile = std::fs::read_to_string(d.join("host.toml")).unwrap();
    let check = ["check", "app", "--host", "host.toml"];
    assert!(in_project(d, &check).status.success());
    let denied = in_project(
        d,
        &["run", "app", "--host", "host.toml", "--allow-argv-read"],
    );
    assert!(
        !denied.status.success() && denied.stdout.is_empty(),
        "{denied:?}"
    );
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("basic-cli permissions"),
        "{denied:?}"
    );
    for (old, new) in [
        ("write-cli-v1", "other"),
        ("\"platform\"", "\"app\""),
        ("stdout.write_some", "file.open"),
        ("provide\"", "provide; import sink;\""),
    ] {
        std::fs::write(d.join("host.toml"), profile.replace(old, new)).unwrap();
        let out = in_project(d, &check);
        assert!(!out.status.success(), "{new}: {out:?}");
    }
    std::fs::write(d.join("host.toml"), profile).unwrap();
    let provider = std::fs::read_to_string(d.join("provider.sp")).unwrap();
    for module in ["sink", "native", "cli"] {
        std::fs::write(
            d.join("provider.sp"),
            format!("import {module};\n{provider}"),
        )
        .unwrap();
        let result = in_project(d, &check);
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("invalid_import"),
            "{result:?}"
        );
    }
    std::fs::write(d.join("provider.sp"), provider).unwrap();
    std::fs::write(
        d.join("app/src/main.sp"),
        "import ports; fn main() ~> Int { 0 }",
    )
    .unwrap();
    assert!(!in_project(d, &check).status.success());
}

#[test]
fn provider_code_and_contract_participate_in_cached_builds() {
    let root = fixture();
    let d = root.path();
    let run = ["run", "app", "--host", "host.toml"];
    let check = ["check", "app", "--host", "host.toml"];
    let provider = std::fs::read_to_string(d.join("provider.sp")).unwrap();
    let first = in_project(d, &run);
    assert_eq!(first.stdout, "Hi, 孢子!\n".as_bytes(), "{first:?}");
    std::fs::write(
        d.join("provider.sp"),
        provider.replace("write(out, text)", "false"),
    )
    .unwrap();
    let second = in_project(d, &run);
    assert_eq!(second.status.code(), Some(1), "{second:?}");
    assert!(second.stdout.is_empty());
    let audit = in_project(d, &["audit", "app", "--host", "host.toml", "--json"]);
    let audit: serde_json::Value = serde_json::from_slice(&audit.stdout).unwrap();
    assert_eq!(audit["externs"][0]["runtime"], true);
    assert_eq!(audit["host_operations"][0]["runtime"], false);
    assert_eq!(audit["required_capabilities"], serde_json::json!([]));
    for (before, after, error) in [
        ("write(out, text)", "42", "type_mismatch"),
        (
            "out: Output) -> ports.Provider",
            "out: Output) ~> ports.Provider",
            "purity",
        ),
    ] {
        std::fs::write(d.join("provider.sp"), provider.replace(before, after)).unwrap();
        let output = in_project(d, &check);
        assert!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(error),
            "{output:?}"
        );
    }
    std::fs::write(d.join("provider.sp"), provider).unwrap();
    std::fs::write(
        d.join("platform/src/native.sp"),
        "pub extern fn write(text: Str) ~> Bool; pub extern fn unused() ~> Int;",
    )
    .unwrap();
    let missing = in_project(d, &check);
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("missing_field"),
        "{missing:?}"
    );
}

#[test]
fn unselected_extern_and_legacy_implicit_operations() {
    let root = fixture();
    let d = root.path();
    let native = "platform/src/native.sp";
    let standalone = in_project(d, &["check", native]);
    assert!(!standalone.status.success());
    assert!(String::from_utf8_lossy(&standalone.stderr).contains("platform_host"));
    std::fs::write(
        d.join(native),
        "pub fn write(text: Str) ~> Bool; pub fn unused() ~> Int;",
    )
    .unwrap();
    let out = in_project(d, &["audit", "app", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let ops = report["externs"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[0]["implicit"], true);
    assert_eq!(ops[0]["runtime"], false);
    assert_eq!(ops[1]["runtime"], true);
    assert_eq!(report["unresolved"], 2);
}

#[test]
fn derives_each_field_and_builds_a_self_contained_binary() {
    let root = fixture();
    let d = root.path();
    std::fs::write(
        d.join("platform/src/native.sp"),
        r#"
        pub extern fn write(text: Str) ~> Bool;
        pub extern fn binding() ~> Int;
        pub extern fn check_pair(x: Int, y: Bool) ~> Bool;
    "#,
    )
    .unwrap();
    std::fs::write(
        d.join("platform/src/cli.sp"),
        r#"
        import native;
        pub fn write(text: Str) ~> Bool {
            let ok = native.write(text);
            native.check_pair(native.binding(), ok)
        }
    "#,
    )
    .unwrap();
    let provider = d.join("provider.sp");
    let src = std::fs::read_to_string(&provider).unwrap().replace(
        "ports.Provider { write:",
        "ports.Provider { binding: () => 42, check_pair: (x, ok) => if x == 42 { ok } else { false }, write:"
    );
    std::fs::write(&provider, src).unwrap();
    let bin = d.join(format!("hello{}", std::env::consts::EXE_SUFFIX));
    let built = in_project(
        d,
        &[
            "build",
            "app",
            "--host",
            "host.toml",
            "--output",
            bin.to_str().unwrap(),
        ],
    );
    assert!(built.status.success(), "{built:?}");
    std::fs::remove_file(provider).unwrap();
    std::fs::remove_file(d.join("host.toml")).unwrap();
    let out = Command::new(&bin).current_dir(d).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, "Hi, 孢子!\n".as_bytes());
}
