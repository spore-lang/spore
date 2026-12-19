use serde_json::{Value, json};
use spore_lsp::server::{Server, read_message, run_stdio, write_message};
use std::io::Cursor;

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
