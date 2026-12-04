use crate::{
    editor::Editor,
    lsp::{LspClient, LspEvent},
    results::{Entry, Results},
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
#[derive(Clone)]
pub struct RequestContext {
    pub kind: String,
    pub path: PathBuf,
    pub revision: u64,
    pub client: String,
    pub versions: HashMap<PathBuf, u64>,
}
pub fn utf16_col(s: &str, col: usize) -> usize {
    s.chars().take(col).map(char::len_utf16).sum()
}
pub fn utf16_to_col(s: &str, units: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.chars().enumerate() {
        if n + c.len_utf16() > units {
            return i;
        }
        n += c.len_utf16();
    }
    s.chars().count()
}
fn root(path: &Path, markers: &[String]) -> PathBuf {
    let parent = path.parent().unwrap_or(Path::new("/"));
    for dir in parent.ancestors() {
        if markers.iter().any(|m| dir.join(m).exists()) {
            return dir.into();
        }
    }
    parent.into()
}
fn language(path: &Path) -> Option<&'static str> {
    crate::lsp::lang_id_for_extension(&path.extension()?.to_str()?.to_lowercase())
}

/// Apply a `semanticTokens/full/delta` reply's `edits` to the raw token stream.
/// Each edit's `start`/`deleteCount` index the *pre-delta* stream and the edits
/// are non-overlapping, so they're applied highest-`start`-first — a splice at a
/// higher index can't shift a lower one still to be applied. Indices are
/// clamped so a malformed reply can't panic.
pub(crate) fn apply_semantic_delta(raw: &mut Vec<u64>, edits: &[Value]) {
    let mut edits: Vec<(usize, usize, Vec<u64>)> = edits
        .iter()
        .map(|e| {
            (
                e["start"].as_u64().unwrap_or(0) as usize,
                e["deleteCount"].as_u64().unwrap_or(0) as usize,
                e["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_u64())
                    .collect(),
            )
        })
        .collect();
    edits.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    for (start, del, ins) in edits {
        let start = start.min(raw.len());
        let end = start.saturating_add(del).min(raw.len());
        raw.splice(start..end, ins);
    }
}
/// `outline::kind_label` values worth pinning as sticky-scroll context (the
/// enclosing "container" symbols), for the LSP-symbol fallback used when a
/// buffer has no tree-sitter grammar.
const STICKY_SYMBOL_KINDS: &[&str] = &[
    "module",
    "namespace",
    "class",
    "method",
    "ctor",
    "enum",
    "interface",
    "fn",
    "struct",
];
impl Editor {
    /// Whether any language server attached to the current buffer advertises
    /// `capability`. Read-only and silent — used to gate automatic requests
    /// (e.g. illuminate) so they don't nag when no server is available.
    /// Save the current buffer, first running LSP formatting when
    /// `format_on_save` is set and a formatting-capable server is attached.
    /// The format is applied via a bounded synchronous pump (like Neovim's
    /// `format({async=false})`) so the write reflects it; on timeout it falls
    /// back to a plain save so a slow/unresponsive server never blocks saving.
    pub fn save_current_formatted(&mut self) -> anyhow::Result<()> {
        if self.config.format_on_save
            && self.buf().path.is_some()
            && self.has_language_capability("documentFormattingProvider")
        {
            self.format_pending = true;
            let previous_request = self.next_request_id;
            self.request_language("format", None);
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2000);
            while self.format_pending && std::time::Instant::now() < deadline {
                self.poll_lsp_events();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            self.format_pending = false;
            // A save that falls back to unformatted text has finished. Its
            // formatter must not modify the buffer after that write, even
            // when the server eventually replies within its longer timeout.
            let unfinished: Vec<_> = self
                .pending_language
                .iter()
                .filter(|(id, ctx)| **id > previous_request && ctx.kind == "format")
                .map(|(id, ctx)| (*id, ctx.client.clone()))
                .collect();
            for (id, key) in unfinished {
                self.pending_language.remove(&id);
                if let Some(client) = self.lsp_clients.get_mut(&key) {
                    client.cancel(id);
                }
            }
        }
        self.save_current()
    }

    /// `:workspacediagnostics`: ask every server that advertises workspace
    /// diagnostics for the whole project's problems. Responses merge into
    /// `diagnostics` (like push/pull), surfacing issues in not-yet-open files;
    /// view them with `:diagnostics`.
    pub fn request_workspace_diagnostics(&mut self) {
        let keys: Vec<String> = self
            .lsp_clients
            .iter()
            .filter(|(_, c)| c.capabilities["diagnosticProvider"]["workspaceDiagnostics"] == true)
            .map(|(k, _)| k.clone())
            .collect();
        if keys.is_empty() {
            self.set_message("No language server supports workspace diagnostics");
            return;
        }
        for k in &keys {
            if let Some(c) = self.lsp_clients.get_mut(k) {
                let _ = c.pull_workspace_diagnostics();
            }
        }
        self.set_message("Requesting workspace diagnostics… (:diagnostics to view)");
    }

    pub fn has_language_capability(&self, capability: &str) -> bool {
        self.clients_for_current().iter().any(|key| {
            self.lsp_clients.get(key).is_some_and(|c| {
                !c.capabilities[capability].is_null() && c.capabilities[capability] != false
            })
        })
    }
    /// Whether a server for the current buffer advertises incremental semantic
    /// tokens (`semanticTokensProvider.full.delta == true`). `full` may be a
    /// bool or an object per the spec; delta only when it's an object saying so.
    pub fn semantic_delta_supported(&self) -> bool {
        self.clients_for_current().iter().any(|key| {
            self.lsp_clients
                .get(key)
                .is_some_and(|c| c.capabilities["semanticTokensProvider"]["full"]["delta"] == true)
        })
    }
    pub fn clients_for_current(&self) -> Vec<String> {
        let Some(path) = &self.buf().path else {
            return vec![];
        };
        let mut keys: Vec<_> = self
            .lsp_opened_docs
            .iter()
            .filter(|(_, p)| p == path)
            .map(|(k, _)| k.clone())
            .filter(|k| self.lsp_clients.contains_key(k))
            .collect();
        keys.sort();
        keys
    }
    pub fn sync_lsp(&mut self) {
        // Semantic tokens: request once per (buffer, edit_seq) when enabled and
        // a capable server is ready. Done before the synced-early-return below
        // so enabling it on an already-synced buffer still fires a request.
        if self.config.semantic_tokens {
            let cur = (self.buf().id, self.buf().edit_seq);
            let stamped = self.semantic_tokens_buffer == Some(cur.0)
                && self.semantic_tokens_edit_seq == cur.1;
            if !stamped
                && self.semantic_requested_seq != Some(cur)
                && self.has_language_capability("semanticTokensProvider")
            {
                self.semantic_requested_seq = Some(cur);
                self.request_language("semanticTokens", None);
            }
        }
        let stamp = (self.buf().id, self.buf().edit_seq, self.buf().path.clone());
        if self.lsp_stamp.as_ref() == Some(&stamp) {
            return;
        }

        // Close documents whose buffers were deleted or renamed.
        let closed: Vec<_> = self
            .lsp_opened_docs
            .iter()
            .filter(|(_, p)| !self.buffers.iter().any(|b| b.path.as_ref() == Some(p)))
            .cloned()
            .collect();
        for (key, p) in closed {
            if let Some(c) = self.lsp_clients.get_mut(&key) {
                c.close(&crate::files::uri(&p));
            }
            self.lsp_opened_docs.remove(&(key.clone(), p.clone()));
            self.lsp_synced_seq.remove(&(key, p.clone()));
            self.diagnostics.remove(&p);
        }
        let Some(path) = self.buf().path.clone() else {
            return;
        };
        let Some(lang) = language(&path) else { return };
        let configured: Vec<_> = self
            .config
            .lsp
            .iter()
            .filter(|(name, cfg)| name.as_str() == lang || cfg.filetypes.iter().any(|f| f == lang))
            .map(|(n, c)| (n.clone(), c.clone()))
            .collect();
        let configs = if configured.is_empty() {
            vec![(lang.to_string(), crate::config::LspServer::default())]
        } else {
            configured
        };
        let seq = self.buf().edit_seq;
        let mut all_synced = true;
        for (name, cfg) in configs {
            if !cfg.enabled {
                continue;
            }
            let root = root(&path, &cfg.root_markers);
            let uri = crate::files::uri(&root);
            let key = format!("{name}@{}", root.display());
            if !self.lsp_clients.contains_key(&key) && !self.lsp_unavailable.contains(&key) {
                match LspClient::spawn(lang, &uri, &cfg, self.logger.is_some()) {
                    Some(c) => {
                        self.lsp_clients.insert(key.clone(), c);
                    }
                    None => {
                        self.lsp_unavailable.insert(key.clone());
                    }
                }
            }
            let doc = (key.clone(), path.clone());
            if !self.lsp_clients.contains_key(&key) || self.lsp_synced_seq.get(&doc) == Some(&seq) {
                continue;
            }
            let text = self.buffer_text();
            let opened = self.lsp_opened_docs.contains(&doc);
            let c = self.lsp_clients.get_mut(&key).unwrap();
            let result = if opened {
                c.did_change(&crate::files::uri(&path), &text)
            } else {
                c.did_open(&crate::files::uri(&path), lang, &text)
            };
            match result {
                Ok(()) => {
                    self.lsp_opened_docs.insert(doc.clone());
                    self.lsp_synced_seq.insert(doc, seq);
                    // Pull diagnostics for servers that advertise it (they
                    // typically don't publish; the response merges like push).
                    if let Some(c) = self.lsp_clients.get_mut(&key) {
                        let cap = &c.capabilities["diagnosticProvider"];
                        if !cap.is_null() && *cap != serde_json::Value::Bool(false) {
                            let _ = c.pull_diagnostics(&crate::files::uri(&path));
                        }
                    }
                }
                Err(e) => {
                    all_synced = false;
                    self.set_message(e);
                }
            }
        }
        if all_synced {
            self.lsp_stamp = Some(stamp);
        }
    }
    /// Recomputes the *visible* `self.diagnostics` entry for `path` from
    /// `self.server_diagnostics` (every server's own last-known set for
    /// it, merged) -- the only place that actually changes what's
    /// rendered. Diagnostics update immediately outside of Insert mode;
    /// see `flush_deferred_diagnostics` for the Insert-mode catch-up.
    fn refresh_visible_diagnostics(&mut self, path: &std::path::Path) {
        let merged = self
            .server_diagnostics
            .iter()
            .filter(|((_, p), _)| p == path)
            .flat_map(|(_, ds)| ds.clone())
            .collect();
        self.diagnostics.insert(path.to_path_buf(), merged);
    }
    /// `diagnostics_update_in_insert=false` (the default) keeps
    /// `self.diagnostics` frozen while typing so it can't flicker
    /// mid-keystroke, even though `self.server_diagnostics` (the raw,
    /// per-server data) keeps recording every update as it arrives.
    /// Called when leaving Insert mode to catch the visible set up to
    /// whatever actually arrived while it was frozen.
    pub fn flush_deferred_diagnostics(&mut self) {
        let paths: std::collections::HashSet<_> = self
            .server_diagnostics
            .keys()
            .map(|(_, p)| p.clone())
            .collect();
        for path in paths {
            self.refresh_visible_diagnostics(&path);
        }
    }
    pub fn notify_saved(&mut self) {
        let Some(path) = self.buf().path.clone() else {
            return;
        };
        self.sync_lsp();
        for key in self.clients_for_current() {
            if let Some(c) = self.lsp_clients.get_mut(&key) {
                let _ = c.notify(
                    "textDocument/didSave",
                    json!({"textDocument":{"uri":crate::files::uri(&path)}}),
                );
            }
        }
    }
    pub fn request_language(&mut self, kind: &str, argument: Option<&str>) {
        self.sync_lsp();
        let Some(path) = self.buf().path.clone() else {
            self.set_message("No language server for this buffer");
            return;
        };
        let (line, col) = self.cursor();
        let pos = json!({"line":line,"character":utf16_col(&self.buf().line_text(line),col)});
        let doc = json!({"uri":crate::files::uri(&path)});
        let (method, params) = match kind {
            "hover" | "peekHover" | "outlineHover" | "mouseHover" => (
                "textDocument/hover",
                json!({"textDocument":doc,"position":pos}),
            ),
            "definition" | "peekDefinition" => (
                "textDocument/definition",
                json!({"textDocument":doc,"position":pos}),
            ),
            "typeDefinition" | "peekTypeDefinition" => (
                "textDocument/typeDefinition",
                json!({"textDocument":doc,"position":pos}),
            ),
            "implementation" | "peekImplementation" => (
                "textDocument/implementation",
                json!({"textDocument":doc,"position":pos}),
            ),
            "declaration" => (
                "textDocument/declaration",
                json!({"textDocument":doc,"position":pos}),
            ),
            "workspaceSymbols" => ("workspace/symbol", json!({"query": argument.unwrap_or("")})),
            "references" | "peekReferences" => (
                "textDocument/references",
                json!({"textDocument":doc,"position":pos,"context":{"includeDeclaration":true}}),
            ),
            "outline" | "sticky" => ("textDocument/documentSymbol", json!({"textDocument":doc})),
            "documentLinks" => ("textDocument/documentLink", json!({"textDocument":doc})),
            "codeLens" => ("textDocument/codeLens", json!({"textDocument":doc})),
            "inlayHints" => {
                // The spec requires a range; whole-document, like the
                // codeLens/documentLinks requests above, rather than just
                // the visible viewport -- simpler, and this is a manual
                // request (`,li`), not a scroll-triggered one, so it
                // doesn't need to be re-issued on every scroll.
                let last_line = self.buf().rope.len_lines().saturating_sub(1);
                let end_char = utf16_col(
                    &self.buf().line_text(last_line),
                    self.buf().line_len(last_line),
                );
                (
                    "textDocument/inlayHint",
                    json!({"textDocument":doc,"range":{"start":{"line":0,"character":0},"end":{"line":last_line,"character":end_char}}}),
                )
            }
            "documentHighlight" | "illuminate" => (
                "textDocument/documentHighlight",
                json!({"textDocument":doc,"position":pos}),
            ),
            "documentColor" => ("textDocument/documentColor", json!({"textDocument":doc})),
            "callHierarchy" | "callHierarchyOut" => (
                "textDocument/prepareCallHierarchy",
                json!({"textDocument":doc,"position":pos}),
            ),
            "typeHierarchySuper" | "typeHierarchySub" => (
                "textDocument/prepareTypeHierarchy",
                json!({"textDocument":doc,"position":pos}),
            ),
            "linkedEditing" => (
                "textDocument/linkedEditingRange",
                json!({"textDocument":doc,"position":pos}),
            ),
            "semanticTokens" => {
                // Use the incremental `full/delta` request when the server
                // supports it and we still hold a resultId for this buffer;
                // otherwise fall back to a full request.
                let prev = self
                    .semantic_result
                    .as_ref()
                    .filter(|(bid, _)| *bid == self.buf().id)
                    .filter(|_| self.semantic_delta_supported())
                    .map(|(_, id)| id.clone());
                match prev {
                    Some(id) => (
                        "textDocument/semanticTokens/full/delta",
                        json!({"textDocument":doc,"previousResultId":id}),
                    ),
                    None => (
                        "textDocument/semanticTokens/full",
                        json!({"textDocument":doc}),
                    ),
                }
            }
            "foldingRange" => ("textDocument/foldingRange", json!({"textDocument":doc})),
            "format" => (
                "textDocument/formatting",
                json!({"textDocument":doc,"options":{"tabSize":self.buf().tabstop,"insertSpaces":self.buf().expandtab}}),
            ),
            "rename" => {
                let Some(name) = argument.filter(|s| !s.is_empty()) else {
                    self.set_message("Usage: :rename new_name");
                    return;
                };
                (
                    "textDocument/rename",
                    json!({"textDocument":doc,"position":pos,"newName":name}),
                )
            }
            "actions" => {
                let diagnostics: Vec<_> = self
                    .diagnostics
                    .get(&path)
                    .into_iter()
                    .flatten()
                    .filter(|d| {
                        (d.line, d.col) <= (line, utf16_col(&self.buf().line_text(line), col))
                            && (d.end_line, d.end_col)
                                >= (line, utf16_col(&self.buf().line_text(line), col))
                    })
                    .map(|d| d.raw.clone())
                    .collect();
                (
                    "textDocument/codeAction",
                    json!({"textDocument":doc,"range":{"start":pos,"end":pos},"context":{"diagnostics":diagnostics}}),
                )
            }
            "organizeImports" => {
                // Whole-document range, like the codeLens/inlayHints
                // requests above -- organizing imports isn't a
                // cursor-position operation, unlike the plain "actions"
                // request right above it.
                let last_line = self.buf().rope.len_lines().saturating_sub(1);
                let end_char = utf16_col(
                    &self.buf().line_text(last_line),
                    self.buf().line_len(last_line),
                );
                (
                    "textDocument/codeAction",
                    json!({"textDocument":doc,"range":{"start":{"line":0,"character":0},"end":{"line":last_line,"character":end_char}},"context":{"diagnostics":[],"only":["source.organizeImports"]}}),
                )
            }
            "signature" => (
                "textDocument/signatureHelp",
                json!({"textDocument":doc,"position":pos}),
            ),
            _ => return,
        };
        let keys = self.clients_for_current();
        if keys.is_empty() {
            self.set_message("No language server available; configure [lsp] or install a server");
            return;
        }
        // First capable server handles an edit to avoid conflicting multi-server changes.
        let capability = match kind {
            "format" => "documentFormattingProvider",
            "rename" => "renameProvider",
            "hover" | "peekHover" | "outlineHover" | "mouseHover" => "hoverProvider",
            "definition" | "peekDefinition" => "definitionProvider",
            "typeDefinition" | "peekTypeDefinition" => "typeDefinitionProvider",
            "implementation" | "peekImplementation" => "implementationProvider",
            "declaration" => "declarationProvider",
            "workspaceSymbols" => "workspaceSymbolProvider",
            "outline" | "sticky" => "documentSymbolProvider",
            "documentLinks" => "documentLinkProvider",
            "codeLens" => "codeLensProvider",
            "inlayHints" => "inlayHintProvider",
            "documentHighlight" | "illuminate" => "documentHighlightProvider",
            "documentColor" => "colorProvider",
            "callHierarchy" | "callHierarchyOut" => "callHierarchyProvider",
            "typeHierarchySuper" | "typeHierarchySub" => "typeHierarchyProvider",
            "linkedEditing" => "linkedEditingRangeProvider",
            "semanticTokens" => "semanticTokensProvider",
            "foldingRange" => "foldingRangeProvider",
            "references" | "peekReferences" => "referencesProvider",
            "actions" => "codeActionProvider",
            "organizeImports" => "codeActionProvider",
            "signature" => "signatureHelpProvider",
            _ => "",
        };
        let capable = keys
            .iter()
            .find(|key| {
                self.lsp_clients.get(*key).is_some_and(|c| {
                    !c.capabilities[capability].is_null() && c.capabilities[capability] != false
                })
            })
            .cloned();
        // No server advertises it: send it anyway (some servers answer
        // without advertising); an "unknown method" reply is reworded in
        // the response handler.
        let key = capable.unwrap_or_else(|| keys[0].clone());
        self.send_language(&key, kind, method, params, None);
    }
    /// Sticky-scroll LSP fallback: keep the enclosing container symbols'
    /// `(start_line, end_line)` ranges (from a `documentSymbol` response) for
    /// the buffer at `path`, so render can pin their declaration lines when a
    /// grammar isn't available.
    pub(crate) fn set_sticky_symbols(&mut self, v: &Value, path: &Path, revision: u64) {
        let mut nodes = Vec::new();
        crate::outline::flatten(v, 0, &mut nodes);
        let mut ranges: Vec<(usize, usize)> = nodes
            .iter()
            .filter(|n| STICKY_SYMBOL_KINDS.contains(&n.kind) && n.end_line > n.line)
            .map(|n| (n.line, n.end_line))
            .collect();
        ranges.sort_unstable();
        self.sticky_symbols = ranges;
        self.sticky_symbols_buffer = self
            .buffers
            .iter()
            .find(|b| b.path.as_deref() == Some(path))
            .map(|b| b.id);
        self.sticky_symbols_edit_seq = revision;
    }
    fn send_language(
        &mut self,
        key: &str,
        kind: &str,
        method: &str,
        params: Value,
        id: Option<u64>,
    ) {
        let Some(path) = self.buf().path.clone() else {
            return;
        };
        let revision = self.buf().edit_seq;
        let id = id.unwrap_or_else(|| {
            self.next_request_id += 1;
            self.next_request_id
        });
        let versions = self
            .buffers
            .iter()
            .filter_map(|b| b.path.clone().map(|p| (p, b.edit_seq)))
            .collect();
        let Some(client) = self.lsp_clients.get_mut(key) else {
            return;
        };
        match client.request(method, params, id) {
            Ok(()) => {
                self.pending_language.insert(
                    id,
                    RequestContext {
                        kind: kind.into(),
                        path,
                        revision,
                        client: key.into(),
                        versions,
                    },
                );
            }
            Err(e) => self.set_message(e),
        }
    }
    pub fn resolve_completion(&mut self, mut item: Value) -> bool {
        let Some(key) = item["_vaayu_client"].as_str().map(str::to_string) else {
            return false;
        };
        item.as_object_mut().unwrap().remove("_vaayu_client");
        if !self
            .lsp_clients
            .get(&key)
            .is_some_and(|c| c.capabilities["completionProvider"]["resolveProvider"] == true)
        {
            return false;
        }
        let Some(comp) = &self.completion else {
            return false;
        };
        let kind = format!("completion_resolve:{}:{}", comp.request_id, comp.selected);
        self.send_language(&key, &kind, "completionItem/resolve", item, None);
        true
    }
    pub fn cancel_language_requests(&mut self) {
        for (id, ctx) in std::mem::take(&mut self.pending_language) {
            if let Some(c) = self.lsp_clients.get_mut(&ctx.client) {
                c.cancel(id);
            }
        }
        self.set_message("Language requests cancelled");
    }
    /// Flattens a location-ish response (Location, LocationLink, symbol
    /// lists, arrays of any of those) into result entries, converting each
    /// UTF-16 column to a char column and filling in the target line's text
    /// (from an open buffer, else from disk) when the entry has no name.
    fn location_entries(&self, v: &Value, default: &Path) -> Vec<Entry> {
        let mut entries = Vec::new();
        locations(v, default, &mut entries, 0);
        for e in &mut entries {
            if let Some(path) = &e.path {
                let text = self
                    .buffers
                    .iter()
                    .find(|b| b.path.as_ref() == Some(path))
                    .map(|b| b.line_text(e.line))
                    .or_else(|| {
                        std::fs::read_to_string(path)
                            .ok()
                            .and_then(|t| t.lines().nth(e.line).map(str::to_string))
                    })
                    .unwrap_or_default();
                e.col = utf16_to_col(&text, e.col);
                if e.text.is_empty() {
                    e.text = text;
                }
            }
        }
        entries
    }
    /// Typing `(` or `,` in Insert mode: asks a server that offers
    /// signature help (and lists `c` among its trigger characters) for the
    /// call's signature, shown on the message line (`signatureAuto`).
    pub fn auto_signature_help(&mut self, c: char) {
        let Some(path) = self.buf().path.clone() else {
            return;
        };
        let keys = self.clients_for_current();
        let trigger = c.to_string();
        let Some(key) = keys
            .iter()
            .find(|k| {
                self.lsp_clients.get(*k).is_some_and(|client| {
                    let sh = &client.capabilities["signatureHelpProvider"];
                    sh.is_object()
                        && sh["triggerCharacters"]
                            .as_array()
                            .is_none_or(|t| t.iter().any(|v| v.as_str() == Some(&trigger)))
                })
            })
            .cloned()
        else {
            return;
        };
        self.sync_lsp();
        let (line, col) = self.cursor();
        let params = json!({
            "textDocument": {"uri": crate::files::uri(&path)},
            "position": {"line": line, "character": utf16_col(&self.buf().line_text(line), col)},
            "context": {"triggerKind": 2, "triggerCharacter": trigger, "isRetrigger": self.signature_shown},
        });
        self.send_language(
            &key,
            "signatureAuto",
            "textDocument/signatureHelp",
            params,
            None,
        );
    }

    /// Hover on mouse rest: once the pointer has stayed on a word for a
    /// moment, asks the server about it (without moving the cursor).
    /// Returns whether a request went out.
    pub fn tick_mouse_hover(&mut self) -> bool {
        const REST: std::time::Duration = std::time::Duration::from_millis(600);
        if !self.config.mouse_hover {
            return false;
        }
        let Some(rest) = self.mouse_rest else {
            return false;
        };
        if rest.requested
            || rest.since.elapsed() < REST
            || self.mode != crate::mode::Mode::Normal
            || self.context_menu.is_some()
            || self
                .float
                .as_ref()
                .is_some_and(|f| f.focused || f.at_screen.is_none())
        {
            return false;
        }
        if let Some(r) = self.mouse_rest.as_mut() {
            r.requested = true;
        }
        let keys = self.clients_for_current();
        let capable = keys.iter().any(|k| {
            self.lsp_clients
                .get(k)
                .is_some_and(|c| !c.capabilities["hoverProvider"].is_null())
        });
        if !capable {
            return false;
        }
        let saved = self.cursor();
        let message = self.message.clone();
        self.set_cursor(rest.pos.0, rest.pos.1);
        self.request_language("mouseHover", None);
        self.set_cursor(saved.0, saved.1);
        self.message = message;
        true
    }

    /// Drops the signature shown on the message line, if any.
    pub fn clear_signature_help(&mut self) {
        if std::mem::take(&mut self.signature_shown) {
            self.message.clear();
        }
    }

    pub fn request_hover(&mut self) {
        self.request_language("hover", None);
    }
    pub fn request_definition(&mut self) {
        self.request_language("definition", None);
    }
    pub fn request_type_definition(&mut self) {
        self.request_language("typeDefinition", None);
    }
    pub fn request_implementation(&mut self) {
        self.request_language("implementation", None);
    }
    pub fn request_declaration(&mut self) {
        self.request_language("declaration", None);
    }
    pub fn request_workspace_symbols(&mut self, query: &str) {
        self.request_language("workspaceSymbols", Some(query));
    }
    /// `textDocument/rangeFormatting` for `[start_line, end_line]`
    /// (inclusive, whole lines). A separate method from `request_language`
    /// rather than a new `kind` there, since range formatting needs a
    /// range instead of the single cursor position every other kind uses
    /// -- but it reuses the "format" response kind/handling as-is, since
    /// a range-formatting reply is the same TextEdit[] shape a
    /// whole-buffer one is.
    pub fn request_range_format(&mut self, start_line: usize, end_line: usize) {
        self.sync_lsp();
        let Some(path) = self.buf().path.clone() else {
            self.set_message("No language server for this buffer");
            return;
        };
        let end_text = self.buf().line_text(end_line);
        let end_col = utf16_col(&end_text, end_text.chars().count());
        let params = json!({
            "textDocument": {"uri": crate::files::uri(&path)},
            "range": {
                "start": {"line": start_line, "character": 0},
                "end": {"line": end_line, "character": end_col},
            },
            "options": {"tabSize": self.buf().tabstop, "insertSpaces": self.buf().expandtab},
        });
        let keys = self.clients_for_current();
        if keys.is_empty() {
            self.set_message("No language server available; configure [lsp] or install a server");
            return;
        }
        let key = keys
            .iter()
            .find(|key| {
                self.lsp_clients.get(*key).is_some_and(|c| {
                    !c.capabilities["documentRangeFormattingProvider"].is_null()
                        && c.capabilities["documentRangeFormattingProvider"] != false
                })
            })
            .cloned()
            .unwrap_or_else(|| keys[0].clone());
        self.send_language(&key, "format", "textDocument/rangeFormatting", params, None);
    }
    pub(crate) fn request_lsp_completion(&mut self, line: usize, col: usize, id: u64) {
        self.sync_lsp();
        let Some(path) = self.buf().path.clone() else {
            return;
        };
        let params = json!({"textDocument":{"uri":crate::files::uri(&path)},"position":{"line":line,"character":utf16_col(&self.buf().line_text(line),col)}});
        if let Some(key) = self.clients_for_current().first().cloned() {
            self.send_language(
                &key,
                "completion",
                "textDocument/completion",
                params,
                Some(id),
            );
        }
    }
    pub fn restart_lsp(&mut self) {
        self.lsp_stamp = None;
        self.lsp_clients.clear();
        self.lsp_unavailable.clear();
        self.lsp_opened_docs.clear();
        self.lsp_synced_seq.clear();
        self.pending_language.clear();
        self.diagnostics.clear();
        self.server_diagnostics.clear();
        self.lsp_progress.clear();
        self.progress.finish_prefix("lsp:");
        self.document_highlights.clear();
        self.document_colors.clear();
        self.semantic_tokens.clear();
        self.semantic_requested_seq = None;
        self.semantic_result = None;
        self.semantic_raw.clear();
        // Also clear the request stamp, else `sync_lsp` still considers the
        // (unchanged) buffer "already requested" and never re-fetches tokens
        // after a restart until the next edit bumps edit_seq.
        self.semantic_tokens_buffer = None;
        self.semantic_tokens_edit_seq = 0;
        self.sync_lsp();
        self.set_message("Language servers restarted");
    }
    /// Joins every active `$/progress` token into one line (title,
    /// percentage, message), or `None` once none are active. `None`
    /// deliberately leaves the message line alone rather than clearing
    /// it -- there's no way to tell whether it still shows the last
    /// progress update or something unrelated that happened since.
    /// Also used by `render.rs` for the persistent status-line progress
    /// indicator, which -- unlike the message line -- never gets
    /// silently clobbered by an unrelated action's own message.
    pub(crate) fn format_lsp_progress(&self) -> Option<String> {
        if self.lsp_progress.is_empty() {
            return None;
        }
        Some(
            self.lsp_progress
                .values()
                .map(|p| {
                    let mut s = p.title.clone().unwrap_or_else(|| "Working…".into());
                    if let Some(pct) = p.percentage {
                        s.push_str(&format!(" {pct}%"));
                    }
                    if let Some(msg) = &p.message {
                        s.push_str(&format!(" — {msg}"));
                    }
                    s
                })
                .collect::<Vec<_>>()
                .join(" · "),
        )
    }
    pub fn poll_lsp_events(&mut self) -> bool {
        let stale: Vec<_> = self
            .pending_language
            .iter()
            .filter(|(_, ctx)| {
                self.buf().path.as_ref() != Some(&ctx.path) || self.buf().edit_seq != ctx.revision
            })
            .map(|(id, ctx)| (*id, ctx.client.clone()))
            .collect();
        for (id, client) in stale {
            self.pending_language.remove(&id);
            if let Some(c) = self.lsp_clients.get_mut(&client) {
                c.cancel(id);
            }
        }

        let keys: Vec<_> = self.lsp_clients.keys().cloned().collect();
        let mut changed = false;
        for key in keys {
            let c = self.lsp_clients.get_mut(&key).unwrap();
            let alive = c.is_alive();
            let events = c.poll();
            for ev in events {
                // Log-only lines change nothing on screen.
                changed |= !matches!(ev, LspEvent::Log { .. });
                match ev {
                    LspEvent::Log { kind, text } => {
                        let server = key.split('@').next().unwrap_or(&key).to_string();
                        self.log_line(&format!("lsp:{server}"), &format!("{kind}: {text}"));
                    }
                    LspEvent::Diagnostics { uri, diags } => {
                        if let Some(p) = crate::files::from_uri(&uri) {
                            // Always record the raw per-server data --
                            // only whether it's reflected in the
                            // *visible* `self.diagnostics` map depends on
                            // `diagnostics_update_in_insert` below.
                            self.server_diagnostics
                                .insert((key.clone(), p.clone()), diags);
                            if self.config.diagnostics_update_in_insert
                                || !matches!(self.mode, crate::mode::Mode::Insert)
                            {
                                self.refresh_visible_diagnostics(&p);
                            }
                        }
                    }
                    LspEvent::Error(e) => self.set_message(e),
                    LspEvent::Progress {
                        token,
                        kind,
                        title,
                        message,
                        percentage,
                    } => {
                        let task_key = format!("lsp:{key}:{token}");
                        let source = key.split('@').next().unwrap_or(&key).to_string();
                        match kind.as_str() {
                            "begin" | "report" => self.progress.report(
                                &task_key,
                                &source,
                                title.clone(),
                                message.clone(),
                                percentage,
                            ),
                            "end" => self.progress.finish(&task_key, true),
                            _ => {}
                        }
                        let map_key = (key.clone(), token);
                        match kind.as_str() {
                            "begin" => {
                                self.lsp_progress.insert(
                                    map_key,
                                    crate::lsp::LspProgress {
                                        title,
                                        message,
                                        percentage,
                                    },
                                );
                            }
                            "report" => {
                                let entry = self.lsp_progress.entry(map_key).or_default();
                                if title.is_some() {
                                    entry.title = title;
                                }
                                if message.is_some() {
                                    entry.message = message;
                                }
                                if percentage.is_some() {
                                    entry.percentage = percentage;
                                }
                            }
                            "end" => {
                                self.lsp_progress.remove(&map_key);
                            }
                            _ => {}
                        }
                        if let Some(text) = self.format_lsp_progress() {
                            self.set_message(text);
                        }
                    }
                    LspEvent::ApplyEdit { id, edit } => {
                        let ctx = RequestContext {
                            kind: "server edit".into(),
                            path: self.buf().path.clone().unwrap_or_default(),
                            revision: self.buf().edit_seq,
                            client: key.clone(),
                            versions: self
                                .buffers
                                .iter()
                                .filter_map(|b| b.path.clone().map(|p| (p, b.edit_seq)))
                                .collect(),
                        };
                        let result = self.apply_workspace_edit(&edit, Some(&ctx));
                        if let Some(c) = self.lsp_clients.get_mut(&key) {
                            c.reply_edit(id, result.err().map(|e| e.to_string()));
                        }
                    }
                    LspEvent::Response {
                        request_id,
                        result,
                        error,
                    } => {
                        let Some(ctx) = self.pending_language.remove(&request_id) else {
                            continue;
                        };
                        // Background requests the user didn't ask for stay
                        // off the message line when they fail or go stale.
                        let quiet = matches!(
                            ctx.kind.as_str(),
                            "illuminate" | "signatureAuto" | "mouseHover"
                        );
                        if let Some(error) = error {
                            if !quiet {
                                let lower = error.to_lowercase();
                                let unsupported = [
                                    "unknown request",
                                    "unhandled method",
                                    "method not found",
                                    "not supported",
                                    "unsupported",
                                ]
                                .iter()
                                .any(|p| lower.contains(p));
                                if unsupported {
                                    self.set_message(format!(
                                        "The language server for this file doesn't support {}",
                                        feature_name(&ctx.kind)
                                    ));
                                } else {
                                    self.set_message(error);
                                }
                            }
                            continue;
                        }
                        if self.buf().path.as_ref() != Some(&ctx.path)
                            || self.buf().edit_seq != ctx.revision
                        {
                            if !quiet {
                                self.set_message("Ignored stale language-server response");
                            }
                            continue;
                        }
                        self.language_result(request_id, result, ctx);
                    }
                }
            }
            if !alive {
                self.lsp_stamp = None;
                self.server_diagnostics.retain(|(k, _), _| k != &key);
                self.lsp_progress.retain(|(k, _), _| k != &key);
                self.progress.finish_prefix(&format!("lsp:{key}:"));
                self.diagnostics.clear();
                for ((_, p), ds) in &self.server_diagnostics {
                    self.diagnostics
                        .entry(p.clone())
                        .or_default()
                        .extend(ds.clone());
                }
                self.lsp_clients.remove(&key);
                self.pending_language.retain(|_, ctx| ctx.client != key);
                self.lsp_unavailable.insert(key.clone());
                self.set_message(format!(
                    "Language server exited: {key}; :lsprestart to retry"
                ));
                changed = true;
            }
        }
        changed
    }
    fn language_result(&mut self, id: u64, v: Value, ctx: RequestContext) {
        match ctx.kind.as_str() {
            kind if kind.starts_with("completion_resolve:") => {
                let expected = self
                    .completion
                    .as_ref()
                    .map(|c| format!("completion_resolve:{}:{}", c.request_id, c.selected));
                // If the user has left insert mode there is no pending
                // Tab/Enter to honor, so drop the stale resolve.
                if self.mode != crate::mode::Mode::Insert {
                    return;
                }
                // A late resolve for an item the user has since navigated away
                // from (they pressed Down inside the resolve round-trip): drop
                // it. Force-accepting now would confirm an item the user never
                // chose and clobber the newly-selected item's resolve state
                // (dropping its additionalTextEdits).
                if expected.as_deref() != Some(kind) {
                    return;
                }
                if let Some(comp) = &mut self.completion {
                    if let Some(old) = comp.items.get_mut(comp.selected) {
                        // Clear `raw` so the re-entrant accept_completion below
                        // won't fire another resolve request (which would loop
                        // or re-race).
                        old.raw = None;
                        if let Some(item) =
                            crate::lsp::client::extract_completion_items(&json!([v]))
                                .into_iter()
                                .next()
                        {
                            old.insert_text = item.insert_text;
                            old.edit = item.edit;
                            old.additional = item.additional;
                            old.snippet = item.snippet;
                        }
                    }
                }
                crate::insert::accept_completion(self);
            }
            "completion" => {
                let prefix = {
                    let (line, col) = self.cursor();
                    crate::completion::word_prefix(self.buf(), line, col).1
                };
                if let Some(c) = &mut self.completion {
                    if c.request_id == id {
                        c.items
                            .retain(|i| i.source != crate::completion::Source::Lsp);
                        let mut matched: Vec<_> = crate::lsp::client::extract_completion_items(&v)
                            .into_iter()
                            .filter(|i| crate::completion::matches(&i.filter_text, &prefix))
                            .collect();
                        // Best matches first, then the server's own order
                        // (`sortText`, else as sent).
                        let sort_text = |i: &crate::lsp::client::CompletionResultItem| {
                            i.raw
                                .as_ref()
                                .and_then(|r| r["sortText"].as_str().map(str::to_string))
                                .unwrap_or_default()
                        };
                        matched.sort_by_cached_key(|i| {
                            (
                                crate::completion::match_rank(&i.filter_text, &prefix),
                                sort_text(i),
                            )
                        });
                        let mut items: Vec<_> = matched
                            .into_iter()
                            // Cap the displayed count only after prefix
                            // filtering, so relevant matches past the first
                            // few hundred server items aren't dropped before
                            // they can be filtered.
                            .take(200)
                            .map(|i| crate::completion::Item {
                                label: i.label,
                                insert_text: i.insert_text,
                                detail: i.detail,
                                source: crate::completion::Source::Lsp,
                                edit: i.edit,
                                additional: i.additional,
                                snippet: i.snippet,
                                kind: i.kind,
                                raw: i.raw.map(|mut v| {
                                    v["_vaayu_client"] = json!(ctx.client);
                                    v
                                }),
                            })
                            .collect();
                        items.append(&mut c.items);
                        c.items = items;
                        c.selected = c.selected.min(c.items.len().saturating_sub(1));
                    }
                }
            }
            "mouseHover" => {
                let text = hover_text(&v["contents"]);
                let Some(rest) = self.mouse_rest.filter(|r| r.requested) else {
                    return;
                };
                if text.trim().is_empty()
                    || self.mode != crate::mode::Mode::Normal
                    || self.context_menu.is_some()
                    || self.float.as_ref().is_some_and(|f| f.focused)
                {
                    return;
                }
                self.open_text_float("Hover", &text);
                let buffer = self.buf().id;
                if let Some(f) = self.float.as_mut() {
                    f.focused = false;
                    f.anchor = (buffer, rest.pos.0, rest.pos.1);
                    f.at_screen = Some(rest.cell);
                }
            }
            "signatureAuto" => {
                if self.mode != crate::mode::Mode::Insert {
                    return;
                }
                match signature_line(&v) {
                    Some(text) => {
                        self.message = text;
                        self.signature_shown = true;
                    }
                    None => self.clear_signature_help(),
                }
            }
            // The outline sidebar's `K` keeps the list view: a popup would
            // sit at the document cursor, away from the symbol.
            "hover" | "signature" | "outlineHover" => {
                let text = if ctx.kind == "signature" {
                    v["signatures"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v["label"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    hover_text(&v["contents"])
                };
                self.hover_text = Some(text.clone());
                // Hover shows beside the cursor, unfocused, as in Vim and
                // VS Code: moving on closes it, `K` again focuses it.
                if ctx.kind == "hover" && self.mode == crate::mode::Mode::Normal {
                    self.open_text_float("Hover", &text);
                    if let Some(f) = self.float.as_mut() {
                        f.focused = false;
                    }
                    return;
                }
                let r = Results::new(
                    if ctx.kind == "signature" {
                        "Signature help"
                    } else {
                        "Hover"
                    },
                    text.lines().map(Entry::text).collect(),
                );
                self.show_results(r);
            }
            "outline" if self.windows.iter().any(|w| w.outline) => {
                let mut nodes = Vec::new();
                crate::outline::flatten(&v, 0, &mut nodes);
                for n in &mut nodes {
                    let text = self
                        .buffers
                        .iter()
                        .find(|b| b.path.as_ref() == Some(&ctx.path))
                        .map(|b| b.line_text(n.line))
                        .or_else(|| {
                            std::fs::read_to_string(&ctx.path)
                                .ok()
                                .and_then(|t| t.lines().nth(n.line).map(str::to_string))
                        })
                        .unwrap_or_default();
                    n.col = utf16_to_col(&text, n.col);
                }
                let cursor_line =
                    (self.buf().path.as_ref() == Some(&ctx.path)).then(|| self.cursor().0);
                if let Some(o) = &mut self.outline {
                    o.set_nodes(nodes);
                    o.buffer_path = Some(ctx.path.clone());
                    // The sidebar opens focused, so the per-frame follow
                    // hook is intentionally disabled until focus returns to
                    // the document. Seed its selection from the document's
                    // actual cursor as soon as symbols arrive.
                    if let Some(line) = cursor_line {
                        o.sync_to_line(line);
                    }
                }
            }
            "sticky" => self.set_sticky_symbols(&v, &ctx.path, ctx.revision),
            "documentLinks" => {
                // DocumentLink's `target` is optional -- a server can
                // defer it to `documentLink/resolve`, the same lazy
                // pattern completion items use for `documentation`/edits.
                // Skipping those (rather than adding another resolve
                // round trip) keeps this a single request/response pair,
                // like every other Phase 3.1 feature so far; a link
                // without an inline target just doesn't show up.
                let entries: Vec<Entry> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|link| {
                        let target = link["target"].as_str()?.to_string();
                        let line = link["range"]["start"]["line"].as_u64().unwrap_or(0) as usize;
                        let raw_col =
                            link["range"]["start"]["character"].as_u64().unwrap_or(0) as usize;
                        let text = self
                            .buffers
                            .iter()
                            .find(|b| b.path.as_ref() == Some(&ctx.path))
                            .map(|b| b.line_text(line))
                            .unwrap_or_default();
                        let col = utf16_to_col(&text, raw_col);
                        let label = link["tooltip"].as_str().unwrap_or(&target).to_string();
                        let mut e = Entry::location(ctx.path.clone(), line, col, label);
                        e.action = Some(json!({"_vaayu_open_link": target}));
                        Some(e)
                    })
                    .collect();
                if entries.is_empty() {
                    self.set_message("No document links found");
                } else {
                    self.show_results(Results::new("Document links", entries));
                }
            }
            "codeLens" => {
                // A lens with no `command` defers it to `codeLens/resolve`
                // -- skipped, the same "don't add another resolve round
                // trip" choice already made for a target-less document
                // link.
                let lenses: Vec<(usize, String, Value)> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|lens| {
                        let command = lens.get("command")?.clone();
                        let title = command["title"].as_str().unwrap_or("Run").to_string();
                        let line =
                            lens["range"]["start"]["line"].as_u64().unwrap_or(0) as usize;
                        let action = json!({
                            "command": command,
                            "_vaayu_client": ctx.client,
                            "_vaayu_path": ctx.path.to_string_lossy().to_string(),
                            "_vaayu_revision": ctx.revision,
                            "_vaayu_versions": serde_json::to_value(&ctx.versions).unwrap_or(Value::Null),
                        });
                        Some((line, title, action))
                    })
                    .collect();
                let count = lenses.len();
                let entries: Vec<Entry> = lenses
                    .iter()
                    .map(|(line, title, action)| {
                        let mut e = Entry::location(ctx.path.clone(), *line, 0, title.clone());
                        e.action = Some(action.clone());
                        e
                    })
                    .collect();
                if let Some(b) = self
                    .buffers
                    .iter()
                    .find(|b| b.path.as_ref() == Some(&ctx.path))
                {
                    self.code_lenses_buffer = Some(b.id);
                    self.code_lenses_edit_seq = b.edit_seq;
                }
                self.code_lenses = lenses;
                if count == 0 {
                    self.set_message("No code lenses");
                } else {
                    self.show_results(Results::new("Code lenses", entries));
                }
            }
            "inlayHints" => {
                let hints: Vec<(usize, usize, String)> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|hint| {
                        let line = hint["position"]["line"].as_u64().unwrap_or(0) as usize;
                        let raw_col = hint["position"]["character"].as_u64().unwrap_or(0) as usize;
                        let line_text = self
                            .buffers
                            .iter()
                            .find(|b| b.path.as_ref() == Some(&ctx.path))
                            .map(|b| b.line_text(line))
                            .unwrap_or_default();
                        let col = utf16_to_col(&line_text, raw_col);
                        // `label` is either a plain string or a list of
                        // InlayHintLabelPart objects (each with its own
                        // `value`, plus optional tooltip/location we don't
                        // need here) -- concatenated the same way either
                        // shape reads as one line of text.
                        let mut label = match &hint["label"] {
                            Value::String(s) => s.clone(),
                            Value::Array(parts) => parts
                                .iter()
                                .filter_map(|p| p["value"].as_str())
                                .collect::<Vec<_>>()
                                .join(""),
                            _ => String::new(),
                        };
                        if hint["paddingLeft"] == true {
                            label = format!(" {label}");
                        }
                        if hint["paddingRight"] == true {
                            label.push(' ');
                        }
                        (line, col, label)
                    })
                    .collect();
                let count = hints.len();
                if let Some(b) = self
                    .buffers
                    .iter()
                    .find(|b| b.path.as_ref() == Some(&ctx.path))
                {
                    self.inlay_hints_buffer = Some(b.id);
                    self.inlay_hints_edit_seq = b.edit_seq;
                }
                self.inlay_hints = hints;
                self.set_message(if count == 0 {
                    "No inlay hints".to_string()
                } else {
                    format!("{count} inlay hint(s) — Esc to clear")
                });
            }
            "documentHighlight" | "illuminate" => {
                // Unlike definition/references/outline (locations() -- a
                // single jump point per entry, possibly cross-file), a
                // DocumentHighlight is a same-file *span* (start..end) to
                // paint as an in-buffer overlay, so it needs its own
                // parsing rather than reusing locations()'s single-point
                // Entry model.
                let mut ranges = Vec::new();
                for item in v.as_array().into_iter().flatten() {
                    let r = &item["range"];
                    let l1 = r["start"]["line"].as_u64().unwrap_or(0) as usize;
                    let l2 = r["end"]["line"].as_u64().unwrap_or(0) as usize;
                    let line1_text = self
                        .buffers
                        .iter()
                        .find(|b| b.path.as_ref() == Some(&ctx.path))
                        .map(|b| b.line_text(l1))
                        .unwrap_or_default();
                    let line2_text = if l2 == l1 {
                        line1_text.clone()
                    } else {
                        self.buffers
                            .iter()
                            .find(|b| b.path.as_ref() == Some(&ctx.path))
                            .map(|b| b.line_text(l2))
                            .unwrap_or_default()
                    };
                    let c1 = utf16_to_col(
                        &line1_text,
                        r["start"]["character"].as_u64().unwrap_or(0) as usize,
                    );
                    let c2 = utf16_to_col(
                        &line2_text,
                        r["end"]["character"].as_u64().unwrap_or(0) as usize,
                    );
                    ranges.push((l1, c1, l2, c2));
                }
                let count = ranges.len();
                self.document_highlights = ranges;
                if let Some(b) = self
                    .buffers
                    .iter()
                    .find(|b| b.path.as_ref() == Some(&ctx.path))
                {
                    self.document_highlights_buffer = Some(b.id);
                    self.document_highlights_edit_seq = b.edit_seq;
                }
                // `illuminate` is the automatic CursorHold request: paint
                // only, so it doesn't overwrite whatever the last action
                // reported on the message line.
                if ctx.kind == "documentHighlight" {
                    self.set_message(if count == 0 {
                        "No other occurrences found".to_string()
                    } else {
                        format!("{count} occurrence(s) highlighted — Esc to clear")
                    });
                }
            }
            "documentColor" => {
                // Each item is `{range, color:{red,green,blue,alpha}}` with the
                // channels as 0.0–1.0 floats; colorize the literal in its color.
                let mut spans = Vec::new();
                for item in v.as_array().into_iter().flatten() {
                    let r = &item["range"];
                    let l1 = r["start"]["line"].as_u64().unwrap_or(0) as usize;
                    let l2 = r["end"]["line"].as_u64().unwrap_or(0) as usize;
                    if l1 != l2 {
                        continue; // color literals are single-line
                    }
                    let line_text = self
                        .buffers
                        .iter()
                        .find(|b| b.path.as_ref() == Some(&ctx.path))
                        .map(|b| b.line_text(l1))
                        .unwrap_or_default();
                    let c1 = utf16_to_col(
                        &line_text,
                        r["start"]["character"].as_u64().unwrap_or(0) as usize,
                    );
                    let c2 = utf16_to_col(
                        &line_text,
                        r["end"]["character"].as_u64().unwrap_or(0) as usize,
                    );
                    let ch = |k: &str| {
                        (item["color"][k].as_f64().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round()
                            as u8
                    };
                    spans.push((l1, c1, c2, (ch("red"), ch("green"), ch("blue"))));
                }
                let count = spans.len();
                self.document_colors = spans;
                if let Some(b) = self
                    .buffers
                    .iter()
                    .find(|b| b.path.as_ref() == Some(&ctx.path))
                {
                    self.document_colors_buffer = Some(b.id);
                    self.document_colors_edit_seq = b.edit_seq;
                }
                self.set_message(if count == 0 {
                    "No document colors found".to_string()
                } else {
                    format!("{count} color(s) shown — Esc to clear")
                });
            }
            "linkedEditing" => {
                // Resolve the returned ranges to absolute char indices (ascending).
                let mut ranges: Vec<(usize, usize)> = Vec::new();
                for r in v["ranges"].as_array().into_iter().flatten() {
                    let sl = r["start"]["line"].as_u64().unwrap_or(0) as usize;
                    let el = r["end"]["line"].as_u64().unwrap_or(0) as usize;
                    let sc = utf16_to_col(
                        &self.buf().line_text(sl),
                        r["start"]["character"].as_u64().unwrap_or(0) as usize,
                    );
                    let ec = utf16_to_col(
                        &self.buf().line_text(el),
                        r["end"]["character"].as_u64().unwrap_or(0) as usize,
                    );
                    ranges.push((self.buf().char_idx(sl, sc), self.buf().char_idx(el, ec)));
                }
                ranges.sort_by_key(|r| r.0);
                if ranges.is_empty() {
                    self.pending_linked_live = false;
                    self.pending_linked_edit = None;
                    self.set_message("No linked editing ranges");
                    return;
                }
                if self.pending_linked_live {
                    // Live linked editing: the range under the cursor is the
                    // single editable stop, the rest are mirrors kept in sync on
                    // every keystroke. Enter Insert so typing flows straight in.
                    self.pending_linked_live = false;
                    let cur = self.buf().char_idx(self.cursor().0, self.cursor().1);
                    let active = ranges
                        .iter()
                        .position(|(a, b)| *a <= cur && cur <= *b)
                        .unwrap_or(0);
                    let stop = ranges[active];
                    let mirrors: Vec<(usize, usize)> = ranges
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != active)
                        .map(|(_, r)| *r)
                        .collect();
                    let n = mirrors.len();
                    self.snippet = Some(crate::snippet::Session {
                        stops: vec![stop],
                        mirrors: vec![mirrors],
                        mirror_transforms: vec![vec![None; n]],
                        choices: Default::default(),
                        current: 0,
                        selected: false,
                        linked: true,
                    });
                    self.enter_insert();
                    let (l, c) = self.buf().pos_from_char_idx(stop.1);
                    self.set_cursor_insert(l, c);
                    self.set_message(format!(
                        "Linked editing {} range(s): type to mirror, Esc/Tab to stop",
                        n + 1
                    ));
                } else if let Some(name) = self.pending_linked_edit.take() {
                    // One-shot rename: replace every range right-to-left so
                    // earlier ranges' char indices stay valid.
                    ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
                    let n = ranges.len();
                    self.buf_mut().begin_edit();
                    for (start, end) in ranges {
                        self.buf_mut().delete_char_range(start, end);
                        self.buf_mut().insert_str_at(start, &name);
                    }
                    self.buf_mut().commit_edit();
                    self.set_message(format!("Renamed {n} linked range(s) — :w to save"));
                }
            }
            "semanticTokens" => {
                // Decode the delta-encoded token stream (groups of 5:
                // deltaLine, deltaStartChar, length, tokenType, modifiers),
                // mapping each type to a palette index via the server legend.
                let legend: Vec<String> = self
                    .lsp_clients
                    .get(&ctx.client)
                    .and_then(|c| {
                        c.capabilities["semanticTokensProvider"]["legend"]["tokenTypes"]
                            .as_array()
                            .cloned()
                    })
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
                // The modifier legend, to find the `deprecated` bit in each
                // token's modifier bitmask (chunk[4]).
                let mod_legend: Vec<String> = self
                    .lsp_clients
                    .get(&ctx.client)
                    .and_then(|c| {
                        c.capabilities["semanticTokensProvider"]["legend"]["tokenModifiers"]
                            .as_array()
                            .cloned()
                    })
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
                // `checked_shl` so a server advertising >= 64 modifiers can't
                // overflow the shift (debug panic / wrong mask in release).
                let deprecated_bit = mod_legend
                    .iter()
                    .position(|m| m == "deprecated")
                    .and_then(|i| 1u64.checked_shl(i as u32));
                let readonly_bit = mod_legend
                    .iter()
                    .position(|m| m == "readonly")
                    .and_then(|i| 1u64.checked_shl(i as u32));
                let read_data = |val: &Value| -> Vec<u64> {
                    val.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_u64())
                        .collect()
                };
                // A `full/delta` response carries `edits` to splice into the
                // previously-held raw stream; a full response carries `data`.
                let ctx_buf_id = self
                    .buffers
                    .iter()
                    .find(|b| b.path.as_ref() == Some(&ctx.path))
                    .map(|b| b.id);
                let delta_matches = self
                    .semantic_result
                    .as_ref()
                    .is_some_and(|(bid, _)| Some(*bid) == ctx_buf_id);
                if let Some(edits) = v.get("edits").and_then(|e| e.as_array()) {
                    if !delta_matches {
                        // The delta's base stream isn't this buffer's (a
                        // different buffer's response overwrote the shared
                        // state). Applying/decoding it would paint the wrong
                        // tokens — drop the resultId + request stamp so the
                        // next sync re-fetches a full set for this buffer.
                        self.semantic_result = None;
                        self.semantic_requested_seq = None;
                        return;
                    }
                    apply_semantic_delta(&mut self.semantic_raw, edits);
                } else {
                    self.semantic_raw = read_data(&v["data"]);
                }
                // Keep `semantic_result` in lockstep with what `semantic_raw`
                // now holds: record (buffer, resultId) for the next incremental
                // request, but clear it when the server sent no resultId (a
                // full stream with no delta base) so a later delta can't be
                // spliced onto a different buffer's tokens.
                self.semantic_result = match (v["resultId"].as_str(), ctx_buf_id) {
                    (Some(rid), Some(bid)) => Some((bid, rid.to_string())),
                    _ => None,
                };
                let data = self.semantic_raw.clone();
                let mut toks = Vec::new();
                let (mut line, mut ucol) = (0usize, 0usize);
                for chunk in data.chunks(5) {
                    if chunk.len() < 5 {
                        break;
                    }
                    let (dl, ds, len, ttype) = (
                        chunk[0] as usize,
                        chunk[1] as usize,
                        chunk[2] as usize,
                        chunk[3] as usize,
                    );
                    let deprecated = deprecated_bit.is_some_and(|bit| chunk[4] & bit != 0);
                    let readonly = readonly_bit.is_some_and(|bit| chunk[4] & bit != 0);
                    if dl > 0 {
                        line += dl;
                        ucol = ds;
                    } else {
                        ucol += ds;
                    }
                    let name = legend.get(ttype).map(String::as_str).unwrap_or("");
                    let Some(pal) = crate::render::semantic_index(name) else {
                        continue;
                    };
                    let line_text = self
                        .buffers
                        .iter()
                        .find(|b| b.path.as_ref() == Some(&ctx.path))
                        .map(|b| b.line_text(line))
                        .unwrap_or_default();
                    let c1 = utf16_to_col(&line_text, ucol);
                    let c2 = utf16_to_col(&line_text, ucol + len);
                    toks.push((line, c1, c2, pal, deprecated, readonly));
                }
                self.semantic_tokens = toks;
                if let Some(b) = self
                    .buffers
                    .iter()
                    .find(|b| b.path.as_ref() == Some(&ctx.path))
                {
                    self.semantic_tokens_buffer = Some(b.id);
                    self.semantic_tokens_edit_seq = b.edit_seq;
                }
            }
            "callHierarchy" | "callHierarchyOut" | "typeHierarchySuper" | "typeHierarchySub" => {
                // Step 1: prepare returned the item(s) under the cursor. Chain
                // into the direction-specific second request for the first one.
                let (chain_kind, method, busy) = match ctx.kind.as_str() {
                    "callHierarchy" => ("incomingCalls", "callHierarchy/incomingCalls", "callers"),
                    "callHierarchyOut" => {
                        ("outgoingCalls", "callHierarchy/outgoingCalls", "callees")
                    }
                    "typeHierarchySuper" => {
                        ("supertypes", "typeHierarchy/supertypes", "supertypes")
                    }
                    _ => ("subtypes", "typeHierarchy/subtypes", "subtypes"),
                };
                match v.as_array().and_then(|a| a.first()).cloned() {
                    Some(item) => {
                        self.set_message(format!("Finding {busy}…"));
                        self.send_language(
                            &ctx.client,
                            chain_kind,
                            method,
                            json!({ "item": item }),
                            None,
                        );
                    }
                    None => self.set_message("No hierarchy for the symbol under the cursor"),
                }
            }
            "incomingCalls" | "outgoingCalls" | "supertypes" | "subtypes" => {
                // Step 2: incoming/outgoing calls wrap the item in `from`/`to`;
                // super/subtypes are bare items. List each as a jumpable spot.
                let (wrapper, title): (Option<&str>, &str) = match ctx.kind.as_str() {
                    "incomingCalls" => (Some("from"), "Incoming calls"),
                    "outgoingCalls" => (Some("to"), "Outgoing calls"),
                    "supertypes" => (None, "Supertypes"),
                    _ => (None, "Subtypes"),
                };
                let mut entries = Vec::new();
                for elem in v.as_array().into_iter().flatten() {
                    let item = match wrapper {
                        Some(w) => &elem[w],
                        None => elem,
                    };
                    let Some(path) = item["uri"].as_str().and_then(crate::files::from_uri) else {
                        continue;
                    };
                    let range = if item["selectionRange"].is_object() {
                        &item["selectionRange"]
                    } else {
                        &item["range"]
                    };
                    let line = range["start"]["line"].as_u64().unwrap_or(0) as usize;
                    let uchar = range["start"]["character"].as_u64().unwrap_or(0) as usize;
                    let name = item["name"].as_str().unwrap_or("item");
                    let line_text = self
                        .buffers
                        .iter()
                        .find(|b| b.path.as_ref() == Some(&path))
                        .map(|b| b.line_text(line))
                        .or_else(|| {
                            std::fs::read_to_string(&path)
                                .ok()
                                .and_then(|t| t.lines().nth(line).map(str::to_string))
                        })
                        .unwrap_or_default();
                    let col = utf16_to_col(&line_text, uchar);
                    entries.push(crate::results::Entry::location(
                        path,
                        line,
                        col,
                        format!("{name}  {}", line_text.trim()),
                    ));
                }
                if entries.is_empty() {
                    self.set_message(format!("No {}", title.to_lowercase()));
                } else {
                    self.show_results(Results::new(
                        format!("{title} — {}", entries.len()),
                        entries,
                    ));
                }
            }
            "peekDefinition" | "peekTypeDefinition" | "peekImplementation" | "peekReferences" => {
                let entries = self.location_entries(&v, &ctx.path);
                let title = match ctx.kind.as_str() {
                    "peekDefinition" => "Definition",
                    "peekTypeDefinition" => "Type definition",
                    "peekImplementation" => "Implementation",
                    _ => "References",
                };
                self.open_peek(title, entries);
            }
            "peekHover" => self.open_text_float("Hover", &hover_text(&v["contents"])),
            "definition" | "typeDefinition" | "implementation" | "declaration" | "references"
            | "outline" | "workspaceSymbols" => {
                let entries = self.location_entries(&v, &ctx.path);
                self.results = Some(Results::new(&ctx.kind, entries));
                let auto_jump = matches!(
                    ctx.kind.as_str(),
                    "definition" | "typeDefinition" | "implementation" | "declaration"
                );
                if auto_jump && self.results.as_ref().unwrap().entries.len() == 1 {
                    self.open_result();
                } else {
                    self.mode = crate::mode::Mode::Results;
                }
            }
            "format" => {
                // Release any format-on-save pump waiting on this response
                // (both the apply and the no-edits paths clear it).
                self.format_pending = false;
                if v.is_null() {
                    self.set_message("No formatting edits");
                    return;
                }
                let edit = json!({"changes":{crate::files::uri(&ctx.path):v}});
                let result = self.apply_workspace_edit(&edit, Some(&ctx));
                self.set_message(match result {
                    Ok(()) => "Formatted — :w to save".into(),
                    Err(e) => e.to_string(),
                });
            }
            "foldingRange" => {
                let ranges = v.as_array().cloned().unwrap_or_default();
                let Some(idx) = self
                    .buffers
                    .iter()
                    .position(|b| b.path == Some(ctx.path.clone()))
                else {
                    return;
                };
                let last = self.buffers[idx].line_count().saturating_sub(1);
                let mut folds: Vec<crate::buffer::Fold> = Vec::new();
                for r in &ranges {
                    let (Some(s), Some(e)) = (r["startLine"].as_u64(), r["endLine"].as_u64())
                    else {
                        continue;
                    };
                    let (s, e) = (s as usize, (e as usize).min(last));
                    if e > s && !folds.iter().any(|f| f.start == s && f.end == e) {
                        folds.push(crate::buffer::Fold {
                            start: s,
                            end: e,
                            closed: true,
                        });
                    }
                }
                if folds.is_empty() {
                    self.set_message("No fold ranges from the language server");
                    return;
                }
                folds.sort_by_key(|f| (f.start, f.end));
                let count = folds.len();
                self.buffers[idx].folds = folds;
                self.buffers[idx].cursor_line = 0;
                self.buffers[idx].cursor_col = 0;
                self.set_message(format!("Created {count} LSP fold(s)"));
            }
            "rename" if self.config.refactor_preview => {
                self.preview_rename(v, ctx);
            }
            "rename" => {
                let result = self.apply_workspace_edit(&v, Some(&ctx));
                self.set_message(match result {
                    Ok(()) => "Renamed across buffers — :wqa to save all".into(),
                    Err(e) => e.to_string(),
                });
            }
            "actions" => {
                // A disabled action is shown (with its reason) rather
                // than silently dropped -- `apply_code_action` is what
                // actually refuses to run one, so the list stays an
                // honest reflection of what the server offered instead
                // of quietly hiding some of it. `isPreferred` actions
                // sort first (a stable sort, so ties keep the server's
                // own relative order) and get a "* " marker, matching
                // how editors typically surface the server's own
                // preferred quick-fix first.
                let mut actions: Vec<Value> = v.as_array().cloned().unwrap_or_default();
                actions.sort_by_key(|a| !a["isPreferred"].as_bool().unwrap_or(false));
                let entries = actions
                    .into_iter()
                    .map(|a| {
                        let mut title = a["title"].as_str().unwrap_or("Code action").to_string();
                        if a["isPreferred"].as_bool().unwrap_or(false) {
                            title = format!("* {title}");
                        }
                        if let Some(reason) = a["disabled"]["reason"].as_str() {
                            title = format!("{title} (disabled: {reason})");
                        }
                        let mut e = Entry::text(title);
                        let mut action = a.clone();
                        action["_vaayu_client"] = ctx.client.clone().into();
                        action["_vaayu_path"] = ctx.path.to_string_lossy().to_string().into();
                        action["_vaayu_revision"] = ctx.revision.into();
                        action["_vaayu_versions"] =
                            serde_json::to_value(&ctx.versions).unwrap_or(Value::Null);
                        e.action = Some(action);
                        e
                    })
                    .collect();
                self.show_results(Results::new("Code actions", entries));
            }
            "organizeImports" => {
                // Unlike the general `,la` list, organize-imports has
                // exactly one meaningful outcome per file -- servers
                // return at most one `source.organizeImports` action --
                // so this applies it directly instead of opening a
                // one-item picker, the same "just do it" choice already
                // made for `,lf`/:format and :rename.
                match v.as_array().and_then(|a| a.first()) {
                    Some(a) => {
                        let mut action = a.clone();
                        action["_vaayu_client"] = ctx.client.into();
                        action["_vaayu_path"] = ctx.path.to_string_lossy().to_string().into();
                        action["_vaayu_revision"] = ctx.revision.into();
                        action["_vaayu_versions"] =
                            serde_json::to_value(&ctx.versions).unwrap_or(Value::Null);
                        self.apply_code_action(action);
                    }
                    None => self.set_message("No organize-imports action available"),
                }
            }
            "resolve" => {
                let mut action = v;
                action["_vaayu_resolved"] = true.into();
                action["_vaayu_client"] = ctx.client.into();
                action["_vaayu_path"] = ctx.path.to_string_lossy().to_string().into();
                action["_vaayu_revision"] = ctx.revision.into();
                action["_vaayu_versions"] =
                    serde_json::to_value(ctx.versions).unwrap_or(Value::Null);
                self.apply_code_action(action);
            }
            "execute" => {
                self.set_message("Code action completed");
            }
            _ => {}
        }
    }
    pub fn apply_code_action(&mut self, mut action: Value) {
        // A `disabled` action is still shown (with its reason, see the
        // "actions" response arm below) rather than hidden -- so it
        // still needs a check here refusing to actually run it, the
        // same way a resolved-but-unusable action would be refused.
        if let Some(reason) = action["disabled"]["reason"].as_str() {
            self.set_message(format!("This action is disabled: {reason}"));
            return;
        }
        let key = action["_vaayu_client"]
            .as_str()
            .map(str::to_string)
            .or_else(|| self.clients_for_current().first().cloned());
        let Some(key) = key else { return };
        if let Some(rev) = action["_vaayu_revision"].as_u64() {
            if rev != self.buf().edit_seq
                || action["_vaayu_path"].as_str()
                    != self.buf().path.as_ref().and_then(|p| p.to_str())
            {
                self.set_message("Code action is stale; request actions again");
                return;
            }
        }
        let ctx = RequestContext {
            kind: "action".into(),
            path: self.buf().path.clone().unwrap_or_default(),
            revision: self.buf().edit_seq,
            client: key.clone(),
            versions: serde_json::from_value(action["_vaayu_versions"].clone()).unwrap_or_default(),
        };
        if let Some(obj) = action.as_object_mut() {
            obj.remove("_vaayu_client");
            obj.remove("_vaayu_path");
            obj.remove("_vaayu_revision");
            obj.remove("_vaayu_versions");
        }
        if let Some(edit) = action.get("edit") {
            // With refactor_preview on, a pure-edit action (extract/inline/…)
            // is previewed and deferred to `:renameapply`/`:refactorapply`
            // instead of applying immediately, like `:rename`. Actions that
            // also run a server command aren't previewable, so apply as usual.
            if self.config.refactor_preview && action.get("command").is_none() {
                let edit = edit.clone();
                self.preview_rename(edit, ctx);
                return;
            }
            if let Err(e) = self.apply_workspace_edit(edit, Some(&ctx)) {
                self.set_message(e.to_string());
                return;
            }
        }
        if let Some(command) = action.get("command") {
            let cmd = if command.is_string() {
                json!({"command":command,"arguments":action["arguments"]})
            } else {
                command.clone()
            };
            self.send_language(&key, "execute", "workspace/executeCommand", cmd, None);
        } else if action.get("edit").is_none()
            && action.get("data").is_some()
            && action["_vaayu_resolved"] != true
        {
            self.send_language(&key, "resolve", "codeAction/resolve", action, None);
            return;
        }
        self.enter_normal();
        self.set_message("Code action applied — save edited buffers with :wqa");
    }
    /// Build a diff-style preview of a rename WorkspaceEdit and stash it for
    /// `:renameapply` instead of applying it immediately (`refactor_preview`).
    /// Each affected occurrence shows its line and what it becomes; the buffers
    /// are left untouched until the user confirms.
    pub fn preview_rename(&mut self, edit: Value, ctx: RequestContext) {
        // Collect (path, TextEdit[]) from either `changes` or `documentChanges`.
        let mut docs: Vec<(PathBuf, Vec<Value>)> = Vec::new();
        if let Some(changes) = edit["changes"].as_object() {
            for (uri, edits) in changes {
                if let (Some(path), Some(arr)) = (crate::files::from_uri(uri), edits.as_array()) {
                    docs.push((path, arr.clone()));
                }
            }
        }
        if let Some(changes) = edit["documentChanges"].as_array() {
            for change in changes {
                if change.get("kind").is_some() {
                    continue; // create/rename/delete resource ops -- not previewed here
                }
                if let (Some(uri), Some(arr)) = (
                    change["textDocument"]["uri"].as_str(),
                    change["edits"].as_array(),
                ) {
                    if let Some(path) = crate::files::from_uri(uri) {
                        docs.push((path, arr.clone()));
                    }
                }
            }
        }
        if docs.is_empty() {
            self.set_message("Rename: nothing to change");
            return;
        }
        let mut entries = Vec::new();
        let mut total = 0usize;
        for (path, edits) in &docs {
            // The affected text comes from the open buffer if there is one, else
            // from disk -- either way this is read-only for the preview.
            let rope = self
                .buffers
                .iter()
                .find(|b| b.path.as_ref() == Some(path))
                .map(|b| b.rope.clone())
                .or_else(|| {
                    crate::buffer::Buffer::from_path(path.clone())
                        .ok()
                        .map(|b| b.rope)
                });
            let Some(rope) = rope else { continue };
            let Ok(changes) = validate_edits(&rope, edits) else {
                continue;
            };
            for (start, _end, text) in &changes {
                let line = rope.char_to_line((*start).min(rope.len_chars()));
                let old = rope.line(line).to_string();
                let old = old.trim_end_matches(['\n', '\r']).trim();
                entries.push(Entry::location(
                    path.clone(),
                    line,
                    0,
                    format!("{old}   →   replace with \"{}\"", text.trim()),
                ));
                total += 1;
            }
        }
        self.pending_rename = Some((edit, ctx));
        self.show_results(Results::new(
            format!("Refactor preview — {total} edit(s) · :renameapply to apply"),
            entries,
        ));
    }

    /// `:renameapply` -- commit a rename preview stashed by `preview_rename`.
    pub fn apply_pending_rename(&mut self) {
        let Some((edit, ctx)) = self.pending_rename.take() else {
            self.set_message("No pending rename to apply");
            return;
        };
        let result = self.apply_workspace_edit(&edit, Some(&ctx));
        self.set_message(match result {
            Ok(()) => "Renamed across buffers — :wqa to save all".into(),
            Err(e) => e.to_string(),
        });
    }

    /// `:renamecancel` -- discard a rename preview without applying it.
    pub fn cancel_pending_rename(&mut self) {
        if self.pending_rename.take().is_some() {
            self.set_message("Rename cancelled");
        } else {
            self.set_message("No pending rename");
        }
    }

    pub fn apply_workspace_edit(
        &mut self,
        edit: &Value,
        context: Option<&RequestContext>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(edit.is_object(), "No workspace edits returned");
        if edit["documentChanges"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c.get("kind").is_some()))
        {
            return self.apply_resource_edit(edit, context);
        }
        let mut docs: Vec<(PathBuf, Vec<Value>, Option<i64>)> = Vec::new();
        if let Some(changes) = edit["changes"].as_object() {
            for (uri, edits) in changes {
                docs.push((
                    crate::files::from_uri(uri)
                        .ok_or_else(|| anyhow::anyhow!("unsupported URI"))?,
                    edits
                        .as_array()
                        .ok_or_else(|| anyhow::anyhow!("invalid edits"))?
                        .clone(),
                    None,
                ));
            }
        }
        if let Some(changes) = edit["documentChanges"].as_array() {
            for change in changes {
                anyhow::ensure!(
                    change.get("kind").is_none(),
                    "File create/rename/delete operations are not supported by this edit"
                );
                let uri = change["textDocument"]["uri"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("missing document URI"))?;
                docs.push((
                    crate::files::from_uri(uri)
                        .ok_or_else(|| anyhow::anyhow!("unsupported URI"))?,
                    change["edits"]
                        .as_array()
                        .ok_or_else(|| anyhow::anyhow!("invalid edits"))?
                        .clone(),
                    change["textDocument"]["version"].as_i64(),
                ));
            }
        }
        let mut plan = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (path, edits, version) in docs {
            anyhow::ensure!(seen.insert(path.clone()), "duplicate document edits");
            let existing = self
                .buffers
                .iter()
                .position(|b| b.path.as_ref() == Some(&path));
            if let (Some(ctx), Some(idx)) = (context, existing) {
                if let Some(rev) = ctx.versions.get(&path) {
                    anyhow::ensure!(
                        *rev == self.buffers[idx].edit_seq,
                        "document changed while awaiting language server: {}",
                        path.display()
                    );
                }
            }
            if let Some(version) = version {
                let actual = context
                    .and_then(|ctx| self.lsp_clients.get(&ctx.client))
                    .and_then(|c| c.version(&crate::files::uri(&path)));
                anyhow::ensure!(actual == Some(version), "document version mismatch");
            }
            let new_buffer = if existing.is_none() {
                let mut b = crate::buffer::Buffer::from_path(path.clone())?;
                b.apply_indent(&self.config);
                Some(b)
            } else {
                None
            };
            let b = if let Some(idx) = existing {
                &self.buffers[idx].rope
            } else {
                &new_buffer.as_ref().unwrap().rope
            };
            let changes = validate_edits(b, &edits)?;
            plan.push((new_buffer, existing, changes));
        }
        let mut entries = Vec::new();
        for (new_buffer, existing, changes) in plan {
            let idx = match existing {
                Some(i) => i,
                None => {
                    self.buffers.push(new_buffer.unwrap());
                    self.buffers.len() - 1
                }
            };
            let b = &mut self.buffers[idx];
            if let Some((start, _, _)) = changes.last() {
                let (l, c) = b.pos_from_char_idx(*start);
                if let Some(path) = &b.path {
                    entries.push(Entry::location(path.clone(), l, c, "Language-server edit"));
                }
            }
            b.begin_edit();
            for (start, end, text) in changes {
                b.delete_char_range(start, end);
                b.insert_str_at(start, &text);
            }
            b.commit_edit();
            b.cursor_line = b.cursor_line.min(b.line_count().saturating_sub(1));
            b.cursor_col = b.clamp_col_normal(b.cursor_line, b.cursor_col);
        }
        self.results = Some(Results::new("Edited locations", entries));
        self.invalidate_index_caches();
        Ok(())
    }
}
pub type TextEdits = Vec<(usize, usize, String)>;
pub fn validate_edits(rope: &ropey::Rope, edits: &[Value]) -> anyhow::Result<TextEdits> {
    fn offset(rope: &ropey::Rope, p: &Value) -> anyhow::Result<usize> {
        let line = p["line"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("missing edit line"))? as usize;
        let units = p["character"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("missing edit column"))? as usize;
        // A one-past-last-line end position (e.g. a whole-document formatter
        // edit whose end is {line: lineCount, character: 0}, common on files
        // with no trailing newline) maps to the end of the document rather
        // than being rejected. Anything further out of range is still rejected
        // so a stale/bogus edit can't silently land text at EOF.
        if line == rope.len_lines() {
            return Ok(rope.len_chars());
        }
        anyhow::ensure!(line < rope.len_lines(), "edit line out of range");
        let s = rope.line(line).to_string();
        let s = s.trim_end_matches(['\r', '\n']);
        // Per the LSP spec the client clamps a character past the line's
        // UTF-16 length (or one landing inside a surrogate pair) to the line
        // end rather than erroring -- `utf16_to_col` already clamps.
        let col = utf16_to_col(s, units);
        Ok(rope.line_to_char(line) + col)
    }
    let mut out = Vec::new();
    for e in edits {
        let r = e
            .get("range")
            .or_else(|| e.get("replace"))
            .ok_or_else(|| anyhow::anyhow!("missing edit range"))?;
        let a = offset(rope, &r["start"])?;
        let b = offset(rope, &r["end"])?;
        anyhow::ensure!(a <= b, "reversed edit range");
        let text = e["newText"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing edit text"))?;
        out.push((a, b, text.into()));
    }
    out.sort_by_key(|item| std::cmp::Reverse((item.0, item.1)));
    for pair in out.windows(2) {
        anyhow::ensure!(
            pair[1].1 <= pair[0].0 && !(pair[1].0 == pair[0].0 && pair[1].1 == pair[0].1),
            "overlapping edits"
        );
    }
    Ok(out)
}
/// A request kind as users know the feature.
fn feature_name(kind: &str) -> &str {
    match kind {
        "hover" | "peekHover" | "outlineHover" | "mouseHover" => "hover",
        "definition" | "peekDefinition" => "go to definition",
        "typeDefinition" | "peekTypeDefinition" => "go to type definition",
        "implementation" | "peekImplementation" => "go to implementation",
        "declaration" => "go to declaration",
        "references" | "peekReferences" => "references",
        "documentLinks" => "document links",
        "codeLens" => "code lenses",
        "inlayHints" => "inlay hints",
        "documentHighlight" | "illuminate" => "document highlights",
        "documentColor" => "document colors",
        "callHierarchy" | "callHierarchyOut" => "call hierarchy",
        "typeHierarchySuper" | "typeHierarchySub" => "type hierarchy",
        "linkedEditing" => "linked editing",
        "semanticTokens" => "semantic tokens",
        "foldingRange" => "folding ranges",
        "actions" => "code actions",
        "organizeImports" => "organize imports",
        "signature" => "signature help",
        "workspaceSymbols" => "workspace symbols",
        "outline" | "sticky" => "document symbols",
        "format" => "formatting",
        "rename" => "rename",
        other => other,
    }
}

/// The active signature of a `SignatureHelp` reply on one line, its active
/// parameter in `[brackets]`: `add([a: i32], b: i32) -> i32`.
fn signature_line(v: &Value) -> Option<String> {
    let sigs = v["signatures"].as_array()?;
    let active = v["activeSignature"].as_u64().unwrap_or(0) as usize;
    let sig = sigs.get(active).or_else(|| sigs.first())?;
    let label = sig["label"].as_str()?;
    let param = sig["activeParameter"]
        .as_u64()
        .or_else(|| v["activeParameter"].as_u64())
        .map(|p| p as usize);
    let range = param
        .and_then(|p| sig["parameters"].as_array()?.get(p).cloned())
        .and_then(|p| match &p["label"] {
            Value::String(s) => label.find(s.as_str()).map(|at| (at, at + s.len())),
            Value::Array(a) => {
                // UTF-16 offsets into the label.
                let (s, e) = (a.first()?.as_u64()? as usize, a.get(1)?.as_u64()? as usize);
                let byte = |u: usize| {
                    let mut n = 0;
                    for (i, ch) in label.char_indices() {
                        if n >= u {
                            return i;
                        }
                        n += ch.len_utf16();
                    }
                    label.len()
                };
                Some((byte(s), byte(e)))
            }
            _ => None,
        });
    Some(match range {
        Some((s, e)) if s < e && e <= label.len() => {
            format!("{}[{}]{}", &label[..s], &label[s..e], &label[e..])
        }
        _ => label.to_string(),
    })
}

fn hover_text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    if let Some(s) = v["value"].as_str() {
        return s.into();
    }
    v.as_array()
        .into_iter()
        .flatten()
        .map(hover_text)
        .collect::<Vec<_>>()
        .join("\n")
}
fn locations(v: &Value, default: &Path, out: &mut Vec<Entry>, depth: usize) {
    if depth > 64 || out.len() >= 5000 {
        return;
    }
    if let Some(a) = v.as_array() {
        for e in a {
            locations(e, default, out, depth + 1);
        }
        return;
    }
    let loc = v.get("location").unwrap_or(v);
    let uri = loc["uri"].as_str().or_else(|| loc["targetUri"].as_str());
    let path = uri
        .and_then(crate::files::from_uri)
        .unwrap_or_else(|| default.into());
    let range = loc
        .get("selectionRange")
        .or_else(|| loc.get("targetSelectionRange"))
        .or_else(|| loc.get("range"));
    if let Some(r) = range {
        let line = r["start"]["line"].as_u64().unwrap_or(0) as usize;
        let col = r["start"]["character"].as_u64().unwrap_or(0) as usize;
        out.push(Entry::location(
            path,
            line,
            col,
            v["name"].as_str().unwrap_or(""),
        ));
    }
    if let Some(children) = v.get("children") {
        locations(children, default, out, depth + 1);
    }
}

#[cfg(test)]
mod audit_tests {
    use super::*;

    #[test]
    fn signature_line_brackets_the_active_parameter() {
        let v = json!({
            "signatures": [{
                "label": "fn add(a: i32, b: i32) -> i32",
                "parameters": [{"label": "a: i32"}, {"label": [15, 21]}],
            }],
            "activeParameter": 1,
        });
        assert_eq!(
            signature_line(&v).unwrap(),
            "fn add(a: i32, [b: i32]) -> i32"
        );
        let none = json!({"signatures": []});
        assert_eq!(signature_line(&none), None);
    }
}
