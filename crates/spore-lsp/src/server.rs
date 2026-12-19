use serde_json::{Value, json};
use sporec_diagnostics::{LspPosition, LspRange, Position, SourceFile, lsp_diagnostics_for_source};
use sporec_driver::{CheckFailure, CheckedFiles, source_file};
use sporec_parser::{Item, Kind, Module, Span};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const KEYWORDS: &[&str] = &[
    "axiom",
    "await",
    "case",
    "cases",
    "decreases",
    "else",
    "erased",
    "field",
    "fn",
    "if",
    "import",
    "infix",
    "infixl",
    "infixr",
    "let",
    "match",
    "method",
    "module",
    "overload",
    "prefix",
    "primitive",
    "property",
    "pub",
    "static",
    "task",
    "type",
    "when",
    "where",
];

#[derive(Debug, Clone)]
struct DeclEntry {
    name: String,
    qualified: String,
    kind: Kind,
    span: Span,
    doc: Option<String>,
}

#[derive(Debug, Clone)]
struct DocumentState {
    uri: String,
    file_name: String,
    text: String,
    module: Option<Module>,
    decls: Vec<DeclEntry>,
    signatures: BTreeMap<String, String>,
}

#[derive(Debug, Default)]
pub struct Server {
    documents: BTreeMap<String, DocumentState>,
    stdlib_index: BTreeMap<String, Vec<DeclEntry>>,
    shutdown_requested: bool,
    exited: bool,
    exit_code: u8,
}

impl Server {
    pub fn new() -> Self {
        let mut server = Self::default();
        for module in sporec_stdlib::all() {
            if let Ok(parsed) = sporec_parser::parse(module.source) {
                let mut decls = Vec::new();
                collect_decls(
                    module.source,
                    module.logical_name,
                    &parsed.items,
                    &mut decls,
                );
                server
                    .stdlib_index
                    .insert(module.logical_name.to_owned(), decls);
            }
        }
        server
    }

    pub fn exited(&self) -> bool {
        self.exited
    }

    pub fn exit_code(&self) -> ExitCode {
        ExitCode::from(self.exit_code)
    }

    /// Process one parsed JSON-RPC 2.0 message and return zero or more outgoing
    /// JSON-RPC responses/notifications.
    pub fn handle_message(&mut self, msg: &Value) -> Vec<Value> {
        let method = msg.get("method").and_then(Value::as_str);
        let id = msg.get("id").cloned();
        let params = msg.get("params").unwrap_or(&Value::Null);

        match method {
            Some("initialize") => {
                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1,
                        "documentSymbolProvider": true,
                        "hoverProvider": true,
                        "definitionProvider": true,
                        "completionProvider": {
                            "triggerCharacters": ["."]
                        },
                        "documentFormattingProvider": true
                    },
                    "serverInfo": {
                        "name": "spore-lsp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                });
                vec![response_ok(id, result)]
            }
            Some("initialized") => Vec::new(),
            Some("shutdown") => {
                self.shutdown_requested = true;
                vec![response_ok(id, Value::Null)]
            }
            Some("exit") => {
                self.exited = true;
                self.exit_code = if self.shutdown_requested { 0 } else { 1 };
                Vec::new()
            }
            Some("textDocument/didOpen") => {
                if let Some(td) = params.get("textDocument")
                    && let (Some(uri), Some(text)) = (
                        td.get("uri").and_then(Value::as_str),
                        td.get("text").and_then(Value::as_str),
                    )
                {
                    return self.update_document(uri.to_owned(), text.to_owned());
                }
                Vec::new()
            }
            Some("textDocument/didChange") => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str)
                    && let Some(text) = params
                        .get("contentChanges")
                        .and_then(Value::as_array)
                        .and_then(|changes| changes.last())
                        .and_then(|change| change.get("text"))
                        .and_then(Value::as_str)
                {
                    return self.update_document(uri.to_owned(), text.to_owned());
                }
                Vec::new()
            }
            Some("textDocument/didSave") => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str)
                    && let Some(text) = params
                        .get("text")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                        .or_else(|| self.documents.get(uri).map(|d| d.text.clone()))
                {
                    return self.update_document(uri.to_owned(), text);
                }
                Vec::new()
            }
            Some("textDocument/didClose") => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) {
                    self.documents.remove(uri);
                    return vec![publish_diagnostics(uri, Vec::new())];
                }
                Vec::new()
            }
            Some("textDocument/documentSymbol") => {
                let result = self.document_symbols(params);
                vec![response_ok(id, result)]
            }
            Some("textDocument/hover") => {
                let result = self.hover(params);
                vec![response_ok(id, result)]
            }
            Some("textDocument/definition") => {
                let result = self.definition(params);
                vec![response_ok(id, result)]
            }
            Some("textDocument/completion") => {
                let result = self.completion(params);
                vec![response_ok(id, result)]
            }
            Some("textDocument/formatting") => {
                let result = self.formatting(params);
                vec![response_ok(id, result)]
            }
            Some(_) if id.is_some() => {
                vec![response_error(id, -32601, "method not found")]
            }
            _ => Vec::new(),
        }
    }

    fn update_document(&mut self, uri: String, text: String) -> Vec<Value> {
        let file_name = uri_to_display_path(&uri);
        let sf = source_file(file_name.clone(), text.clone());

        let (module, decls) = match sporec_parser::parse(&text) {
            Ok(parsed) => {
                let mut decls = Vec::new();
                let stem = module_stem(&file_name);
                collect_decls(&text, &stem, &parsed.items, &mut decls);
                (Some(parsed), decls)
            }
            Err(_) => (None, Vec::new()),
        };

        let mut sources = vec![sf.clone()];
        if let Some(parsed) = &module {
            self.append_imported_siblings(&uri, &file_name, parsed, &mut sources);
        }

        let (signatures, diagnostics) = match CheckedFiles::from_sources(sources) {
            Ok(checked) => {
                let sigs = checked
                    .signatures
                    .into_iter()
                    .map(|(k, v)| (k, v.to_string()))
                    .collect();
                let matching: Vec<_> = checked
                    .warnings
                    .into_iter()
                    .filter(|d| diagnostic_matches_file(d, &file_name))
                    .collect();
                (sigs, lsp_diagnostics_for_source(&sf, &matching, &uri))
            }
            Err(CheckFailure::Diagnostics { diagnostics, .. }) => {
                let matching: Vec<_> = diagnostics
                    .into_iter()
                    .filter(|d| diagnostic_matches_file(d, &file_name))
                    .collect();
                (
                    BTreeMap::new(),
                    lsp_diagnostics_for_source(&sf, &matching, &uri),
                )
            }
            Err(CheckFailure::Message(message)) => {
                let diag = sporec_diagnostics::Diagnostic::new(
                    "driver_error",
                    sporec_diagnostics::Severity::Error,
                    message,
                );
                (
                    BTreeMap::new(),
                    lsp_diagnostics_for_source(&sf, &[diag], &uri),
                )
            }
        };

        self.documents.insert(
            uri.clone(),
            DocumentState {
                uri: uri.clone(),
                file_name,
                text,
                module,
                decls,
                signatures,
            },
        );

        vec![publish_diagnostics(&uri, diagnostics)]
    }

    fn append_imported_siblings(
        &self,
        uri: &str,
        file_name: &str,
        module: &Module,
        sources: &mut Vec<SourceFile>,
    ) {
        let Some(dir) = Path::new(file_name).parent() else {
            return;
        };
        let mut seen = BTreeSet::new();
        seen.insert(module_stem(file_name));

        let mut imports = BTreeSet::new();
        collect_imports(&module.items, &mut imports);

        for name in imports {
            if matches!(name.as_str(), "builtin" | "os" | "task") || !seen.insert(name.clone()) {
                continue;
            }
            let sibling_path = dir.join(format!("{name}.sp"));
            let sibling_str = sibling_path.to_string_lossy().into_owned();
            if let Some(open_doc) = self
                .documents
                .values()
                .find(|doc| doc.uri != uri && doc.file_name == sibling_str)
            {
                sources.push(source_file(sibling_str, open_doc.text.clone()));
            } else if let Ok(contents) = std::fs::read_to_string(&sibling_path) {
                sources.push(source_file(sibling_str, contents));
            }
        }
    }

    fn document_symbols(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return json!([]);
        };
        let Some(doc) = self.documents.get(uri) else {
            return json!([]);
        };
        let Some(module) = &doc.module else {
            return json!([]);
        };
        let sf = source_file(doc.file_name.clone(), doc.text.clone());
        let symbols: Vec<Value> = module
            .items
            .iter()
            .filter_map(|item| item_to_document_symbol(&sf, item))
            .collect();
        Value::Array(symbols)
    }

    fn hover(&self, params: &Value) -> Value {
        let Some((doc, pos)) = self.doc_and_pos(params) else {
            return Value::Null;
        };
        let sf = source_file(doc.file_name.clone(), doc.text.clone());
        let Some(offset) = lsp_position_to_offset(&sf, pos) else {
            return Value::Null;
        };
        let Some((symbol, range)) = symbol_at_offset(&sf, offset) else {
            return Value::Null;
        };

        let mut parts = Vec::new();
        if let Some(sig) = lookup_signature(doc, &symbol) {
            parts.push(format!("```spore\n{symbol}: {sig}\n```"));
        } else if let Some(entry) = self.lookup_decl(doc, &symbol) {
            parts.push(format!(
                "```spore\n{} {}\n```",
                kind_label(entry.kind),
                entry.qualified
            ));
        }

        if let Some(entry) = self.lookup_decl(doc, &symbol)
            && let Some(doc_text) = &entry.doc
        {
            parts.push(doc_text.clone());
        }

        if parts.is_empty() {
            return Value::Null;
        }

        json!({
            "contents": {
                "kind": "markdown",
                "value": parts.join("\n\n")
            },
            "range": range
        })
    }

    fn definition(&self, params: &Value) -> Value {
        let Some((doc, pos)) = self.doc_and_pos(params) else {
            return Value::Null;
        };
        let sf = source_file(doc.file_name.clone(), doc.text.clone());
        let Some(offset) = lsp_position_to_offset(&sf, pos) else {
            return Value::Null;
        };
        let Some((symbol, _)) = symbol_at_offset(&sf, offset) else {
            return Value::Null;
        };

        let found = doc.decls.iter().find(|d| {
            d.name == symbol || d.qualified == symbol || ends_with_segment(&d.qualified, &symbol)
        });
        let Some(entry) = found else {
            return Value::Null;
        };

        json!({
            "uri": doc.uri,
            "range": span_to_lsp_range(&sf, entry.span)
        })
    }

    fn completion(&self, params: &Value) -> Value {
        let Some((doc, pos)) = self.doc_and_pos(params) else {
            return json!([]);
        };
        let sf = source_file(doc.file_name.clone(), doc.text.clone());
        let Some(offset) = lsp_position_to_offset(&sf, pos) else {
            return json!([]);
        };

        let mut items = Vec::new();
        let mut seen = BTreeSet::new();

        if let Some(qualifier) = dot_qualifier_before(&doc.text, offset) {
            // Member completions from current document declarations.
            for decl in &doc.decls {
                if let Some(member) = member_of_qualifier(&decl.qualified, &qualifier)
                    && seen.insert(member.to_owned())
                {
                    items.push(completion_item(
                        member,
                        lsp_completion_kind(decl.kind),
                        lookup_signature(doc, &decl.qualified)
                            .or_else(|| Some(kind_label(decl.kind).to_owned())),
                        decl.doc.as_deref(),
                    ));
                }
            }
            // Member completions from bundled stdlib modules (`builtin`, `os`, `task`).
            for entries in self.stdlib_index.values() {
                for decl in entries {
                    if let Some(member) = member_of_qualifier(&decl.qualified, &qualifier)
                        && seen.insert(member.to_owned())
                    {
                        items.push(completion_item(
                            member,
                            lsp_completion_kind(decl.kind),
                            Some(decl.qualified.clone()),
                            decl.doc.as_deref(),
                        ));
                    }
                }
            }
            return Value::Array(items);
        }

        // In-file declarations.
        for decl in &doc.decls {
            if !decl.name.is_empty() && seen.insert(decl.name.clone()) {
                items.push(completion_item(
                    &decl.name,
                    lsp_completion_kind(decl.kind),
                    lookup_signature(doc, &decl.qualified),
                    decl.doc.as_deref(),
                ));
            }
        }

        // Preloaded builtin top-level symbols.
        if let Some(builtins) = self.stdlib_index.get("builtin") {
            for decl in builtins {
                if decl.qualified.matches('.').count() == 1 && seen.insert(decl.name.clone()) {
                    items.push(completion_item(
                        &decl.name,
                        lsp_completion_kind(decl.kind),
                        Some(decl.qualified.clone()),
                        decl.doc.as_deref(),
                    ));
                }
            }
        }

        // Keywords.
        for &kw in KEYWORDS {
            if seen.insert(kw.to_owned()) {
                items.push(json!({
                    "label": kw,
                    "kind": 14
                }));
            }
        }

        Value::Array(items)
    }

    fn formatting(&self, params: &Value) -> Value {
        let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
            return json!([]);
        };
        let Some(doc) = self.documents.get(uri) else {
            return json!([]);
        };
        let Ok(formatted) = sporec_parser::format(&doc.text) else {
            return json!([]);
        };
        if formatted == doc.text {
            return json!([]);
        }
        let sf = source_file(doc.file_name.clone(), doc.text.clone());
        let end_pos = sf.position(doc.text.len());
        let full_range = LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: end_pos.line.saturating_sub(1) as u32,
                character: end_pos.col.saturating_sub(1) as u32,
            },
        };
        json!([{
            "range": full_range,
            "newText": formatted
        }])
    }

    fn doc_and_pos(&self, params: &Value) -> Option<(&DocumentState, LspPosition)> {
        let uri = params.pointer("/textDocument/uri")?.as_str()?;
        let doc = self.documents.get(uri)?;
        let line = params.pointer("/position/line")?.as_u64()? as u32;
        let character = params.pointer("/position/character")?.as_u64()? as u32;
        Some((doc, LspPosition { line, character }))
    }

    fn lookup_decl<'a>(&'a self, doc: &'a DocumentState, symbol: &str) -> Option<&'a DeclEntry> {
        if let Some(entry) = doc.decls.iter().find(|d| {
            d.name == symbol || d.qualified == symbol || ends_with_segment(&d.qualified, symbol)
        }) {
            return Some(entry);
        }
        for (module, entries) in &self.stdlib_index {
            if let Some(entry) = entries.iter().find(|d| {
                d.qualified == symbol
                    || (module == "builtin"
                        && (d.name == symbol
                            || d.qualified.strip_prefix("builtin.") == Some(symbol)))
            }) {
                return Some(entry);
            }
        }
        None
    }
}

pub fn run_stdio<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<ExitCode> {
    let mut server = Server::new();
    while let Some(msg) = read_message(reader)? {
        for outgoing in server.handle_message(&msg) {
            write_message(writer, &outgoing)?;
        }
        if server.exited() {
            break;
        }
    }
    Ok(server.exit_code())
}

pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut header = String::new();
    loop {
        header.clear();
        let bytes = reader.read_line(&mut header)?;
        if bytes == 0 {
            return Ok(None);
        }
        let trimmed = header.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.eq_ignore_ascii_case("Content-Length")
        {
            content_length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(len) = content_length else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing Content-Length header",
        ));
    };
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    let value: Value = serde_json::from_slice(&buf)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    Ok(Some(value))
}

pub fn write_message<W: Write>(writer: &mut W, value: &Value) -> io::Result<()> {
    let body =
        serde_json::to_vec(value).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

fn response_ok(id: Option<Value>, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "result": result
    })
}

fn response_error(id: Option<Value>, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn publish_diagnostics(uri: &str, diagnostics: Vec<sporec_diagnostics::LspDiagnostic>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {
            "uri": uri,
            "diagnostics": diagnostics
        }
    })
}

fn uri_to_display_path(uri: &str) -> String {
    if let Some(rest) = uri.strip_prefix("file://") {
        percent_decode(rest)
    } else {
        uri.to_owned()
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn module_stem(file_name: &str) -> String {
    PathBuf::from(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("main")
        .to_owned()
}

fn diagnostic_matches_file(diag: &sporec_diagnostics::Diagnostic, file_name: &str) -> bool {
    diag.primary_span
        .as_ref()
        .is_none_or(|span| span.file == file_name || span.file == "<batch>")
}

fn collect_imports(items: &[Item], out: &mut BTreeSet<String>) {
    for item in items {
        if item.kind == Kind::Import && !item.name.node.is_empty() {
            out.insert(item.name.node.clone());
        }
        collect_imports(&item.members, out);
    }
}

fn collect_decls(source: &str, prefix: &str, items: &[Item], out: &mut Vec<DeclEntry>) {
    for item in items {
        if item.kind == Kind::Cases {
            collect_decls(source, prefix, &item.members, out);
            continue;
        }
        if !item.name.node.is_empty() {
            let qualified = if prefix.is_empty() {
                item.name.node.clone()
            } else {
                format!("{prefix}.{}", item.name.node)
            };
            let doc = extract_doc_above(source, item.name.span.start);
            out.push(DeclEntry {
                name: item.name.node.clone(),
                qualified: qualified.clone(),
                kind: item.kind,
                span: item.name.span,
                doc,
            });
            collect_decls(source, &qualified, &item.members, out);
        } else {
            collect_decls(source, prefix, &item.members, out);
        }
    }
}

fn extract_doc_above(source: &str, byte_offset: usize) -> Option<String> {
    let clamped = byte_offset.min(source.len());
    let line_start = source[..clamped].rfind('\n').map_or(0, |i| i + 1);
    let prefix_lines: Vec<&str> = source[..line_start].lines().collect();
    let mut doc_lines = Vec::new();
    let mut idx = prefix_lines.len();
    while idx > 0 {
        idx -= 1;
        let trimmed = prefix_lines[idx].trim();
        if let Some(rest) = trimmed.strip_prefix("##") {
            doc_lines.push(rest.trim_start().to_owned());
        } else if trimmed.starts_with("@doc.example(")
            || trimmed.starts_with("@since(")
            || trimmed.starts_with("@deprecated(")
        {
            continue;
        } else if let Some(inner) = trimmed
            .strip_prefix("@doc(\"")
            .and_then(|s| s.strip_suffix("\")"))
        {
            doc_lines.push(inner.to_owned());
        } else if trimmed == "\"\"\")" {
            let mut block = Vec::new();
            while idx > 0 {
                idx -= 1;
                let line = prefix_lines[idx].trim();
                if line.starts_with("@doc(\"\"\"") || line.starts_with("@doc.module(\"\"\"") {
                    break;
                }
                block.push(line.to_owned());
            }
            block.reverse();
            doc_lines.extend(block.into_iter().rev());
        } else {
            break;
        }
    }
    if doc_lines.is_empty() {
        None
    } else {
        doc_lines.reverse();
        Some(doc_lines.join("\n"))
    }
}

fn item_to_document_symbol(sf: &SourceFile, item: &Item) -> Option<Value> {
    if item.kind == Kind::Cases {
        return None;
    }
    if item.name.node.is_empty() {
        return None;
    }
    let selection = span_to_lsp_range(sf, item.name.span);
    let children: Vec<Value> = item
        .members
        .iter()
        .flat_map(|child| {
            if child.kind == Kind::Cases {
                child
                    .members
                    .iter()
                    .filter_map(|c| item_to_document_symbol(sf, c))
                    .collect::<Vec<_>>()
            } else {
                item_to_document_symbol(sf, child).into_iter().collect()
            }
        })
        .collect();
    Some(json!({
        "name": item.name.node,
        "kind": lsp_symbol_kind(item.kind),
        "range": selection,
        "selectionRange": selection,
        "children": children
    }))
}

fn span_to_lsp_range(sf: &SourceFile, span: Span) -> LspRange {
    let start = sf.position(span.start.min(sf.contents().len()));
    let end = sf.position(span.end.min(sf.contents().len()));
    LspRange {
        start: LspPosition {
            line: start.line.saturating_sub(1) as u32,
            character: start.col.saturating_sub(1) as u32,
        },
        end: LspPosition {
            line: end.line.saturating_sub(1) as u32,
            character: end.col.saturating_sub(1) as u32,
        },
    }
}

fn lsp_position_to_offset(sf: &SourceFile, pos: LspPosition) -> Option<usize> {
    sf.byte_offset(Position {
        line: pos.line as usize + 1,
        col: pos.character as usize + 1,
    })
}

fn symbol_at_offset(sf: &SourceFile, offset: usize) -> Option<(String, LspRange)> {
    let text = sf.contents();
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut pos = offset.min(bytes.len());
    if pos == bytes.len() || !is_ident_byte(bytes[pos]) {
        if pos > 0 && is_ident_byte(bytes[pos - 1]) {
            pos -= 1;
        } else {
            return None;
        }
    }
    let mut start = pos;
    while start > 0 && (is_ident_byte(bytes[start - 1]) || bytes[start - 1] == b'.') {
        start -= 1;
    }
    let mut end = pos + 1;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    let raw = text[start..end].trim_matches('.');
    if raw.is_empty() {
        return None;
    }
    let leading_dots = text[start..end].len() - text[start..end].trim_start_matches('.').len();
    let adj_start = start + leading_dots;
    let adj_end = adj_start + raw.len();
    Some((
        raw.to_owned(),
        span_to_lsp_range(sf, Span::new(adj_start, adj_end)),
    ))
}

fn dot_qualifier_before(text: &str, offset: usize) -> Option<String> {
    let prefix = &text[..offset.min(text.len())];
    let trimmed = prefix.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_');
    let before_dot = trimmed.strip_suffix('.')?;
    let start = before_dot
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .map_or(0, |i| i + 1);
    let qualifier = before_dot[start..].trim_matches('.');
    if qualifier.is_empty() {
        None
    } else {
        Some(qualifier.to_owned())
    }
}

fn member_of_qualifier<'a>(qualified: &'a str, qualifier: &str) -> Option<&'a str> {
    if let Some(rest) = qualified
        .strip_prefix(qualifier)
        .and_then(|s| s.strip_prefix('.'))
        && !rest.contains('.')
    {
        return Some(rest);
    }
    // Also match `module.Qualifier.member` (e.g. `builtin.Int.add` for `Int.`).
    let needle = format!(".{qualifier}.");
    let (_, rest) = qualified.split_once(&needle)?;
    if !rest.contains('.') {
        Some(rest)
    } else {
        None
    }
}

fn lookup_signature(doc: &DocumentState, symbol: &str) -> Option<String> {
    if let Some(sig) = doc.signatures.get(symbol) {
        return Some(sig.clone());
    }
    let stem = module_stem(&doc.file_name);
    let prefixed = format!("{stem}.{symbol}");
    if let Some(sig) = doc.signatures.get(&prefixed) {
        return Some(sig.clone());
    }
    doc.signatures
        .iter()
        .find(|(k, _)| ends_with_segment(k, symbol))
        .map(|(_, v)| v.clone())
}

fn ends_with_segment(qualified: &str, symbol: &str) -> bool {
    qualified == symbol
        || qualified
            .strip_suffix(symbol)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Module => "module",
        Kind::Type => "type",
        Kind::Case => "case",
        Kind::Cases => "cases",
        Kind::Fn => "fn",
        Kind::Static => "static",
        Kind::Method => "method",
        Kind::Field => "field",
        Kind::Property => "property",
        Kind::AsType => "as type",
        Kind::AsFn => "as fn",
        Kind::AsSuper => "as super",
        Kind::Refines => "refines",
        Kind::DefaultMatch => "match",
        Kind::Import => "import",
        Kind::Assertion => "assertion",
        Kind::Overload => "overload",
        Kind::Operator => "operator",
    }
}

fn lsp_symbol_kind(kind: Kind) -> u32 {
    match kind {
        Kind::Module | Kind::Import => 2,
        Kind::Type => 23,
        Kind::Case => 22,
        Kind::Fn => 12,
        Kind::Method => 6,
        Kind::Static => 14,
        Kind::Field => 8,
        Kind::Property => 7,
        Kind::Operator => 25,
        Kind::Overload => 12,
        _ => 13,
    }
}

fn lsp_completion_kind(kind: Kind) -> u32 {
    match kind {
        Kind::Module | Kind::Import => 9,
        Kind::Type => 22,
        Kind::Case => 20,
        Kind::Fn | Kind::Overload => 3,
        Kind::Method => 2,
        Kind::Static => 21,
        Kind::Field => 5,
        Kind::Property => 10,
        Kind::Operator => 24,
        _ => 6,
    }
}

fn completion_item(label: &str, kind: u32, detail: Option<String>, doc: Option<&str>) -> Value {
    let mut item = json!({
        "label": label,
        "kind": kind,
    });
    if let Some(d) = detail {
        item["detail"] = Value::String(d);
    }
    if let Some(text) = doc {
        item["documentation"] = json!({
            "kind": "markdown",
            "value": text
        });
    }
    item
}
