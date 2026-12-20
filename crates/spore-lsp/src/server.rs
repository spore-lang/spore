use serde_json::{Value, json};
use sporec_diagnostics::{
    HoleReport, LspPosition, LspRange, SourceFile, lsp_diagnostics_for_source,
};
use sporec_driver::{CheckFailure, CheckedFiles, source_file};
use sporec_parser::{Item, Kind, Module, Span, is_identifier_part};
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
    "refines",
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
    version: Option<i64>,
    source: SourceFile,
    hole: Option<Box<HoleReport>>,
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
        let version = params
            .pointer("/textDocument/version")
            .and_then(Value::as_i64);

        match method {
            Some("initialize") => {
                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1,
                        "documentSymbolProvider": true,
                        "hoverProvider": true,
                        "codeActionProvider": {"codeActionKinds": ["quickfix"]},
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
                    return self.update_document(uri.to_owned(), text.to_owned(), version);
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
                    return self.update_document(uri.to_owned(), text.to_owned(), version);
                }
                Vec::new()
            }
            Some("textDocument/didSave") => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str)
                    && let Some(text) = params
                        .get("text")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                        .or_else(|| {
                            self.documents
                                .get(uri)
                                .map(|d| d.source.contents().to_owned())
                        })
                {
                    let version = self.documents.get(uri).and_then(|doc| doc.version);
                    return self.update_document(uri.to_owned(), text, version);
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
            Some("textDocument/codeAction") => {
                let actions = self.fill_action(params).into_iter().collect();
                vec![response_ok(id, Value::Array(actions))]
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

    fn overlay(&self, path: &Path) -> Option<SourceFile> {
        self.documents
            .values()
            .find(|doc| Path::new(doc.source.name()) == path)
            .map(|doc| doc.source.clone())
    }

    fn update_document(&mut self, uri: String, text: String, version: Option<i64>) -> Vec<Value> {
        let source = source_file(uri_to_display_path(&uri), text);
        let (module, checked) =
            CheckedFiles::check_document(source.clone(), |path| self.overlay(path));
        let mut decls = Vec::new();
        if let Some(parsed) = &module {
            collect_decls(
                source.contents(),
                &module_stem(source.name()),
                &parsed.items,
                &mut decls,
            );
        }
        let mut signatures = BTreeMap::new();
        let mut diagnostics = match checked {
            Ok(checked) => {
                signatures = checked
                    .signatures
                    .into_iter()
                    .map(|(k, v)| (k, v.to_string()))
                    .collect();
                checked.warnings
            }
            Err(CheckFailure::Diagnostics { diagnostics, .. }) => diagnostics,
            Err(CheckFailure::Message(message)) => vec![sporec_diagnostics::Diagnostic::new(
                "driver_error",
                sporec_diagnostics::Severity::Error,
                message,
            )],
        };
        diagnostics.retain(|d| diagnostic_matches_file(d, source.name()));
        let diagnostics = lsp_diagnostics_for_source(&source, &diagnostics, &uri);

        self.documents.insert(
            uri.clone(),
            DocumentState {
                uri: uri.clone(),
                version,
                source,
                hole: diagnostics.iter().find_map(|d| d.data.clone()),
                module,
                decls,
                signatures,
            },
        );

        vec![publish_diagnostics(&uri, diagnostics)]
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
        let symbols: Vec<Value> = module
            .items
            .iter()
            .filter_map(|item| item_to_document_symbol(&doc.source, item))
            .collect();
        Value::Array(symbols)
    }

    fn hover(&self, params: &Value) -> Value {
        let Some((doc, offset)) = self.doc_and_offset(params) else {
            return Value::Null;
        };
        if let Some(hole) = &doc.hole
            && (hole.byte_start..hole.byte_end).contains(&offset)
        {
            let mut lines = vec![format!(
                "@{{}} : {}",
                hole.expected_type.as_deref().unwrap_or("?")
            )];
            for binding in &hole.bindings {
                let erased = if binding.erased { "erased " } else { "" };
                lines.push(format!("{erased}{}: {}", binding.name, binding.ty));
            }
            lines.extend(hole.evidence.iter().map(|ty| format!("evidence: {ty}")));
            lines.extend(hole.related_signatures.iter().cloned());
            return json!({
                "contents": {"kind": "plaintext", "value": lines.join("\n")},
                "range": doc.source.lsp_range(hole.byte_start..hole.byte_end)
            });
        }
        let Some((symbol, range)) = symbol_at_offset(&doc.source, offset) else {
            return Value::Null;
        };

        let mut parts = Vec::new();
        let entry = self.lookup_decl(doc, symbol);
        if let Some(sig) = lookup_signature(doc, symbol) {
            parts.push(format!("```spore\n{symbol}: {sig}\n```"));
        } else if let Some(entry) = entry {
            parts.push(format!(
                "```spore\n{} {}\n```",
                kind_label(entry.kind),
                entry.qualified
            ));
        }

        if let Some(doc_text) = entry.and_then(|entry| entry.doc.as_ref()) {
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

    fn fill_action(&self, params: &Value) -> Option<Value> {
        if let Some(only) = params.pointer("/context/only").and_then(Value::as_array)
            && !only.iter().any(|kind| kind == "quickfix")
        {
            return None;
        }
        let doc = self
            .documents
            .get(params.pointer("/textDocument/uri")?.as_str()?)?;
        let version = doc.version?;
        let hole = doc.hole.as_ref()?;
        if let Some(diagnostics) = params
            .pointer("/context/diagnostics")
            .and_then(Value::as_array)
            && diagnostics.iter().any(|d| {
                d["code"] == "unsolved_hole"
                    && d.pointer("/data/id").is_some_and(|id| id != &hole.id)
            })
        {
            return None;
        }
        let start = offset(&doc.source, params.pointer("/range/start")?)?;
        let end = offset(&doc.source, params.pointer("/range/end")?)?;
        if start > end
            || start >= hole.byte_end
            || (end <= hole.byte_start && start != hole.byte_start)
        {
            return None;
        }
        // Matching a displayed type only selects a candidate. Recheck the edit
        // against the current overlays and all laws before offering it.
        let expected = hole.expected_type.as_ref()?;
        let mut candidates = hole
            .bindings
            .iter()
            .filter(|b| !b.erased && b.ty == *expected);
        let candidate = match (candidates.next(), candidates.next()) {
            (Some(binding), None) => &binding.name,
            (None, _) => hole.equality_candidate.as_ref()?,
            _ => return None,
        };
        let edit = CheckedFiles::check_document_fill(
            doc.source.clone(),
            |path| self.overlay(path),
            &hole.id,
            candidate,
        )
        .ok()?;
        Some(json!({
            "title": format!("Fill @{{}} with {candidate}"), "kind": "quickfix",
            "data": hole,
            "edit": {"documentChanges": [{
                "textDocument": {"uri":doc.uri, "version":version},
                "edits": [{"range":doc.source.lsp_range(edit.byte_start..edit.byte_end), "newText":edit.replacement}]
            }]}
        }))
    }

    fn definition(&self, params: &Value) -> Value {
        let Some((doc, offset)) = self.doc_and_offset(params) else {
            return Value::Null;
        };
        let Some((symbol, _)) = symbol_at_offset(&doc.source, offset) else {
            return Value::Null;
        };

        let found = doc.decls.iter().find(|d| {
            d.name == symbol || d.qualified == symbol || ends_with_segment(&d.qualified, symbol)
        });
        let Some(entry) = found else {
            return Value::Null;
        };

        json!({
            "uri": doc.uri,
            "range": doc.source.lsp_range(entry.span.start..entry.span.end)
        })
    }

    fn completion(&self, params: &Value) -> Value {
        let Some((doc, offset)) = self.doc_and_offset(params) else {
            return json!([]);
        };

        let mut items = Vec::new();
        let mut seen = BTreeSet::new();

        if let Some(qualifier) = dot_qualifier_before(doc.source.contents(), offset) {
            // Member completions from current document declarations.
            for decl in &doc.decls {
                if let Some(member) = member_of_qualifier(&decl.qualified, qualifier)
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
                    if let Some(member) = member_of_qualifier(&decl.qualified, qualifier)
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
        let text = doc.source.contents();
        let Ok(formatted) = sporec_parser::format(text) else {
            return json!([]);
        };
        if formatted == text {
            return json!([]);
        }
        json!([{
            "range": doc.source.lsp_range(0..text.len()),
            "newText": formatted
        }])
    }

    fn doc_and_offset(&self, params: &Value) -> Option<(&DocumentState, usize)> {
        let uri = params.pointer("/textDocument/uri")?.as_str()?;
        let doc = self.documents.get(uri)?;
        Some((doc, offset(&doc.source, params.get("position")?)?))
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

fn offset(source: &SourceFile, position: &Value) -> Option<usize> {
    source.lsp_offset(LspPosition {
        line: position.get("line")?.as_u64()?.try_into().ok()?,
        character: position.get("character")?.as_u64()?.try_into().ok()?,
    })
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
    let selection = sf.lsp_range(item.name.span.start..item.name.span.end);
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

fn qualified_tail(text: &str) -> &str {
    text.rsplit(|c| c != '.' && !is_identifier_part(c))
        .next()
        .unwrap()
        .trim_start_matches('.')
}

fn symbol_at_offset(sf: &SourceFile, offset: usize) -> Option<(&str, LspRange)> {
    let text = sf.contents();
    let (before, after) = text.split_at(offset);
    if !before.ends_with(is_identifier_part) && !after.starts_with(is_identifier_part) {
        return None;
    }
    let start = offset - qualified_tail(before).len();
    let end = text.len() - after.trim_start_matches(is_identifier_part).len();
    Some((&text[start..end], sf.lsp_range(start..end)))
}

fn dot_qualifier_before(text: &str, offset: usize) -> Option<&str> {
    let before = text[..offset]
        .trim_end_matches(is_identifier_part)
        .strip_suffix('.')?;
    let qualifier = qualified_tail(before);
    (!qualifier.is_empty()).then_some(qualifier)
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
    let stem = module_stem(doc.source.name());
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
