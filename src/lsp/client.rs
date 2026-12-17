use super::protocol::{read_message, write_message};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::BufReader,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub severity: Severity,
    pub message: String,
    pub raw: Value,
}
#[derive(Debug, Clone)]
pub struct CompletionResultItem {
    pub label: String,
    pub filter_text: String,
    pub insert_text: String,
    pub detail: Option<String>,
    pub edit: Option<Value>,
    pub raw: Option<serde_json::Value>,
    pub snippet: bool,
    pub additional: Vec<Value>,
    /// The LSP `CompletionItemKind` numeric value (1-indexed), if the
    /// server sent one -- shown in the popup as a short label (see
    /// `completion::kind_label`) in place of the generic "lsp" source tag.
    pub kind: Option<u64>,
}
/// The current state of one `$/progress` token, accumulated across its
/// begin/report notifications until "end" removes it.
#[derive(Default, Clone)]
pub struct LspProgress {
    pub title: Option<String>,
    pub message: Option<String>,
    pub percentage: Option<u64>,
}
pub enum LspEvent {
    Diagnostics {
        uri: String,
        diags: Vec<Diagnostic>,
    },
    Response {
        request_id: u64,
        result: Value,
        error: Option<String>,
    },
    ApplyEdit {
        id: Value,
        edit: Value,
    },
    /// A `$/progress` notification carrying a `WorkDoneProgress` payload
    /// (`kind` is "begin"/"report"/"end"; `title` only ever arrives on
    /// "begin", `message`/`percentage` can arrive on "begin" or "report").
    Progress {
        token: String,
        kind: String,
        title: Option<String>,
        message: Option<String>,
        percentage: Option<u64>,
    },
    Error(String),
    /// A line for the message log only, never the status line: one line of
    /// server stderr (`kind` "stderr") or a `window/logMessage` /
    /// `window/showMessage` notification (`kind` "log error", "show info", …).
    Log {
        kind: String,
        text: String,
    },
}
/// Server stderr lines buffered between polls; more are dropped, so a
/// chatty server can't grow memory while nothing drains them.
const STDERR_QUEUE: usize = 512;
/// Longest stderr line kept, in chars.
const STDERR_LINE_MAX: usize = 2000;
pub struct LspClient {
    child: Child,
    tx: SyncSender<Value>,
    rx: Receiver<Result<Value, String>>,
    next_id: i64,
    pending: HashMap<i64, (u64, std::time::Instant)>,
    /// Wire ids of in-flight `textDocument/diagnostic` (pull) requests → the
    /// document uri, so their responses route to `Diagnostics` (like push)
    /// rather than the generic `Response` path (which drops stale replies).
    pending_diag: HashMap<i64, String>,
    /// Wire ids of in-flight `workspace/diagnostic` requests, whose responses
    /// carry a per-document `items` array routed to `Diagnostics` events.
    pending_workspace_diag: std::collections::HashSet<i64>,
    timeout: std::time::Duration,
    /// A dedicated, more generous deadline for the `initialize` handshake:
    /// slow-starting servers on big projects can take far longer than a
    /// single request, so reusing the per-request timeout would kill them.
    /// Still bounded so a truly hung server is eventually reaped.
    init_timeout: std::time::Duration,
    initializing_since: Option<std::time::Instant>,
    ready: bool,
    pending_docs: HashMap<String, (String, String)>,
    doc_versions: HashMap<String, i64>,
    pub server_cmd: String,
    pub root: String,
    pub capabilities: Value,
    settings: Value,
    /// Server stderr lines, when spawned with `log_stderr`.
    stderr_rx: Option<Receiver<String>>,
}
pub fn candidates_for(lang: &str) -> Vec<Vec<String>> {
    let list: Vec<Vec<&str>> = match lang {
        "rust" => vec![vec!["rust-analyzer"]],
        "python" => vec![vec!["pylsp"], vec!["pyright-langserver", "--stdio"]],
        "javascript" | "typescript" | "javascriptreact" | "typescriptreact" => {
            vec![vec!["typescript-language-server", "--stdio"]]
        }
        "go" => vec![vec!["gopls"]],
        "c" | "cpp" | "cuda" => vec![vec!["clangd"]],
        "lua" => vec![vec!["lua-language-server"]],
        "bash" => vec![vec!["bash-language-server", "start"]],
        "json" => vec![vec!["vscode-json-language-server", "--stdio"]],
        "toml" => vec![vec!["taplo", "lsp", "stdio"]],
        "yaml" => vec![vec!["yaml-language-server", "--stdio"]],
        "vim" => vec![vec!["vim-language-server", "--stdio"]],
        "css" => vec![vec!["vscode-css-language-server", "--stdio"]],
        "html" => vec![vec!["vscode-html-language-server", "--stdio"]],
        "solidity" => vec![vec!["nomicfoundation-solidity-language-server", "--stdio"]],
        _ => vec![],
    };
    list.into_iter()
        .map(|v| v.into_iter().map(str::to_string).collect())
        .collect()
}
pub fn lang_id_for_extension(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "rs" => "rust",
        "py" | "pyi" => "python",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "ts" => "typescript",
        "tsx" => "typescriptreact",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "cu" | "cuh" => "cuda",
        "lua" => "lua",
        "sh" | "bash" => "bash",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "vim" => "vim",
        "css" => "css",
        "html" | "htm" => "html",
        "sol" => "solidity",
        _ => return None,
    })
}
impl LspClient {
    /// Starts a server for `lang`. With `log_stderr` its stderr is piped
    /// and surfaced as `LspEvent::Log` lines; otherwise it is discarded.
    pub fn spawn(
        lang: &str,
        root: &str,
        cfg: &crate::config::LspServer,
        log_stderr: bool,
    ) -> Option<Self> {
        let candidates = if cfg.cmd.is_empty() {
            candidates_for(lang)
        } else {
            vec![cfg.cmd.clone()]
        };
        for args in candidates {
            let bin = args.first()?;
            let mut command = Command::new(bin);
            command
                .args(&args[1..])
                .envs(&cfg.env)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(if log_stderr {
                    Stdio::piped()
                } else {
                    Stdio::null()
                });
            if let Some(path) = crate::files::from_uri(root) {
                command.current_dir(path);
            }
            let Ok(mut child) = command.spawn() else {
                continue;
            };
            let mut stdin = child.stdin.take()?;
            let stdout = child.stdout.take()?;
            let stderr_rx = child.stderr.take().map(|stderr| {
                let (tx, rx) = mpsc::sync_channel::<String>(STDERR_QUEUE);
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    let mut r = BufReader::new(stderr);
                    let mut buf = Vec::new();
                    loop {
                        buf.clear();
                        match r.read_until(b'\n', &mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let line = String::from_utf8_lossy(&buf);
                                let line = line.trim_end();
                                if line.is_empty() {
                                    continue;
                                }
                                let line: String = line.chars().take(STDERR_LINE_MAX).collect();
                                match tx.try_send(line) {
                                    Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
                                    Err(mpsc::TrySendError::Disconnected(_)) => break,
                                }
                            }
                        }
                    }
                });
                rx
            });
            let (tx, writer) = mpsc::sync_channel::<Value>(128);
            let (events, rx) = mpsc::channel();
            let errors = events.clone();
            std::thread::spawn(move || {
                while let Ok(v) = writer.recv() {
                    if let Err(e) = write_message(&mut stdin, &v) {
                        let _ = errors.send(Err(format!("LSP write failed: {e}")));
                        break;
                    }
                }
            });
            std::thread::spawn(move || {
                let mut r = BufReader::new(stdout);
                loop {
                    match read_message(&mut r) {
                        Ok(Some(v)) => {
                            if events.send(Ok(v)).is_err() {
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(e) => {
                            let _ = events.send(Err(format!("LSP read failed: {e}")));
                            break;
                        }
                    }
                }
            });
            let mut c = Self {
                child,
                tx,
                rx,
                next_id: 2,
                pending: HashMap::new(),
                pending_diag: HashMap::new(),
                pending_workspace_diag: std::collections::HashSet::new(),
                timeout: std::time::Duration::from_millis(
                    cfg.request_timeout_ms.clamp(100, 300_000),
                ),
                init_timeout: std::time::Duration::from_millis(
                    cfg.request_timeout_ms
                        .saturating_mul(4)
                        .clamp(1_000, 120_000),
                ),
                initializing_since: Some(std::time::Instant::now()),
                ready: false,
                pending_docs: HashMap::new(),
                doc_versions: HashMap::new(),
                server_cmd: args.join(" "),
                root: root.into(),
                capabilities: Value::Null,
                // Bundled SchemaStore associations (json.schemas/
                // yaml.schemas) are the base; the user's own
                // `[lsp.*].settings` merge on top and win on any
                // conflicting key -- including replacing the bundled
                // `schemas` array/object entirely if they set their own,
                // rather than trying to splice the two together.
                settings: {
                    let mut settings =
                        crate::schemastore::default_settings(lang).unwrap_or(json!({}));
                    merge(&mut settings, &cfg.settings);
                    settings
                },
                stderr_rx,
            };
            let mut caps = json!({"general":{"positionEncodings":["utf-16"]},"workspace":{"configuration":true,"applyEdit":true,"workspaceEdit":{"documentChanges":true,"resourceOperations":["create","rename","delete"],"failureHandling":"undo"},"workspaceFolders":true},"textDocument":{"synchronization":{"didSave":true},"hover":{"contentFormat":["plaintext"]},"completion":{"completionItem":{"snippetSupport":true,"resolveSupport":{"properties":["documentation","detail","additionalTextEdits"]}}},"definition":{},"documentSymbol":{"hierarchicalDocumentSymbolSupport":true},"codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["","quickfix","refactor","source"]}},"resolveSupport":{"properties":["edit"]}},"publishDiagnostics":{"relatedInformation":true},"diagnostic":{"dynamicRegistration":false,"relatedDocumentSupport":false}}});
            merge(&mut caps, &cfg.capabilities);
            c.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":std::process::id(),"rootUri":root,"workspaceFolders":[{"uri":root,"name":"workspace"}],"capabilities":caps,"initializationOptions":cfg.init_options}})).ok()?;
            return Some(c);
        }
        None
    }
    fn send(&mut self, v: Value) -> Result<(), String> {
        self.tx
            .try_send(v)
            .map_err(|e| format!("LSP outgoing queue unavailable: {e}"))
    }
    pub fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
    }
    pub fn request(&mut self, method: &str, params: Value, id: u64) -> Result<(), String> {
        if !self.ready {
            return Err("Language server is initializing; retry shortly".into());
        }
        if self.pending.len() >= 256 {
            return Err("Too many pending LSP requests; restart the server".into());
        }
        let wire = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":wire,"method":method,"params":params}))?;
        self.pending.insert(wire, (id, std::time::Instant::now()));
        Ok(())
    }
    /// Sends a `textDocument/diagnostic` (pull) request. Its response is
    /// emitted as `LspEvent::Diagnostics`, merged like push diagnostics.
    pub fn pull_diagnostics(&mut self, uri: &str) -> Result<(), String> {
        if !self.ready || self.pending.len() + self.pending_diag.len() >= 256 {
            return Ok(());
        }
        let wire = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":wire,"method":"textDocument/diagnostic","params":{"textDocument":{"uri":uri}}}))?;
        self.pending_diag.insert(wire, uri.into());
        Ok(())
    }
    /// Sends a `workspace/diagnostic` request. Its response carries a per-file
    /// `items` array, each routed to `LspEvent::Diagnostics` (merged like push),
    /// so diagnostics for not-yet-open files become visible.
    pub fn pull_workspace_diagnostics(&mut self) -> Result<(), String> {
        if !self.ready {
            return Ok(());
        }
        let wire = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":wire,"method":"workspace/diagnostic","params":{"previousResultIds":[]}}))?;
        self.pending_workspace_diag.insert(wire);
        Ok(())
    }
    pub fn cancel(&mut self, request_id: u64) {
        let wire = self
            .pending
            .iter()
            .find(|(_, (id, _))| *id == request_id)
            .map(|(w, _)| *w);
        if let Some(wire) = wire {
            self.pending.remove(&wire);
            let _ = self.notify("$/cancelRequest", json!({"id":wire}));
        }
    }
    pub fn did_open(&mut self, uri: &str, lang: &str, text: &str) -> Result<(), String> {
        if !self.ready {
            self.pending_docs
                .insert(uri.into(), (lang.into(), text.into()));
            return Ok(());
        }
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument":{"uri":uri,"languageId":lang,"version":1,"text":text}}),
        )?;
        self.doc_versions.insert(uri.into(), 1);
        Ok(())
    }
    pub fn did_change(&mut self, uri: &str, text: &str) -> Result<(), String> {
        if !self.ready {
            if let Some((_, s)) = self.pending_docs.get_mut(uri) {
                *s = text.into();
            }
            return Ok(());
        }
        let version = self.doc_versions.get(uri).copied().unwrap_or(0) + 1;
        self.notify(
            "textDocument/didChange",
            json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}),
        )?;
        self.doc_versions.insert(uri.into(), version);
        Ok(())
    }
    pub fn version(&self, uri: &str) -> Option<i64> {
        self.doc_versions.get(uri).copied()
    }
    pub fn close(&mut self, uri: &str) {
        self.pending_docs.remove(uri);
        self.doc_versions.remove(uri);
        if self.ready {
            let _ = self.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}));
        }
    }
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn reply_edit(&mut self, id: Value, error: Option<String>) {
        let _=self.send(json!({"jsonrpc":"2.0","id":id,"result":{"applied":error.is_none(),"failureReason":error}}));
    }
    pub fn poll(&mut self) -> Vec<LspEvent> {
        let mut out = Vec::new();
        if let Some(rx) = &self.stderr_rx {
            out.extend(rx.try_iter().map(|text| LspEvent::Log {
                kind: "stderr".into(),
                text,
            }));
        }
        if self
            .initializing_since
            .is_some_and(|t| t.elapsed() >= self.init_timeout)
        {
            self.initializing_since = None;
            let _ = self.child.kill();
            out.push(LspEvent::Error(
                "Language server initialization timed out".into(),
            ));
        }
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, (_, t))| t.elapsed() >= self.timeout)
            .map(|(wire, (id, _))| (*wire, *id))
            .collect();
        for (wire, request_id) in expired {
            self.pending.remove(&wire);
            let _ = self.notify("$/cancelRequest", json!({"id":wire}));
            out.push(LspEvent::Response {
                request_id,
                result: Value::Null,
                error: Some("Language server request timed out".into()),
            });
        }
        for _ in 0..128 {
            let Ok(v) = self.rx.try_recv() else { break };
            match v {
                Ok(v) => self.handle(v, &mut out),
                Err(e) => out.push(LspEvent::Error(e)),
            }
        }
        out
    }
    fn handle(&mut self, msg: Value, out: &mut Vec<LspEvent>) {
        if let Some(method) = msg["method"].as_str() {
            if let Some(id) = msg.get("id") {
                match method {
                    "workspace/configuration" => {
                        let values: Vec<Value> = msg["params"]["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|item| {
                                let mut v = &self.settings;
                                if let Some(section) = item["section"].as_str() {
                                    for key in section.split('.') {
                                        v = &v[key];
                                    }
                                }
                                v.clone()
                            })
                            .collect();
                        let _ = self.send(json!({"jsonrpc":"2.0","id":id,"result":values}));
                    }
                    "workspace/workspaceFolders" => {
                        let _=self.send(json!({"jsonrpc":"2.0","id":id,"result":[{"uri":self.root,"name":"workspace"}]}));
                    }
                    "workspace/applyEdit" => out.push(LspEvent::ApplyEdit {
                        id: id.clone(),
                        edit: msg["params"]["edit"].clone(),
                    }),
                    "window/workDoneProgress/create" => {
                        let _ = self.send(json!({"jsonrpc":"2.0","id":id,"result":null}));
                    }
                    // Features a server turns on after initialize: record
                    // them so requests for them are sent, and acknowledge
                    // (an error reply makes some servers drop the feature).
                    "client/registerCapability" => {
                        for reg in msg["params"]["registrations"]
                            .as_array()
                            .into_iter()
                            .flatten()
                        {
                            if let Some(key) = reg["method"].as_str().and_then(provider_for_method)
                            {
                                let options = &reg["registerOptions"];
                                self.capabilities[key] = if options.is_object() {
                                    options.clone()
                                } else {
                                    json!(true)
                                };
                            }
                        }
                        let _ = self.send(json!({"jsonrpc":"2.0","id":id,"result":null}));
                    }
                    "client/unregisterCapability" => {
                        let _ = self.send(json!({"jsonrpc":"2.0","id":id,"result":null}));
                    }
                    _ => {
                        let _=self.send(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not supported"}}));
                    }
                }
                return;
            }
            if let Some(kind) = match method {
                "window/logMessage" => Some("log"),
                "window/showMessage" => Some("show"),
                _ => None,
            } {
                let level = match msg["params"]["type"].as_u64() {
                    Some(1) => "error",
                    Some(2) => "warning",
                    Some(3) => "info",
                    _ => "log",
                };
                if let Some(text) = msg["params"]["message"].as_str() {
                    out.push(LspEvent::Log {
                        kind: format!("{kind} {level}"),
                        text: text.into(),
                    });
                }
            }
            if method == "textDocument/publishDiagnostics" {
                if let Some(uri) = msg["params"]["uri"].as_str() {
                    let diags = msg["params"]["diagnostics"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(parse_diagnostic)
                        .collect();
                    out.push(LspEvent::Diagnostics {
                        uri: uri.into(),
                        diags,
                    });
                }
            }
            if method == "$/progress" {
                let params = &msg["params"];
                let token = match &params["token"] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return,
                };
                let value = &params["value"];
                let Some(kind) = value["kind"].as_str() else {
                    return;
                };
                out.push(LspEvent::Progress {
                    token,
                    kind: kind.into(),
                    title: value["title"].as_str().map(String::from),
                    message: value["message"].as_str().map(String::from),
                    percentage: value["percentage"].as_u64(),
                });
            }
            return;
        }
        let Some(id) = msg["id"].as_i64() else { return };
        if id == 1 {
            self.initializing_since = None;
            if let Some(e) = msg.get("error") {
                out.push(LspEvent::Error(format!("Initialization failed: {e}")));
                return;
            }
            self.capabilities = msg["result"]["capabilities"].clone();
            if self.capabilities["positionEncoding"]
                .as_str()
                .is_some_and(|s| s != "utf-16")
            {
                out.push(LspEvent::Error(
                    "Server chose unsupported position encoding".into(),
                ));
                return;
            }
            self.ready = true;
            let _ = self.notify("initialized", json!({}));
            let _ = self.notify(
                "workspace/didChangeConfiguration",
                json!({"settings":self.settings}),
            );
            let pulls = !self.capabilities["diagnosticProvider"].is_null()
                && self.capabilities["diagnosticProvider"] != false;
            for (uri, (lang, text)) in std::mem::take(&mut self.pending_docs) {
                if let Err(e) = self.did_open(&uri, &lang, &text) {
                    out.push(LspEvent::Error(e));
                } else if pulls {
                    // Docs opened before the server was ready still need their
                    // first pull; sync_lsp's one-shot pull would have been
                    // skipped while `ready` was false.
                    let _ = self.pull_diagnostics(&uri);
                }
            }
            return;
        }
        if self.pending_workspace_diag.remove(&id) {
            // WorkspaceDiagnosticReport: `items` is a per-file array, each a
            // full/unchanged document report with its own `uri`.
            if let Some(reports) = msg["result"]["items"].as_array() {
                for report in reports {
                    if report["kind"].as_str() == Some("unchanged") {
                        continue;
                    }
                    let Some(uri) = report["uri"].as_str() else {
                        continue;
                    };
                    let diags = report["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(parse_diagnostic)
                        .collect();
                    out.push(LspEvent::Diagnostics {
                        uri: uri.to_string(),
                        diags,
                    });
                }
            }
            return;
        }
        if let Some(uri) = self.pending_diag.remove(&id) {
            // An error reply (commonly ContentModified/ServerCancelled for a
            // superseded pull) carries no result; treat it like "unchanged" and
            // keep the diagnostics we already have rather than wiping them.
            if msg.get("error").is_some() {
                return;
            }
            // DocumentDiagnosticReport: a "full" report carries `items`; an
            // "unchanged" report means keep whatever we already have.
            let report = &msg["result"];
            if report["kind"].as_str() != Some("unchanged") {
                let diags = report["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(parse_diagnostic)
                    .collect();
                out.push(LspEvent::Diagnostics { uri, diags });
            }
            return;
        }
        if let Some((request_id, _)) = self.pending.remove(&id) {
            out.push(LspEvent::Response {
                request_id,
                result: msg["result"].clone(),
                error: msg.get("error").map(|e| {
                    e["message"]
                        .as_str()
                        .unwrap_or("LSP request failed")
                        .to_string()
                }),
            });
        }
    }
}
/// The server capability a dynamically registered method stands for.
fn provider_for_method(method: &str) -> Option<&'static str> {
    Some(match method {
        "textDocument/hover" => "hoverProvider",
        "textDocument/completion" => "completionProvider",
        "textDocument/signatureHelp" => "signatureHelpProvider",
        "textDocument/definition" => "definitionProvider",
        "textDocument/typeDefinition" => "typeDefinitionProvider",
        "textDocument/implementation" => "implementationProvider",
        "textDocument/declaration" => "declarationProvider",
        "textDocument/references" => "referencesProvider",
        "textDocument/documentHighlight" => "documentHighlightProvider",
        "textDocument/documentSymbol" => "documentSymbolProvider",
        "textDocument/codeAction" => "codeActionProvider",
        "textDocument/codeLens" => "codeLensProvider",
        "textDocument/documentLink" => "documentLinkProvider",
        "textDocument/documentColor" => "colorProvider",
        "textDocument/formatting" => "documentFormattingProvider",
        "textDocument/rangeFormatting" => "documentRangeFormattingProvider",
        "textDocument/rename" => "renameProvider",
        "textDocument/foldingRange" => "foldingRangeProvider",
        "textDocument/linkedEditingRange" => "linkedEditingRangeProvider",
        "textDocument/prepareCallHierarchy" => "callHierarchyProvider",
        "textDocument/prepareTypeHierarchy" => "typeHierarchyProvider",
        "textDocument/semanticTokens" => "semanticTokensProvider",
        "textDocument/inlayHint" => "inlayHintProvider",
        "textDocument/diagnostic" => "diagnosticProvider",
        "workspace/symbol" => "workspaceSymbolProvider",
        _ => return None,
    })
}

impl Drop for LspClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn merge(dst: &mut Value, src: &Value) {
    if let (Some(a), Some(b)) = (dst.as_object_mut(), src.as_object()) {
        for (k, v) in b {
            if let Some(old) = a.get_mut(k) {
                merge(old, v)
            } else {
                a.insert(k.clone(), v.clone());
            }
        }
    } else if !src.is_null() {
        *dst = src.clone();
    }
}
pub fn extract_completion_items(result: &Value) -> Vec<CompletionResultItem> {
    result
        .as_array()
        .or_else(|| result["items"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|it| {
            let label = it["label"].as_str()?.to_string();
            let edit = it.get("textEdit").cloned();
            let insert_text = edit
                .as_ref()
                .and_then(|v| v["newText"].as_str())
                .or_else(|| it["insertText"].as_str())
                .unwrap_or(&label)
                .to_string();
            Some(CompletionResultItem {
                filter_text: it["filterText"].as_str().unwrap_or(&label).to_string(),
                label,
                insert_text,
                detail: it["detail"].as_str().map(str::to_string),
                edit,
                raw: Some(it.clone()),
                snippet: it["insertTextFormat"] == 2,
                additional: it["additionalTextEdits"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
                kind: it["kind"].as_u64(),
            })
        })
        // No cap here: prefix filtering/ranking (and the displayed-count cap)
        // happen in the caller, so truncating the raw server array first would
        // drop matches before they can be filtered.
        .collect()
}
/// A `" [source(code)]"`/`" [source]"`/`" [code]"` suffix for a
/// diagnostic's own message, or `""` when the server sent neither --
/// e.g. rust-analyzer's `unused variable` becomes `rust-analyzer(unused_variables)`,
/// matching how editors typically show which linter/rule produced a
/// diagnostic right alongside its message rather than only in a
/// separate column.
pub fn code_source_label(d: &Diagnostic) -> String {
    let source = d.raw["source"].as_str();
    let code = match &d.raw["code"] {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    match (source, code) {
        (Some(s), Some(c)) => format!(" [{s}({c})]"),
        (Some(s), None) => format!(" [{s}]"),
        (None, Some(c)) => format!(" [{c}]"),
        (None, None) => String::new(),
    }
}
fn parse_diagnostic(v: &Value) -> Option<Diagnostic> {
    let r = &v["range"];
    Some(Diagnostic {
        line: r["start"]["line"].as_u64()? as usize,
        col: r["start"]["character"].as_u64()? as usize,
        end_line: r["end"]["line"].as_u64()? as usize,
        end_col: r["end"]["character"].as_u64()? as usize,
        // Per LSP convention a diagnostic with no severity is treated as an
        // Error (the most severe) rather than a Hint (the least), matching
        // what most editors do; only an explicit 4 maps to Hint.
        severity: match v["severity"].as_u64() {
            Some(2) => Severity::Warning,
            Some(3) => Severity::Info,
            Some(4) => Severity::Hint,
            _ => Severity::Error,
        },
        message: v["message"].as_str().unwrap_or("").into(),
        raw: v.clone(),
    })
}
