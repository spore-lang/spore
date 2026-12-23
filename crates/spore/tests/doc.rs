use serde_json::{Value, json};
use sporec_parser::{Item, Kind};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::tempdir;

fn doc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spore"))
        .arg("doc")
        .args(args)
        .output()
        .unwrap()
}

fn success(args: &[&str]) -> String {
    let out = doc(args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn rejected(args: &[&str]) -> String {
    let out = doc(args);
    assert_eq!(out.status.code(), Some(2), "{args:?}");
    String::from_utf8(out.stderr).unwrap()
}

fn data(args: &[&str]) -> Value {
    serde_json::from_str(&success(args)).unwrap()
}

#[test]
fn bundled_and_local_indexes_agree_on_public_sources_and_examples() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let index = data(&["-f", "json"]);
    assert_eq!(index["version"], 1);
    assert_eq!(
        index,
        data(&[
            "--stdlib",
            root.join("stdlib").to_str().unwrap(),
            "-f",
            "json"
        ])
    );
    assert_eq!(index["entries"]["builtin.refl"]["kind"], "static");
    assert_eq!(index["entries"]["builtin.Id.refl"]["kind"], "fn");
    assert!(index["entries"].get("os.encode_utf8").is_none());
    for entry in index["entries"].as_object().unwrap().values() {
        let source = fs::read_to_string(root.join(entry["file"].as_str().unwrap())).unwrap();
        let start = entry["start"].as_u64().unwrap() as usize;
        let end = entry["end"].as_u64().unwrap() as usize;
        assert!(source[start..end].contains(entry["signature"].as_str().unwrap()));
        assert_eq!(entry["line"], 1 + source[..start].matches('\n').count());
        assert!(entry.get("tokens").is_none());
    }
    let selected = data(&["Id.induct", "-f", "json"]);
    assert_eq!(selected["entries"].as_object().unwrap().len(), 1);
    let e = &selected["examples"]["builtin-mltt-computation#from_id"];
    assert_eq!(e["type"], "Int");
    assert_eq!(e["value"], "9");
    assert!(
        e["source"]
            .as_str()
            .unwrap()
            .contains(e["snippet"].as_str().unwrap())
    );
    assert!(
        e["snippet"]
            .as_str()
            .unwrap()
            .starts_with("static from_id:")
    );
    assert_eq!(e["verified_by"], json!([]));
    assert_eq!(
        selected["examples"]["id-fixed-endpoint-motive"]["stop"],
        "static/reject"
    );
    assert_eq!(
        rejected(&["Path"]).trim(),
        "spore doc: ambiguous name Path: builtin.Path, os.Path"
    );
    assert!(rejected(&["os.join_byte"]).contains("unknown public name"));
}

#[test]
fn os_examples_run_against_the_shipped_library_without_claiming_spec_evidence() {
    let index = data(&["-f", "json"]);
    let cases = data(&["-f", "examples"]);
    let mut programs = BTreeMap::new();
    for (key, ex) in index["examples"].as_object().unwrap() {
        if ex["file"] != "stdlib/local-examples.toml" {
            continue;
        }
        let mut parts = key.splitn(2, '#');
        let id = parts.next().unwrap();
        assert!(cases.get(id).is_none(), "{id} belongs to the library");
        assert_eq!(ex["verified_by"], json!([]));
        assert_eq!(ex["rules"], json!([]));
        let checked = programs.entry(id).or_insert_with(|| {
            let source = sporec_driver::source_file("example.sp", ex["source"].as_str().unwrap());
            sporec_driver::CheckedFiles::from_sources(vec![source]).unwrap()
        });
        if let Some(binding) = parts.next() {
            assert_eq!(checked.signatures[binding].to_string(), ex["type"], "{key}");
            assert_eq!(checked.run_binding(binding).unwrap(), ex["value"], "{key}");
        }
    }
    for id in ["os-path-bytes", "os-result-branches", "os-open-dir"] {
        assert!(programs.contains_key(id), "missing example: {id}");
    }
}

#[test]
fn local_examples_cannot_claim_spec_cases_or_rules() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let source = dir.path().join("m.sp");
    let local = dir.path().join("local-examples.toml");
    let example = |id, rules| {
        fs::write(
            &source,
            format!("## M\n\n## T\n@doc.example(\"{id}\") pub type T;"),
        )
        .unwrap();
        fs::write(
            &local,
            format!(
                r#"[{id}]
file = "stdlib/local-examples.toml"
stop = "static/accept"
source = "static xs = [1];"
bindings = {{}}
rules = [{rules}]
"#
            ),
        )
        .unwrap();
    };
    let args = ["--stdlib", root, "--check"];
    example("local-list", "");
    success(&args);
    example("local-list", "\"S-list-literals\"");
    assert!(rejected(&args).contains("local-list"));
    example("list-literal-unconstrained", "");
    assert!(rejected(&args).contains("list-literal-unconstrained"));
}

#[test]
fn the_index_covers_the_public_names_of_every_shipped_module() {
    // Local and bundled rendering share an extractor. Compare the final JSON
    // with the compiler's input tree, not another rendering of the same index.
    fn exports(items: &[Item], parent: &str, names: &mut BTreeSet<(String, bool)>) {
        for item in items {
            if item.kind == Kind::Cases {
                exports(&item.members, parent, names);
            } else if item.kind == Kind::Case || item.public.as_deref() == Some("") {
                let name = format!("{parent}.{}", item.name.node);
                let instance = matches!(item.kind, Kind::Field | Kind::Method | Kind::Property);
                exports(&item.members, &name, names);
                names.insert((name, instance));
            }
        }
    }
    let mut expected = BTreeSet::new();
    for module in sporec_stdlib::all() {
        expected.insert((module.logical_name.to_owned(), false));
        let tree = sporec_parser::parse(module.source).unwrap();
        exports(&tree.items, module.logical_name, &mut expected);
    }
    let index = data(&["-f", "json"]);
    for entry in index["entries"].as_object().unwrap().values() {
        let name = entry["name"].as_str().unwrap();
        let instance = matches!(
            entry["kind"].as_str().unwrap(),
            "field" | "method" | "property"
        );
        assert!(
            expected.remove(&(name.to_owned(), instance)),
            "unexpected or duplicate: {name}"
        );
        if name.contains('.') {
            assert!(entry["group_id"].is_string(), "ungrouped: {name}");
        }
    }
    assert!(expected.is_empty(), "missing public names: {expected:?}");
}

#[test]
fn requested_languages_preserve_original_entries_and_do_not_cross_scripts() {
    let key = "builtin.Id.reverse";
    let original = data(&[key, "-f", "json"]);
    let translated = data(&[
        key, "-f", "json", "-l", "zh-TW", "-l", "zh-Hans", "--ui", "en",
    ]);
    let e = &translated["entries"][key];
    assert_eq!(translated["version"], 2);
    assert_eq!(translated["ui"], "en");
    assert_eq!(translated["examples"], original["examples"]);
    assert_eq!(e["docstring"], original["entries"][key]["docstring"]);
    assert_ne!(e["localized"]["text"], e["docstring"]);
    assert_eq!(e["selection"], "next_preference");
    let skipped: Vec<_> = e["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["language"].as_str().unwrap())
        .collect();
    assert_eq!(skipped, ["zh-TW", "zh-Hant-TW", "zh-Hant"]);
    for tag in ["zh", "zh-CN", "ZH-hans"] {
        let item = data(&[key, "-f", "json", "-l", tag]);
        assert_eq!(item["entries"][key]["localized"], e["localized"]);
    }
    let fallback = data(&[key, "-f", "json", "-l", "zh-Hant-CN"]);
    assert_eq!(fallback["entries"][key]["resolved_language"], "en");
    assert!(rejected(&["-l", "../en"]).contains("language tag"));
    let report = data(&["-f", "report", "-l", "en-GB"]);
    assert!(report["en-GB"]["parents"].as_u64().unwrap() > 0);
    assert_eq!(report["en-GB"]["complete"], false);
}

#[test]
fn lookup_groups_and_namespaces_respect_visibility_and_split_declarations() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let path = dir.path().join("m.sp");
    let code = r#"@doc.module("Library")
@doc("Declaration") pub fn f(x: Int) -> Int;
pub fn f(x: Int) -> Int { x }
@doc("Box") pub type T { @doc("Value") pub field n: Int; @doc("Call") pub fn n() -> Int; }
@doc("Hidden") pub(pkg) type Hidden { @doc("Secret") pub field x: Int; }"#;
    fs::write(&path, code).unwrap();
    fs::write(dir.path().join("docs.toml"),"format=1\n[groups.z]\ntitle='Z'\nmembers=['m.T']\n[groups.a]\ntitle='A'\nmembers=['m.f']\n").unwrap();
    let index = data(&["--stdlib", root, "-f", "json"]);
    assert_eq!(index["order"], json!({"m.T":0,"m.f":1}));
    assert_eq!(index["entries"]["field:m.T.n"]["group"], "Z");
    assert_eq!(index["entries"]["m.f"]["docstring"], "Declaration");
    assert_eq!(index["entries"].as_object().unwrap().len(), 5);
    assert!(rejected(&["--stdlib", root, "n"]).contains("ambiguous"));
    assert_eq!(
        data(&["--stdlib", root, "fn:T.n", "-f", "json"])["entries"]["fn:m.T.n"]["docstring"],
        "Call"
    );
    fs::write(&path, code.replace("\npub fn", "\n@doc(\"Again\") pub fn")).unwrap();
    assert!(rejected(&["--stdlib", root]).contains("duplicate docstring"));
}

#[test]
fn review_distinguishes_layout_changes_from_public_contract_changes() {
    let dir = tempdir().unwrap();
    let lib = dir.path().join("lib");
    fs::create_dir(&lib).unwrap();
    let root = lib.to_str().unwrap();
    let path = lib.join("m.sp");
    let code = "## Module\n\n## A\npub type A {\n## X\npub field x: Int = 1;\n}\n## Alias\npub static value = A;\n";
    fs::write(&path, code).unwrap();
    let old = dir.path().join("before.json");
    let baseline = old.to_str().unwrap();
    success(&["--stdlib", root, "-f", "review", "-o", baseline]);
    let compare = || data(&["--stdlib", root, "-f", "review", "--baseline", baseline]);
    fs::write(&path, code.replace("## X", "@doc(\"X\") @since(\"0.1\")")).unwrap();
    assert_eq!(compare()["items"]["field:m.A.x"]["changes"], json!({}));
    fs::write(
        &path,
        code.replace("= 1;", "= 2;")
            .replace("value = A;", "value = Int;"),
    )
    .unwrap();
    let review = compare();
    for id in ["field:m.A.x", "static:m.value"] {
        assert!(review["items"][id]["changes"]["interface"].is_object());
    }
    fs::write(&path, "## Module\n").unwrap();
    assert_eq!(
        compare()["removed"],
        json!(["field:m.A.x", "static:m.value", "type:m.A"])
    );
    assert!(
        rejected(&[
            "--stdlib",
            root,
            "-f",
            "review",
            "--baseline",
            baseline,
            "-o",
            baseline
        ])
        .contains("outside")
    );
    assert!(rejected(&["--stdlib", root, "-o", path.to_str().unwrap()]).contains("outside"));
    assert_eq!(fs::read_to_string(path).unwrap(), "## Module\n");
    fs::write(&old, "{}").unwrap();
    assert!(
        rejected(&["-f", "review", "--baseline", baseline]).contains("invalid review baseline")
    );
}

#[test]
fn strict_report_survives_failure_and_invalid_or_stale_prose_never_publishes() {
    let dir = tempdir().unwrap();
    let lib = dir.path().join("lib");
    let root = lib.to_str().unwrap();
    let locale = lib.join("locales/zh-Hans");
    fs::create_dir_all(&locale).unwrap();
    let path = lib.join("m.sp");
    fs::write(
        lib.join("docs.toml"),
        "format=1\nsource_language='en'\ntranslations=['zh-Hans']",
    )
    .unwrap();
    let code = "## M\n\n## `x` [ref](#x)\n##\n## ```spore\n## static x = 1;\n## ```\n@deprecated(\"Old\") pub type T;";
    fs::write(&path, code).unwrap();
    let review = data(&["--stdlib", root, "-f", "review"]);
    let row = &review["items"]["type:m.T"];
    assert_eq!(row["slots"]["{{code.1}}"], "```spore\nstatic x = 1;\n```");
    let file = locale.join("m.toml");
    let header = "format=1\nlanguage='zh-Hans'\nmodule='m'\n";
    let item = format!(
        "[[entry]]\nkind='type'\nname='m.T'\nbased_on={}\ntext=\"`x` [说明](#x)\\n\\n{{{{code.1}}}}\"\ndeprecated='旧'\n",
        row["based_on"]
    );
    let valid = format!("{header}{item}");
    fs::write(&file, &valid).unwrap();
    let read = || data(&["--stdlib", root, "-f", "json", "-l", "zh-Hans", "m.T"]);
    let selected = read();
    assert_eq!(selected["entries"]["m.T"]["localized"]["deprecated"], "旧");
    assert_eq!(
        selected["entries"]["m.T"]["localized"]["text"],
        "`x` [说明](#x)\n\n```spore\nstatic x = 1;\n```"
    );
    success(&["--stdlib", root, "--check"]);
    let out = dir.path().join("out");
    let output = out.to_str().unwrap();
    fs::write(&out, "unchanged").unwrap();
    rejected(&["--stdlib", root, "--strict", "-o", output]);
    assert_eq!(fs::read_to_string(&out).unwrap(), "unchanged");
    rejected(&["--stdlib", root, "--strict", "-f", "report", "-o", output]);
    let report: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(
        report["zh-Hans"]["counts"],
        json!({"missing":1,"current":1,"invalid":0})
    );
    for bad in [
        valid.replace("`x`", "`y`"),
        valid.replace("#x", "#y"),
        valid.replace("说明", "<script>"),
        valid.replace("说明", "&#x202E;"),
        valid.replace("{{code.1}}", ""),
        valid.replace("deprecated='旧'", "verified_by=['me']"),
        format!("{valid}{item}"),
    ] {
        fs::write(&file, bad).unwrap();
        let result = read();
        assert_eq!(result["entries"]["m.T"]["skipped"][0]["reason"], "invalid");
        assert_eq!(result["entries"]["m.T"]["localized"]["deprecated"], "Old");
        rejected(&["--stdlib", root, "--check"]);
    }
    fs::write(&file, &valid).unwrap();
    fs::write(&path, code.replace("Old", "New")).unwrap();
    assert_eq!(read()["entries"]["m.T"]["skipped"][0]["reason"], "outdated");
    fs::write(&path, code.replace("type T", "type Renamed")).unwrap();
    let report = data(&["--stdlib", root, "-f", "report"]);
    assert_eq!(report["zh-Hans"]["entries"]["type:m.T"], "orphaned");
    assert_eq!(report["zh-Hans"]["coverage"]["declaration"]["total"], 1);
    #[cfg(unix)]
    {
        let external = dir.path().join("other");
        fs::rename(&file, &external).unwrap();
        std::os::unix::fs::symlink(external, file).unwrap();
        assert!(rejected(&["--stdlib", root, "--check"]).contains("unsafe"));
    }
}

#[test]
fn invalid_examples_and_malformed_fences_are_diagnosed_at_source() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let path = dir.path().join("m.sp");
    let source = "@doc.module(\"\"\"\r\n  🌱\r\n  ```spore\r\n  static x = ;\r\n  ```\r\n  \"\"\")";
    fs::write(&path, source).unwrap();
    let message = rejected(&["--stdlib", root, "--check"]);
    assert!(
        message.contains(&format!("byte {}", source.find("static").unwrap())),
        "{message}"
    );
    for key in [
        "integer-signs#nonexistent",
        "integer-signs",
        "unknown",
        "integer-signs#",
    ] {
        fs::write(
            &path,
            format!("## M\n\n## T\n@doc.example(\"{key}\") pub type T;"),
        )
        .unwrap();
        assert!(rejected(&["--stdlib", root]).contains(key));
    }
}

#[test]
fn html_keeps_the_full_library_and_inert_markdown() {
    let dir = tempdir().unwrap();
    let source = "## M\n\n## <img src=x> <script>bad()</script> [x](javascript:alert(1))\npub type T;\n## `T`\npub type U;";
    fs::write(dir.path().join("m.sp"), source).unwrap();
    let page = success(&["--stdlib", dir.path().to_str().unwrap(), "-f", "html", "U"]);
    assert!(page.contains("data-initial=\"m.U\""));
    assert!(page.contains("<article id=\"m.T\""));
    assert!(!page.contains("<script>bad()") && !page.contains("href=\"javascript:"));
    assert!(page.contains("&lt;img"));
    assert!(page.contains("<code><a href=\"#m.T\">T</a></code>"));
}
