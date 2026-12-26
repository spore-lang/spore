use serde_json::{Value, json};
use spore_lsp::server::{Server, read_message, run_stdio, write_message};
use std::io::Cursor;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn initialize_diagnostics_hover_symbols_definition_completion_and_formatting() {
    let mut server = Server::new();

    // 1. Handshake
    let init = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    }));
    assert_eq!(init.len(), 1);
    assert_eq!(init[0]["result"]["capabilities"]["hoverProvider"], true);
    assert_eq!(
        init[0]["result"]["capabilities"]["documentFormattingProvider"],
        true
    );

    // 2. didOpen with type error -> publishes diagnostic with code
    let uri = "file:///workspace/demo.sp";
    let bad_src = "fn broken(x: Int) -> Bool { x }\n";
    let diags = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "languageId": "spore",
                "version": 1,
                "text": bad_src
            }
        }
    }));
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0]["method"], "textDocument/publishDiagnostics");
    let list = diags[0]["params"]["diagnostics"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["code"], "type_mismatch");

    // 3. didChange to valid source (with doc comment and slight spacing issue for formatting test)
    let good_src = concat!(
        "import task;\n",
        "\n",
        "type Counter {\n",
        "    pub field value: Int;\n",
        "}\n",
        "\n",
        "## Doubles an integer.\n",
        "fn  double(n:Int)->Int{n+n}\n",
        "static answer = double(21);\n",
    );
    let clean = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": { "uri": uri, "version": 2 },
            "contentChanges": [{ "text": good_src }]
        }
    }));
    assert_eq!(
        clean[0]["params"]["diagnostics"].as_array().unwrap().len(),
        0
    );

    // 4. documentSymbol
    let syms = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "textDocument/documentSymbol",
        "params": { "textDocument": { "uri": uri } }
    }));
    let names: Vec<&str> = syms[0]["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert!(names.contains(&"Counter"));
    assert!(names.contains(&"double"));
    assert!(names.contains(&"answer"));

    // 5. hover on `double` at call site on line 8 (`static answer = double(21);`)
    let hover = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": 8, "character": 18 }
        }
    }));
    let hover_md = hover[0]["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover_md.contains("Int -> Int"), "got hover: {hover_md}");
    assert!(
        hover_md.contains("Doubles an integer."),
        "got hover: {hover_md}"
    );

    // 6. definition of `double` from line 8 -> jumps to line 7
    let def = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": 8, "character": 18 }
        }
    }));
    assert_eq!(def[0]["result"]["uri"], uri);
    assert_eq!(def[0]["result"]["range"]["start"]["line"], 7);

    // 7. formatting returns canonical full-document TextEdit
    let fmt = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "textDocument/formatting",
        "params": { "textDocument": { "uri": uri } }
    }));
    let edits = fmt[0]["result"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    let new_text = edits[0]["newText"].as_str().unwrap();
    assert!(new_text.contains("fn double(n: Int) -> Int { n + n }"));

    // 8. completion: dot-member completion on `task.`
    let comp_uri = "file:///workspace/comp.sp";
    let comp_src = "import task;\nstatic x = task.\n";
    let _ = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": { "uri": comp_uri, "languageId": "spore", "version": 1, "text": comp_src }
        }
    }));
    let comp = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "id": 6,
        "method": "textDocument/completion",
        "params": {
            "textDocument": { "uri": comp_uri },
            "position": { "line": 1, "character": 16 }
        }
    }));
    let labels: Vec<&str> = comp[0]["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(labels.contains(&"Task"), "labels: {labels:?}");
    assert!(labels.contains(&"Cleanup"), "labels: {labels:?}");
    assert!(labels.contains(&"run"), "labels: {labels:?}");

    // 9. didClose clears diagnostics
    let closed = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didClose",
        "params": { "textDocument": { "uri": uri } }
    }));
    assert_eq!(
        closed[0]["params"]["diagnostics"].as_array().unwrap().len(),
        0
    );
}

#[test]
fn branch_hover_and_keyword_completion_use_the_group_syntax() {
    let mut server = Server::new();
    let uri = "file:///workspace/groups.sp";
    server.handle_message(&json!({
        "jsonrpc": "2.0", "method": "textDocument/didOpen",
        "params": {"textDocument": {"uri": uri, "text": "type T { cases { A; } }\nfn prefix() { 0 }\n"}}
    }));
    let response = server.handle_message(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "textDocument/completion",
        "params": {"textDocument": {"uri": uri}, "position": {"line": 1, "character": 0}}
    }));
    let items = response[0]["result"].as_array().unwrap();
    let keyword = |word: &str| {
        items
            .iter()
            .any(|item| item["label"] == word && item["kind"] == 14)
    };
    assert!(keyword("cases") && keyword("as") && keyword("super"));
    assert!(!keyword("case") && !keyword("prefix"));
    assert!(
        items
            .iter()
            .any(|item| item["label"] == "prefix" && item["kind"] == 3)
    );

    let hover = server.handle_message(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
        "params": {"textDocument": {"uri": uri}, "position": {"line": 0, "character": 17}}
    }));
    assert_eq!(
        hover[0]["result"]["contents"],
        json!({"kind": "markdown", "value": "```spore\ngroups.T.A\n```"})
    );
}

#[test]
fn discovers_transitive_unsaved_imports_before_checking_the_entry() {
    let mut server = Server::new();
    let mut open = |name: &str, text: &str| {
        let messages = server.handle_message(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": format!("file:///workspace/{name}.sp"), "text": text}}
        }));
        messages[0]["params"]["diagnostics"].clone()
    };
    assert_eq!(open("leaf", "pub static n = 1;"), json!([]));
    assert_eq!(
        open("middle", "import leaf; pub static n = leaf.n;"),
        json!([])
    );
    let diagnostics = open("main", "import middle; static main: Bool = middle.n;");
    assert_eq!(diagnostics[0]["code"], "type_mismatch");
}

#[test]
fn unicode_queries_and_edits_use_utf16_positions() {
    let mut server = Server::new();
    let uri = "file:///workspace/unicode.sp";
    let prefix = "static  a=\"😀\"; static ";
    let text = format!("{prefix}颜色 = 42;");
    server.handle_message(&json!({
        "jsonrpc":"2.0", "method":"textDocument/didOpen",
        "params":{"textDocument":{"uri": uri, "text": text}}
    }));
    let start = prefix.encode_utf16().count();
    let mut request = |method: &str| {
        server.handle_message(&json!({
            "jsonrpc":"2.0", "id":1, "method":format!("textDocument/{method}"),
            "params":{"textDocument":{"uri":uri}, "position":{"line":0,"character":start}}
        }))[0]["result"]
            .clone()
    };
    let range = json!({"start":{"line":0,"character":start},"end":{"line":0,"character":start+2}});
    assert_eq!(request("hover")["range"], range);
    assert_eq!(request("definition")["range"], range);
    assert_eq!(request("documentSymbol")[1]["selectionRange"], range);
    assert_eq!(
        request("formatting")[0]["range"]["end"]["character"],
        text.encode_utf16().count()
    );
}

#[test]
fn hole_hover_and_versioned_action_follow_the_open_utf16_document() {
    let mut server = Server::new();
    let uri = "file:///workspace/hole.sp";
    let prefix = "static label = \"🪴\"; fn keep(n: Int) -> Int { ";
    let start = prefix.encode_utf16().count();
    let position = json!({"line":0,"character":start+1});
    let range = json!({"start":{"line":0,"character":start},"end":{"line":0,"character":start+3}});
    let open = server.handle_message(&json!({
        "jsonrpc":"2.0", "method":"textDocument/didOpen", "params":{"textDocument":{
            "uri":uri,"version":7,"text":format!("{prefix}@{{}} }}")
        }}
    }));
    let diagnostic = &open[0]["params"]["diagnostics"][0];
    assert_eq!(diagnostic["range"], range);
    assert_eq!(diagnostic["data"]["byte_start"], prefix.len());
    assert_eq!(diagnostic["data"]["expected_type"], "Int");
    let hover = server.handle_message(&json!({
        "jsonrpc":"2.0", "id":1, "method":"textDocument/hover",
        "params":{"textDocument":{"uri":uri},"position":position}
    }));
    assert_eq!(hover[0]["result"]["range"], range);
    assert_eq!(hover[0]["result"]["contents"]["kind"], "plaintext");
    let request = json!({"jsonrpc":"2.0","id":2,"method":"textDocument/codeAction","params":{
        "textDocument":{"uri":uri},"range":{"start":position,"end":position},"context":{"diagnostics":[diagnostic]}
    }});
    let actions = server.handle_message(&request);
    let action = &actions[0]["result"][0];
    assert_eq!(action["data"], diagnostic["data"]);
    assert_eq!(
        action["edit"]["documentChanges"],
        json!([{
            "textDocument":{"uri":uri,"version":7},"edits":[{"range":range,"newText":"(n)"}]
        }])
    );
    let mut outside = request.clone();
    outside["params"]["range"] =
        json!({"start":{"line":0,"character":0},"end":{"line":0,"character":start}});
    assert_eq!(server.handle_message(&outside)[0]["result"], json!([]));
    let mut current = request.clone();
    current["params"]["context"]["diagnostics"] = json!([]);
    for (version, text) in [
        (8, format!("{prefix}@{{}} }} # changed")),
        (
            9,
            format!("{prefix}@{{}} }} fn law(n:Int) -> (keep(n) ~= n + 1) {{ refl(n + 1) }}"),
        ),
        (10, format!("{prefix}n }}")),
    ] {
        server.handle_message(
            &json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
                "textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]
            }}),
        );
        assert_eq!(server.handle_message(&request)[0]["result"], json!([]));
        let result = &server.handle_message(&current)[0]["result"];
        if version == 8 {
            assert_eq!(
                result[0]["edit"]["documentChanges"][0]["textDocument"]["version"],
                version
            );
        } else {
            assert_eq!(*result, json!([]));
        }
    }
}

#[test]
fn explicit_equality_fills_require_unambiguous_local_uniqueness() {
    for (op, unique, call) in [
        ("~=", "Id.is_set", "Id.by_uniqueness"),
        ("~~", "is_set", "Path.by_uniqueness"),
    ] {
        for (params, offer) in [
            (format!("u:{unique}(Int),"), true),
            (String::new(), false),
            (format!("u:{unique}(Int), v:{unique}(Int),"), false),
            (format!("u:{unique}(Bool),"), false),
        ] {
            let mut server = Server::new();
            let uri = "file:///workspace/equality.sp";
            let prefix = format!("fn merge({params} p:1 {op} 1, q:1 {op} 1) -> (p {op} q) {{ ");
            let cursor = json!({"line":0,"character":prefix.len()});
            let opened = server.handle_message(&json!({"method":"textDocument/didOpen","params":{
                "textDocument":{"uri":uri,"version":1,"text":format!("{prefix}@{{}} }}")}
            }}));
            assert_eq!(
                opened[0]["params"]["diagnostics"][0]["code"], "unsolved_hole",
                "{opened:?}"
            );
            let response = server.handle_message(&json!({"id":1,"method":"textDocument/codeAction","params":{
                "textDocument":{"uri":uri},"range":{"start":cursor,"end":cursor},"context":{"diagnostics":[]}
            }}));
            let actions = response[0]["result"].as_array().unwrap();
            if offer {
                assert_eq!(actions.len(), 1, "{prefix}: {opened:?}");
                assert_eq!(
                    actions[0]["edit"]["documentChanges"][0]["edits"][0]["newText"],
                    format!("({call}(u, p, q))")
                );
            } else {
                assert!(actions.is_empty(), "{prefix}: {actions:?}");
            }
        }
    }
}

#[test]
fn a_changed_unsaved_import_invalidates_the_fill() {
    let mut server = Server::new();
    let api = "file:///workspace/api.sp";
    let uri = "file:///workspace/main.sp";
    let prefix = "import api; fn f(n: Int) -> Int { ";
    for (url, text) in [
        (api, "pub static x = 1;".to_owned()),
        (uri, format!("{prefix}@{{}} }}")),
    ] {
        server.handle_message(&json!({"method":"textDocument/didOpen","params":{
            "textDocument":{"uri":url,"version":1,"text":text}
        }}));
    }
    let cursor = json!({"line":0,"character":prefix.len()});
    let request = json!({"id":1,"method":"textDocument/codeAction","params":{
        "textDocument":{"uri":uri},"range":{"start":cursor,"end":cursor},"context":{"diagnostics":[]}
    }});
    assert_eq!(
        server.handle_message(&request)[0]["result"][0]["kind"],
        "quickfix"
    );
    server.handle_message(&json!({"method":"textDocument/didChange","params":{
        "textDocument":{"uri":api,"version":2},"contentChanges":[{"text":"pub static x = 2;"}]
    }}));
    assert_eq!(server.handle_message(&request)[0]["result"], json!([]));
}

#[test]
fn stdio_framing_handles_initialize_shutdown_exit() {
    let mut input = Vec::new();
    for msg in [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ] {
        write_message(&mut input, &msg).unwrap();
    }

    let mut reader = Cursor::new(input);
    let mut output = Vec::new();
    let code = run_stdio(&mut reader, &mut output).unwrap();
    assert_eq!(code, std::process::ExitCode::SUCCESS);

    let mut out_reader = Cursor::new(output);
    let first: Value = read_message(&mut out_reader).unwrap().unwrap();
    assert_eq!(first["id"], 1);
    assert_eq!(first["result"]["serverInfo"]["name"], "spore-lsp");

    let second: Value = read_message(&mut out_reader).unwrap().unwrap();
    assert_eq!(second["id"], 2);
    assert!(second["result"].is_null());
    assert!(read_message(&mut out_reader).unwrap().is_none());
}

#[test]
fn resolves_open_sibling_imports_and_stdlib_hover_docs() {
    let mut server = Server::new();

    let helper_uri = "file:///virtual/helper.sp";
    let main_uri = "file:///virtual/main.sp";

    let helper_diags = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": helper_uri,
                "languageId": "spore",
                "version": 1,
                "text": "pub fn inc(n: Int) -> Int { n + 1 }\n"
            }
        }
    }));
    assert_eq!(
        helper_diags[0]["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let main_src = concat!(
        "import helper;\n",
        "import task;\n",
        "static v: Int = helper.inc(40);\n",
        "static t = task.Task.done[Int, _ => Int, Int](v);\n",
    );
    let main_diags = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": main_uri,
                "languageId": "spore",
                "version": 1,
                "text": main_src
            }
        }
    }));
    assert_eq!(
        main_diags[0]["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // Hover on `Int` on line 2 (`static v: Int = ...`) shows verbatim stdlib docs.
    let hover = server.handle_message(&json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": main_uri },
            "position": { "line": 2, "character": 11 }
        }
    }));
    let hover_md = hover[0]["result"]["contents"]["value"].as_str().unwrap();
    assert!(
        hover_md.contains("Mathematical integers"),
        "expected stdlib doc in hover: {hover_md}"
    );
}

fn run_lsp_cli_with_open_stdin(args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spore-lsp"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn spore-lsp");
    // Keep stdin open until exit so a regression that enters the stdio loop
    // blocks instead of seeing EOF and exiting silently.
    let _stdin = child.stdin.take().expect("piped stdin");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().expect("poll spore-lsp").is_some() {
            return child.wait_with_output().expect("collect spore-lsp output");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("spore-lsp {args:?} blocked on open stdin instead of exiting");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cli_help_version_and_unknown_flags_exit_without_reading_stdin() {
    for flag in ["-h", "--help"] {
        let out = run_lsp_cli_with_open_stdin(&[flag]);
        assert_eq!(out.status.code(), Some(0), "flag {flag}: {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains("Usage: spore-lsp [OPTIONS]"), "{stdout}");
        assert!(stdout.contains("--stdio"), "{stdout}");
        assert!(stdout.contains("--help"), "{stdout}");
        assert!(stdout.contains("--version"), "{stdout}");
        assert!(
            out.stderr.is_empty(),
            "{:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    for flag in ["-V", "--version"] {
        let out = run_lsp_cli_with_open_stdin(&[flag]);
        assert_eq!(out.status.code(), Some(0), "flag {flag}: {out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(
            stdout.trim(),
            format!("spore-lsp {}", env!("CARGO_PKG_VERSION"))
        );
        assert!(
            out.stderr.is_empty(),
            "{:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    for args in [
        &["--bogus"][..],
        &["--stdio", "--bogus"][..],
        &["unexpected.sp"][..],
    ] {
        let out = run_lsp_cli_with_open_stdin(args);
        assert_eq!(out.status.code(), Some(2), "args {args:?}: {out:?}");
        assert!(
            out.stdout.is_empty(),
            "{:?}",
            String::from_utf8_lossy(&out.stdout)
        );
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains("spore-lsp:"), "{stderr}");
        assert!(stderr.contains("--help"), "{stderr}");
    }
}

#[test]
fn cli_stdio_flag_speaks_lsp_over_stdio() {
    let mut input = Vec::new();
    for msg in [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null }),
        json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    ] {
        write_message(&mut input, &msg).unwrap();
    }

    let mut child = Command::new(env!("CARGO_BIN_EXE_spore-lsp"))
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn spore-lsp --stdio");
    {
        use std::io::Write as _;
        child
            .stdin
            .as_mut()
            .expect("piped stdin")
            .write_all(&input)
            .expect("write LSP frames");
    }
    let out = child
        .wait_with_output()
        .expect("wait for spore-lsp --stdio");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        out.stderr.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );

    let mut out_reader = Cursor::new(out.stdout);
    let init: Value = read_message(&mut out_reader).unwrap().unwrap();
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["serverInfo"]["name"], "spore-lsp");
    assert_eq!(
        init["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
}
