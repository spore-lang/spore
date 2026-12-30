use serde_json::{Value, json};
use sporec_diagnostics::{
    HoleReport, LspPosition, LspRange, SourceFile, lsp_diagnostics_for_source,
};
use sporec_driver::{CheckFailure, CheckedFiles, source_file};
use sporec_parser::{
    CONTEXTUAL_KEYWORDS, Expr, HARD_KEYWORDS, Item, Kind, Module, Pattern, Span, Statement, Term,
    is_identifier_part,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone)]
struct DeclEntry {
    name: String,
    qualified: String,
    kind: Kind,
    span: Span,
    doc: Option<String>,
}

#[derive(Debug, Clone)]
struct InstanceTarget {
    key: String,
    location: Option<(String, LspRange)>,
    decl: Option<DeclEntry>,
}

#[derive(Debug, Clone)]
struct DocumentState {
    uri: String,
    version: Option<i64>,
    source: SourceFile,
    hole: Option<Box<HoleReport>>,
    module: Option<Module>,
    decls: Vec<DeclEntry>,
    checked_ok: bool,
    signatures: BTreeMap<String, String>,
    instance_members: BTreeMap<usize, InstanceTarget>,
}

#[derive(Debug, Default)]
pub struct Server {
    session: sporec_driver::CheckSession,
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
                    true,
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
                    if self.documents.is_empty() {
                        self.session = Default::default();
                    }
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

    fn overlay(documents: &BTreeMap<String, DocumentState>, path: &Path) -> Option<SourceFile> {
        documents
            .values()
            .find(|doc| Path::new(doc.source.name()) == path)
            .map(|doc| doc.source.clone())
    }

    fn update_document(&mut self, uri: String, text: String, version: Option<i64>) -> Vec<Value> {
        let source = source_file(uri_to_display_path(&uri), text);
        let (module, checked) = CheckedFiles::check_document_with(
            source.clone(),
            |path| Self::overlay(&self.documents, path),
            Some(&mut self.session),
        );
        let mut decls = Vec::new();
        if let Some(parsed) = &module {
            collect_decls(
                source.contents(),
                &module_stem(source.name()),
                &parsed.items,
                false,
                &mut decls,
            );
        }
        let mut checked_ok = false;
        let mut signatures = BTreeMap::new();
        let mut instance_members = BTreeMap::new();
        let mut diagnostics = match checked {
            Ok(checked) => {
                checked_ok = true;
                let mut file_decls: BTreeMap<usize, (String, Vec<DeclEntry>)> = BTreeMap::new();
                for ((file, end), member) in checked.instance_members {
                    if file != 0 {
                        continue;
                    }
                    let (location, decl) = match member.target {
                        Some((0, span)) => (
                            Some((uri.clone(), source.lsp_range(span.start..span.end))),
                            decls.iter().find(|d| d.span == span).cloned(),
                        ),
                        Some((target_file, span)) => {
                            let target_source = &checked.sources[target_file];
                            let (target_uri, target_decls) =
                                file_decls.entry(target_file).or_insert_with(|| {
                                    if let Some(open) = self
                                        .documents
                                        .values()
                                        .find(|doc| doc.source.name() == target_source.name())
                                    {
                                        (open.uri.clone(), open.decls.clone())
                                    } else {
                                        let mut collected = Vec::new();
                                        if let Ok(parsed) =
                                            sporec_parser::parse(target_source.contents())
                                        {
                                            collect_decls(
                                                target_source.contents(),
                                                &module_stem(target_source.name()),
                                                &parsed.items,
                                                false,
                                                &mut collected,
                                            );
                                        }
                                        (display_path_to_uri(target_source.name()), collected)
                                    }
                                });
                            let range = target_source.lsp_range(span.start..span.end);
                            let entry = target_decls.iter().find(|d| d.span == span).cloned();
                            (Some((target_uri.clone(), range)), entry)
                        }
                        None => (None, self.stdlib_instance_decl(&member.key).cloned()),
                    };
                    instance_members.insert(
                        end,
                        InstanceTarget {
                            key: member.key,
                            location,
                            decl,
                        },
                    );
                }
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
                checked_ok,
                signatures,
                instance_members,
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
        let (entry, signature) = if let Some(target) = doc.instance_members.get(&range.end) {
            (
                target.decl.as_ref(),
                doc.signatures.get(&target.key).cloned(),
            )
        } else {
            let local = self.resolve_declaration(doc, symbol, &range);
            let entry = local.or_else(|| self.stdlib_decl(symbol));
            let signature = if local.is_some_and(|d| d.kind.is_instance()) {
                None
            } else {
                lookup_signature(doc, local.map_or(symbol, |d| &d.qualified))
            };
            (entry, signature)
        };
        if let Some(sig) = signature {
            parts.push(format!("```spore\n{symbol}: {sig}\n```"));
        } else if let Some(entry) = entry {
            parts.push(if entry.kind == Kind::Case {
                format!("```spore\n{}\n```", entry.qualified)
            } else {
                format!(
                    "```spore\n{} {}\n```",
                    kind_label(entry.kind),
                    entry.qualified
                )
            });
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
            "range": doc.source.lsp_range(range)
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
            |path| Self::overlay(&self.documents, path),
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
        let Some((symbol, range)) = symbol_at_offset(&doc.source, offset) else {
            return Value::Null;
        };
        if let Some(target) = doc.instance_members.get(&range.end) {
            let Some((uri, loc_range)) = &target.location else {
                return Value::Null;
            };
            return json!({
                "uri": uri,
                "range": loc_range
            });
        }
        let Some(entry) = self.resolve_declaration(doc, symbol, &range) else {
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
                if !decl.kind.is_instance()
                    && let Some(member) = member_of_qualifier(&decl.qualified, qualifier)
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
                    if !decl.kind.is_instance()
                        && let Some(member) = member_of_qualifier(&decl.qualified, qualifier)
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
            if !decl.kind.is_instance() && !decl.name.is_empty() && seen.insert(decl.name.clone()) {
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
        for &kw in HARD_KEYWORDS.iter().chain(CONTEXTUAL_KEYWORDS) {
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

    fn stdlib_decl(&self, symbol: &str) -> Option<&DeclEntry> {
        for (module, entries) in &self.stdlib_index {
            if let Some(entry) = entries.iter().find(|d| {
                !d.kind.is_instance()
                    && (d.qualified == symbol
                        || (module == "builtin"
                            && (d.name == symbol
                                || d.qualified.strip_prefix("builtin.") == Some(symbol))))
            }) {
                return Some(entry);
            }
        }
        None
    }

    fn stdlib_instance_decl(&self, key: &str) -> Option<&DeclEntry> {
        let normalized = key.replace(".#instance:", ".");
        self.stdlib_index
            .values()
            .flatten()
            .find(|d| d.kind.is_instance() && d.qualified == normalized)
    }

    fn is_container_qualifier(&self, doc: &DocumentState, qualifier: &str) -> bool {
        let local = format!("{}.{qualifier}", module_stem(doc.source.name()));
        if doc.decls.iter().any(|d| {
            matches!(
                d.kind,
                Kind::Type | Kind::Case | Kind::Module | Kind::Import
            ) && (d.qualified == local || ends_with_segment(&d.qualified, qualifier))
        }) {
            return true;
        }
        if self.stdlib_index.contains_key(qualifier) {
            return true;
        }
        self.stdlib_index.values().flatten().any(|d| {
            matches!(d.kind, Kind::Type | Kind::Case | Kind::Module)
                && (d.qualified == qualifier
                    || d.qualified.strip_prefix("builtin.") == Some(qualifier)
                    || ends_with_segment(&d.qualified, qualifier))
        })
    }

    fn resolve_declaration<'a>(
        &'a self,
        doc: &'a DocumentState,
        symbol: &str,
        range: &std::ops::Range<usize>,
    ) -> Option<&'a DeclEntry> {
        if let Some(entry) = doc.decls.iter().find(|d| d.span.end == range.end) {
            return Some(entry);
        }
        let stem = module_stem(doc.source.name());
        let mut skip_owner: Option<String> = None;

        if !doc.checked_ok {
            let field_owner = doc
                .module
                .as_ref()
                .and_then(|m| record_field_owner(m, range.end))
                .or_else(|| {
                    (doc.module.is_none() && syntactic_record_field(doc.source.contents(), range))
                        .then_some(None)
                });
            if let Some(owner) = field_owner {
                return find_instance_decl(&doc.decls, symbol, owner.as_deref(), true);
            }
            if let Some((qualifier, member)) = symbol.rsplit_once('.') {
                if !self.is_container_qualifier(doc, qualifier) {
                    let owner = doc
                        .module
                        .as_ref()
                        .and_then(|m| receiver_param_type(m, qualifier, range.start));
                    return find_instance_decl(&doc.decls, member, owner.as_deref(), false);
                }
            } else if doc.source.contents()[..range.start]
                .trim_end()
                .ends_with('.')
            {
                return find_instance_decl(&doc.decls, symbol, None, false);
            } else if let Some(owner) = doc
                .module
                .as_ref()
                .and_then(|m| enclosing_receiver_owner(m, &stem, range.start))
            {
                if let Some(entry) = doc.decls.iter().find(|d| {
                    d.kind.is_instance()
                        && member_of_qualifier(&d.qualified, &owner) == Some(symbol)
                }) {
                    return Some(entry);
                }
                skip_owner = Some(owner);
            }
        }

        let allowed = |d: &&DeclEntry| {
            !d.kind.is_instance()
                && skip_owner.as_deref().is_none_or(|owner| {
                    !(matches!(d.kind, Kind::Fn | Kind::Static | Kind::Overload)
                        && member_of_qualifier(&d.qualified, owner) == Some(symbol))
                })
        };
        let local = format!("{stem}.{symbol}");
        doc.decls
            .iter()
            .find(|d| allowed(d) && d.qualified == local)
            .or_else(|| {
                doc.decls
                    .iter()
                    .find(|d| allowed(d) && ends_with_segment(&d.qualified, symbol))
            })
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

fn display_path_to_uri(path: &str) -> String {
    if path.starts_with("file://") {
        return path.to_owned();
    }
    let mut encoded = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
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

fn collect_decls(
    source: &str,
    prefix: &str,
    items: &[Item],
    public_only: bool,
    out: &mut Vec<DeclEntry>,
) {
    for item in items {
        if public_only
            && !matches!(item.kind, Kind::Case | Kind::Cases)
            && item.public.as_deref() != Some("")
        {
            continue;
        }
        if item.kind != Kind::Cases && !item.name.node.is_empty() {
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
            collect_decls(source, &qualified, &item.members, public_only, out);
        } else {
            collect_decls(source, prefix, &item.members, public_only, out);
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

fn find_instance_decl<'a>(
    decls: &'a [DeclEntry],
    name: &str,
    owner: Option<&str>,
    prefer_field: bool,
) -> Option<&'a DeclEntry> {
    let matches_owner = |d: &&DeclEntry| {
        owner.is_some_and(|qual| member_of_qualifier(&d.qualified, qual) == Some(name))
    };
    if prefer_field
        && let Some(found) = decls
            .iter()
            .find(|d| d.kind == Kind::Field && matches_owner(d))
            .or_else(|| {
                decls
                    .iter()
                    .find(|d| d.kind == Kind::Field && d.name == name)
            })
    {
        return Some(found);
    }
    decls
        .iter()
        .find(|d| d.kind.is_instance() && matches_owner(d))
        .or_else(|| {
            decls
                .iter()
                .find(|d| d.kind.is_instance() && d.name == name)
        })
}

fn syntactic_record_field(text: &str, range: &std::ops::Range<usize>) -> bool {
    let before = text[..range.start].trim_end();
    let after = text[range.end..].trim_start();
    matches!(before.chars().last(), Some('{' | ','))
        && after.starts_with(':')
        && !after.starts_with("::")
}

fn record_field_owner(module: &Module, end: usize) -> Option<Option<String>> {
    fn in_pattern(pat: &Pattern, end: usize) -> Option<Option<String>> {
        match pat {
            Pattern::Record(head, fields, _) => {
                for (field, inner) in fields {
                    if field.span.end == end {
                        return Some(head.path());
                    }
                    if let Some(found) = in_pattern(inner, end) {
                        return Some(found);
                    }
                }
                in_expr(head, end)
            }
            Pattern::Tuple(items) => items.iter().find_map(|p| in_pattern(p, end)),
            _ => None,
        }
    }
    fn in_expr(expr: &Expr, end: usize) -> Option<Option<String>> {
        match &expr.node {
            Term::Record(head, fields) => {
                for (field, value) in fields {
                    if field.span.end == end {
                        return Some(head.path());
                    }
                    if let Some(found) = in_expr(value, end) {
                        return Some(found);
                    }
                }
                in_expr(head, end)
            }
            Term::Member(root, ..)
            | Term::Project(root, _)
            | Term::Task(root)
            | Term::Await(root) => in_expr(root, end),
            Term::Apply(f, args) | Term::Specialize(f, args) => {
                in_expr(f, end).or_else(|| args.iter().find_map(|a| in_expr(a, end)))
            }
            Term::List(xs) | Term::Tuple(xs) | Term::Operator(_, xs) | Term::PurityJoin(xs) => {
                xs.iter().find_map(|x| in_expr(x, end))
            }
            Term::TupleType(ps) => ps
                .iter()
                .filter_map(|p| p.ty.as_ref())
                .find_map(|t| in_expr(t, end)),
            Term::Lambda { params, body, .. } => params
                .iter()
                .filter_map(|p| p.ty.as_ref())
                .find_map(|t| in_expr(t, end))
                .or_else(|| in_expr(body, end)),
            Term::Arrow { params, result, .. } => params
                .iter()
                .filter_map(|p| p.ty.as_ref())
                .find_map(|t| in_expr(t, end))
                .or_else(|| in_expr(result, end)),
            Term::Dimension { body, boundary, .. } => {
                in_expr(body, end).or_else(|| boundary.iter().find_map(|(_, b)| in_expr(b, end)))
            }
            Term::Refine(base, test) => in_expr(base, end)
                .or_else(|| in_pattern(&test.pattern, end))
                .or_else(|| in_expr(&test.subject, end)),
            Term::Evidence(test) => {
                in_pattern(&test.pattern, end).or_else(|| in_expr(&test.subject, end))
            }
            Term::Block(stmts, tail) => stmts
                .iter()
                .find_map(|stmt| match stmt {
                    Statement::Let {
                        pattern,
                        annotation,
                        initializer,
                        ..
                    } => in_pattern(&pattern.node, end)
                        .or_else(|| annotation.as_ref().and_then(|t| in_expr(t, end)))
                        .or_else(|| initializer.as_ref().and_then(|e| in_expr(e, end))),
                    Statement::Decl(item) => in_item(item, end),
                    Statement::Do(e) => in_expr(e, end),
                })
                .or_else(|| tail.as_ref().and_then(|e| in_expr(e, end))),
            Term::If(_, test, then_branch, else_branch) => in_pattern(&test.pattern, end)
                .or_else(|| in_expr(&test.subject, end))
                .or_else(|| in_expr(then_branch, end))
                .or_else(|| in_expr(else_branch, end)),
            Term::Match(subject, arms) => in_expr(subject, end).or_else(|| {
                arms.iter().find_map(|arm| {
                    in_pattern(&arm.pattern, end)
                        .or_else(|| {
                            arm.guard.as_ref().and_then(|g| {
                                in_pattern(&g.pattern, end).or_else(|| in_expr(&g.subject, end))
                            })
                        })
                        .or_else(|| in_expr(&arm.body, end))
                })
            }),
            _ => None,
        }
    }
    fn in_item(item: &Item, end: usize) -> Option<Option<String>> {
        item.annotation
            .as_ref()
            .and_then(|e| in_expr(e, end))
            .or_else(|| item.body.as_ref().and_then(|e| in_expr(e, end)))
            .or_else(|| item.pattern.as_ref().and_then(|p| in_pattern(p, end)))
            .or_else(|| item.members.iter().find_map(|m| in_item(m, end)))
    }
    module.items.iter().find_map(|item| in_item(item, end))
}

fn enclosing_receiver_owner(module: &Module, stem: &str, offset: usize) -> Option<String> {
    fn span_contains(span: Span, offset: usize) -> bool {
        span.start <= offset && offset <= span.end
    }
    fn walk_items(
        items: &[Item],
        prefix: &str,
        owner: Option<&str>,
        offset: usize,
    ) -> Option<String> {
        for item in items {
            if item.kind == Kind::Cases {
                if let Some(found) = walk_items(&item.members, prefix, owner, offset) {
                    return Some(found);
                }
                continue;
            }
            let qualified = if item.name.node.is_empty() {
                prefix.to_owned()
            } else if prefix.is_empty() {
                item.name.node.clone()
            } else {
                format!("{prefix}.{}", item.name.node)
            };
            if matches!(item.kind, Kind::Type | Kind::Case) {
                if let Some(found) = walk_items(&item.members, &qualified, Some(&qualified), offset)
                {
                    return Some(found);
                }
            } else if item.kind == Kind::Module {
                if let Some(found) = walk_items(&item.members, &qualified, None, offset) {
                    return Some(found);
                }
            } else if let Some(owner_qual) = owner {
                let in_annotation = item
                    .annotation
                    .as_ref()
                    .is_some_and(|e| span_contains(e.span, offset));
                let in_body = item
                    .body
                    .as_ref()
                    .is_some_and(|e| span_contains(e.span, offset));
                if item.kind == Kind::Field && in_annotation
                    || matches!(
                        item.kind,
                        Kind::Property | Kind::Method | Kind::AsType | Kind::AsFn
                    ) && (in_annotation || in_body)
                {
                    return Some(owner_qual.to_owned());
                }
            }
        }
        None
    }
    walk_items(&module.items, stem, None, offset)
}

fn receiver_param_type(module: &Module, name: &str, offset: usize) -> Option<String> {
    fn walk(items: &[Item], name: &str, offset: usize) -> Option<String> {
        for item in items {
            if let Some(body) = &item.body
                && body.span.start <= offset
                && offset <= body.span.end
                && let Some(param) = item.params.iter().find(|p| p.name.node == name)
                && let Some(ty) = param.ty.as_ref().and_then(|e| e.path())
            {
                return Some(ty);
            }
            if let Some(found) = walk(&item.members, name, offset) {
                return Some(found);
            }
        }
        None
    }
    walk(&module.items, name, offset)
}

fn qualified_tail(text: &str) -> &str {
    text.rsplit(|c| c != '.' && !is_identifier_part(c))
        .next()
        .unwrap()
        .trim_start_matches('.')
}

fn symbol_at_offset(sf: &SourceFile, offset: usize) -> Option<(&str, std::ops::Range<usize>)> {
    let text = sf.contents();
    let (before, after) = text.split_at(offset);
    if !before.ends_with(is_identifier_part) && !after.starts_with(is_identifier_part) {
        return None;
    }
    let start = offset - qualified_tail(before).len();
    let end = text.len() - after.trim_start_matches(is_identifier_part).len();
    Some((&text[start..end], start..end))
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
    if let Some(local) = symbol.strip_prefix(&stem).and_then(|s| s.strip_prefix('.'))
        && let Some(sig) = doc.signatures.get(local)
    {
        return Some(sig.clone());
    }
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
