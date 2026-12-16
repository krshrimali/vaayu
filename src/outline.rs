//! Persistent document outline/symbol sidebar (`,lO`), reusing the same
//! special-pane pattern as the file tree and terminal (`Window::outline`).
//! Populated from the same `textDocument/documentSymbol` response
//! `,lo`/`:outline` already requests (see `language.rs`), but read as a
//! hierarchy (via `children`) instead of flattened into a plain list, so
//! nesting depth survives into the sidebar's indentation.
//!
//! Live follow-cursor (highlighting the enclosing symbol as the cursor
//! moves) is done -- see `Editor::ensure_outline_follow`/
//! `Outline::sync_to_line`. Hover preview (`K`, without navigating) is
//! done -- see `Editor::hover_outline_symbol`. Collapse/expand (`h`
//! collapses, `l` expands a collapsed node or jumps if it has no children)
//! and symbol-kind filtering (`f`) are both done: both re-derive the
//! displayed `nodes` from `all_nodes` (`SymbolNode` has no explicit
//! parent/child links, so "descendant of a collapsed node" is inferred
//! from `depth` while walking the flat, depth-sorted list), so they stay a
//! pure view over the last response rather than re-requesting.
//! `flatten` itself only sees the raw LSP response, not buffer text, so it
//! stores each symbol's column as the LSP's raw UTF-16 code unit count;
//! `language.rs`'s response handler corrects it to a char index (the same
//! `utf16_to_col` the transient `:outline` results list already applies)
//! once the buffer's line text is available -- see NEOVIM_PARITY_PLAN.md's
//! progress log.
use crate::editor::Editor;
use crate::key::Key;
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone)]
pub struct SymbolNode {
    pub name: String,
    pub kind: &'static str,
    pub line: usize,
    pub col: usize,
    pub depth: usize,
    /// The symbol's own last line, from `DocumentSymbol.range.end` (its
    /// *full* range, not `selectionRange`, which `line`/`col` are taken
    /// from -- `selectionRange` is just the name's own short span). Used
    /// for "symbol body" context extraction, which needs where the
    /// symbol actually ends; jump-to-symbol only ever needed the start.
    /// Falls back to `line` for a `SymbolInformation`-shaped response
    /// (flat, `location`-only, with no separate full range to read).
    pub end_line: usize,
}

#[derive(Default)]
pub struct Outline {
    pub buffer_path: Option<PathBuf>,
    /// The full, unfiltered symbol list from the last response. `nodes` is
    /// derived from this by `apply_filter` and is what's actually
    /// rendered/navigated -- keeping both means filtering never has to
    /// re-request symbols, and clearing the filter is lossless.
    pub all_nodes: Vec<SymbolNode>,
    pub nodes: Vec<SymbolNode>,
    pub cursor: usize,
    /// A pending g prefix for Vim's gg motion.
    pub pending_g: bool,
    /// First visible node (scroll offset); the sidebar viewport follows the
    /// cursor at render time and is moved directly by the mouse wheel.
    pub top: usize,
    /// `f` cycles through the kinds present in `all_nodes` (plus "all",
    /// i.e. `None`) and re-derives `nodes` to only that kind.
    pub kind_filter: Option<&'static str>,
    /// Identifies a collapsed node by (name, line) -- `SymbolNode` has no
    /// stable id, and this survives a same-content refresh well enough.
    pub collapsed: std::collections::BTreeSet<(String, usize)>,
    /// `/` or `?` typed in the sidebar: the query being typed, searched
    /// as you type (Vim's incsearch). `None` when not typing one.
    pub search_input: Option<String>,
    /// The last confirmed query, which `n`/`N` repeat and the rows
    /// highlight.
    pub search: String,
    /// `/` searches down, `?` up; `n` keeps the direction, `N` flips it.
    pub search_forward: bool,
    /// Where the cursor was when `/` started, restored by Esc.
    pub search_origin: usize,
}

impl Outline {
    /// Replaces the symbol list after a fresh response, keeping the
    /// current kind filter and collapsed set applied.
    pub fn set_nodes(&mut self, nodes: Vec<SymbolNode>) {
        self.all_nodes = nodes;
        self.apply_filter();
    }

    fn key(n: &SymbolNode) -> (String, usize) {
        (n.name.clone(), n.line)
    }

    /// `all_nodes` is a flat, depth-sorted (pre-order) list with no
    /// explicit child links, so "is this node inside a collapsed one" is
    /// inferred by skipping any run of nodes deeper than the nearest
    /// preceding collapsed node, until depth returns to that level or above.
    fn visible_after_collapse(&self) -> Vec<SymbolNode> {
        let mut out = Vec::new();
        let mut skip_below: Option<usize> = None;
        for n in &self.all_nodes {
            if let Some(d) = skip_below {
                if n.depth > d {
                    continue;
                }
                skip_below = None;
            }
            if self.collapsed.contains(&Self::key(n)) {
                skip_below = Some(n.depth);
            }
            out.push(n.clone());
        }
        out
    }

    pub fn has_children(&self, n: &SymbolNode) -> bool {
        self.all_nodes
            .iter()
            .position(|x| Self::key(x) == Self::key(n))
            .and_then(|i| self.all_nodes.get(i + 1))
            .is_some_and(|next| next.depth > n.depth)
    }

    fn apply_filter(&mut self) {
        let base = self.visible_after_collapse();
        self.nodes = match self.kind_filter {
            Some(k) => base.into_iter().filter(|n| n.kind == k).collect(),
            None => base,
        };
        self.cursor = self.cursor.min(self.nodes.len().saturating_sub(1));
        self.top = self.top.min(self.nodes.len().saturating_sub(1));
    }

    /// The query the rows highlight: the one being typed, else the last one.
    pub fn active_query(&self) -> &str {
        self.search_input.as_deref().unwrap_or(&self.search)
    }

    /// The text a row is searched in: what the sidebar shows after the
    /// indent and fold marker, `kind name`.
    pub fn search_text(n: &SymbolNode) -> String {
        format!("{} {}", n.kind, n.name)
    }

    /// Moves the cursor to the next row matching `query`, starting after
    /// `from` (or at it, with `include_from`), wrapping around the end.
    /// `Err` holds the message to show: an invalid pattern or no match.
    pub fn find(
        &mut self,
        query: &str,
        from: usize,
        include_from: bool,
        forward: bool,
        ignorecase: bool,
        smartcase: bool,
    ) -> Result<(), String> {
        if query.is_empty() || self.nodes.is_empty() {
            return Err("No previous search".into());
        }
        let re = search_regex(query, ignorecase, smartcase)?;
        let len = self.nodes.len();
        let from = from.min(len - 1);
        let steps = if include_from { 0..len } else { 1..len + 1 };
        for n in steps {
            let idx = if forward {
                (from + n) % len
            } else {
                (from + len - n % len) % len
            };
            if re
                .is_match(&Self::search_text(&self.nodes[idx]))
                .unwrap_or(false)
            {
                self.cursor = idx;
                return Ok(());
            }
        }
        Err(format!("Pattern not found: {query}"))
    }

    /// `/` (or `?` with `forward` false): starts typing a search query.
    pub fn begin_search(&mut self, forward: bool) {
        self.search_input = Some(String::new());
        self.search_forward = forward;
        self.search_origin = self.cursor;
    }

    /// Clamp the scroll offset so `cursor` is visible within a pane of
    /// `height` rows (called from the render pipeline, which knows the height).
    pub fn ensure_visible(&mut self, height: usize) {
        let height = height.max(1);
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + height {
            self.top = self.cursor + 1 - height;
        }
        let max_top = self.nodes.len().saturating_sub(height);
        self.top = self.top.min(max_top);
    }

    /// Mouse-wheel scroll by `delta` rows within a pane of `height` rows,
    /// keeping `cursor` inside the visible window.
    pub fn scroll(&mut self, delta: isize, height: usize) {
        if self.nodes.is_empty() {
            return;
        }
        let height = height.max(1);
        let max_top = self.nodes.len().saturating_sub(height);
        self.top = (self.top as isize + delta).clamp(0, max_top as isize) as usize;
        let last_visible = (self.top + height - 1).min(self.nodes.len() - 1);
        self.cursor = self.cursor.clamp(self.top, last_visible);
    }

    /// `h`: collapses the node under the cursor, if it has children and
    /// isn't already collapsed. A no-op otherwise (no jump-to-parent --
    /// unlike the file tree, every symbol is always in view already).
    pub fn collapse(&mut self) {
        let Some(cur) = self.nodes.get(self.cursor).cloned() else {
            return;
        };
        if !self.has_children(&cur) {
            return;
        }
        self.collapsed.insert(Self::key(&cur));
        self.apply_filter();
        if let Some(i) = self
            .nodes
            .iter()
            .position(|n| Self::key(n) == Self::key(&cur))
        {
            self.cursor = i;
        }
    }

    /// `l`: expands the node under the cursor if it's collapsed; returns
    /// `false` (so the caller falls back to jump-to-symbol) otherwise.
    pub fn expand(&mut self) -> bool {
        let Some(cur) = self.nodes.get(self.cursor).cloned() else {
            return false;
        };
        let key = Self::key(&cur);
        if !self.collapsed.remove(&key) {
            return false;
        }
        self.apply_filter();
        if let Some(i) = self.nodes.iter().position(|n| Self::key(n) == key) {
            self.cursor = i;
        }
        true
    }

    /// Follow-cursor: moves the sidebar's cursor to the symbol that
    /// encloses `line`, without re-requesting anything. `nodes` has no
    /// end-line/range (only a start position), so "encloses" is
    /// approximated the same way aerial.nvim's simple heuristic does: the
    /// nearest symbol whose start line is `<= line`. That's exact for a
    /// pre-order, depth-sorted symbol list -- a nested function's own
    /// start line is always the closest preceding one for any line inside
    /// it, since its parent's next sibling (if any) only starts after all
    /// of the parent's descendants. A no-op if no symbol starts at or
    /// before `line` (cursor above the first symbol) or the list is empty.
    pub fn sync_to_line(&mut self, line: usize) {
        if let Some(i) = self.nodes.iter().rposition(|n| n.line <= line) {
            self.cursor = i;
        }
    }

    /// Cycles the kind filter forward through the kinds actually present
    /// in `all_nodes`, in first-seen order, wrapping back to "all" (`None`).
    pub fn cycle_kind_filter(&mut self) {
        let mut kinds: Vec<&'static str> = Vec::new();
        for n in &self.all_nodes {
            if !kinds.contains(&n.kind) {
                kinds.push(n.kind);
            }
        }
        if kinds.is_empty() {
            return;
        }
        let next = match self.kind_filter {
            None => kinds.first().copied(),
            Some(k) => match kinds.iter().position(|&x| x == k) {
                Some(i) if i + 1 < kinds.len() => Some(kinds[i + 1]),
                _ => None,
            },
        };
        self.kind_filter = next;
        self.apply_filter();
    }
}

/// LSP `SymbolKind` numeric values (1-indexed) mapped to a short label.
/// The outline's search pattern, read as Vim reads `/` (`\\<`, `\\v`, ...),
/// with `ignorecase`/`smartcase` applied the way buffer search does.
pub fn search_regex(
    query: &str,
    ignorecase: bool,
    smartcase: bool,
) -> Result<fancy_regex::Regex, String> {
    let pattern = crate::vimregex::translate_pattern(query);
    fancy_regex::RegexBuilder::new(&pattern)
        .backtrack_limit(100_000)
        .case_insensitive(ignorecase && !(smartcase && query.chars().any(char::is_uppercase)))
        .build()
        .map_err(|e| e.to_string())
}

fn kind_label(kind: u64) -> &'static str {
    match kind {
        1 => "file",
        2 => "module",
        3 => "namespace",
        4 => "package",
        5 => "class",
        6 => "method",
        7 => "property",
        8 => "field",
        9 => "ctor",
        10 => "enum",
        11 => "interface",
        12 => "fn",
        13 => "var",
        14 => "const",
        15 => "string",
        16 => "number",
        17 => "bool",
        18 => "array",
        19 => "object",
        20 => "key",
        21 => "null",
        22 => "enum member",
        23 => "struct",
        24 => "event",
        25 => "operator",
        26 => "type param",
        _ => "symbol",
    }
}

/// Flattens a `DocumentSymbol[]` (hierarchical, `children`) or
/// `SymbolInformation[]` (flat, `location`) response into depth-tagged
/// nodes, capping depth/count the same way `language.rs`'s `locations()`
/// already bounds its own recursion.
pub fn flatten(value: &Value, depth: usize, out: &mut Vec<SymbolNode>) {
    if depth > 64 || out.len() >= 5000 {
        return;
    }
    let Some(arr) = value.as_array() else {
        return;
    };
    for sym in arr {
        let name = sym["name"].as_str().unwrap_or("?").to_string();
        let kind = kind_label(sym["kind"].as_u64().unwrap_or(0));
        // The symbol's full range (body start..end) -- `DocumentSymbol`'s
        // own `range`, or a flat `SymbolInformation`'s `location.range`.
        // `selectionRange` (just the name's short span) is preferred for
        // `line`/`col` themselves (jump-to-symbol should land on the
        // name, not the body's opening brace/keyword), falling back to
        // the full range for a shape that has no separate selection one.
        let full_range = sym
            .get("range")
            .or_else(|| sym.get("location").and_then(|l| l.get("range")));
        let selection_range = sym.get("selectionRange").or(full_range);
        let (line, col) = selection_range.map_or((0, 0), |r| {
            (
                r["start"]["line"].as_u64().unwrap_or(0) as usize,
                r["start"]["character"].as_u64().unwrap_or(0) as usize,
            )
        });
        let end_line = full_range
            .and_then(|r| r["end"]["line"].as_u64())
            .map_or(line, |l| l as usize);
        out.push(SymbolNode {
            name,
            kind,
            line,
            col,
            depth,
            end_line,
        });
        if let Some(children) = sym.get("children") {
            flatten(children, depth + 1, out);
        }
    }
}

impl Editor {
    pub fn active_outline(&self) -> bool {
        self.windows
            .get(self.active_window)
            .is_some_and(|w| w.outline)
    }

    /// `,lo`/`,lO`: opens a sidebar at 30% of the current pane's width and requests this
    /// buffer's symbols (the response is routed to the sidebar by
    /// `language.rs` checking `active_outline`-style state instead of the
    /// transient results list, since a sidebar pane is now open), or
    /// closes the sidebar if already open.
    pub fn toggle_outline(&mut self) {
        if let Some(idx) = self.windows.iter().position(|w| w.outline) {
            self.active_window = idx;
            self.close_window();
            return;
        }
        self.outline
            .get_or_insert_with(Outline::default)
            .search_input = None;
        let panes = self.windows.len();
        self.split_window(true, false);
        if self.windows.len() <= panes {
            return;
        }
        if let Some(layout) = &mut self.window_layout {
            layout.resize_active(self.active_window, true, -0.2);
        }
        if let Some(w) = self.windows.get_mut(self.active_window) {
            w.outline = true;
        }
        // Seed the selection immediately from the document cursor. The
        // outline pane starts focused, so normal follow-cursor updates are
        // paused until the user returns to the document.
        let cursor_line = self.cursor().0;
        if let Some(outline) = &mut self.outline {
            outline.sync_to_line(cursor_line);
        }
        self.refresh_outline();
    }

    /// Fills the outline sidebar: from the language server when one is
    /// attached, else straight from the tree-sitter tree, so files with a
    /// grammar but no server still get an outline.
    pub fn refresh_outline(&mut self) {
        if !self.clients_for_current().is_empty() {
            self.request_language("outline", None);
            return;
        }
        self.ensure_syntax();
        let Some(syn) = self.syntax.as_ref() else {
            self.set_message("No outline: no language server or grammar for this file");
            return;
        };
        fn walk(
            syn: &crate::syntax::Syntax,
            parent: Option<usize>,
            depth: usize,
            out: &mut Vec<SymbolNode>,
        ) {
            if depth > 32 || out.len() >= 5000 {
                return;
            }
            for s in syn.child_scopes(parent, crate::breadcrumbs::KINDS) {
                let (kind, name) = match s.label.split_once(' ') {
                    Some(("fn", n)) => ("fn", n.to_string()),
                    Some(("method", n)) => ("method", n.to_string()),
                    Some(("struct", n)) => ("struct", n.to_string()),
                    Some(("enum", n)) => ("enum", n.to_string()),
                    Some(("trait", n)) => ("interface", n.to_string()),
                    Some(("interface", n)) => ("interface", n.to_string()),
                    Some(("mod", n)) => ("module", n.to_string()),
                    Some(("class", n)) => ("class", n.to_string()),
                    Some(("impl", n)) => ("impl", n.to_string()),
                    _ => ("object", s.label.clone()),
                };
                out.push(SymbolNode {
                    name,
                    kind,
                    line: s.line,
                    col: 0,
                    depth,
                    end_line: s.end_line,
                });
                walk(syn, Some(s.start), depth + 1, out);
            }
        }
        let mut nodes = Vec::new();
        walk(syn, None, 0, &mut nodes);
        let path = self.buf().path.clone();
        let line = self.cursor().0;
        if let Some(o) = &mut self.outline {
            o.set_nodes(nodes);
            o.buffer_path = path;
            o.sync_to_line(line);
        }
    }

    /// A click on row `row` of the outline pane `pane`: selects that symbol
    /// and jumps to it.
    pub fn outline_click(&mut self, pane: usize, row: usize) {
        if pane != self.active_window {
            self.focus_window(pane);
        }
        let Some(o) = self.outline.as_mut() else {
            return;
        };
        let idx = o.top + row;
        let Some((line, col)) = o.nodes.get(idx).map(|n| (n.line, n.col)) else {
            return;
        };
        o.cursor = idx;
        self.jump_from_outline(line, col);
    }

    /// Per-frame follow-cursor: while the outline sidebar is open but not
    /// itself focused (the user is editing/moving in the buffer pane),
    /// keeps the sidebar's cursor on the symbol enclosing the buffer's
    /// cursor line. Skipped while the outline pane itself has focus, so
    /// manual `j`/`k`/collapse navigation there is never clobbered.
    /// Cheap no-op whenever there's no outline sidebar open at all (the
    /// overwhelmingly common case), so this costs nothing on the hot
    /// per-frame path for buffers that never opened one.
    pub fn ensure_outline_follow(&mut self) {
        if self.outline.is_none() || self.active_outline() {
            return;
        }
        if self.buf().path.as_ref() != self.outline.as_ref().unwrap().buffer_path.as_ref() {
            return;
        }
        let line = self.cursor().0;
        self.outline.as_mut().unwrap().sync_to_line(line);
    }

    /// Fetch document symbols to drive sticky scroll when the current buffer
    /// has *no* tree-sitter grammar (the tree-sitter path is always preferred
    /// when a grammar is available, so this never fires for the common
    /// languages). Throttled to one request per `(buffer, edit)` and gated on
    /// a `documentSymbol`-capable server, so a grammarless buffer with no
    /// server stays silent. The response populates `sticky_symbols` (see the
    /// `"sticky"` arm in `language_result`).
    pub fn ensure_sticky_symbols(&mut self) {
        if !self.config.sticky_scroll || self.zen || self.syntax.is_some() {
            return;
        }
        let bid = self.buf().id;
        let seq = self.buf().edit_seq;
        if self.sticky_symbols_buffer == Some(bid) && self.sticky_symbols_edit_seq == seq {
            return; // cache already fresh for this buffer + revision
        }
        if self.sticky_request == Some((bid, seq)) {
            return; // already requested this exact revision; one in flight
        }
        if self.buf().path.is_none() || !self.has_language_capability("documentSymbolProvider") {
            return;
        }
        self.sticky_request = Some((bid, seq));
        self.request_language("sticky", None);
    }

    /// `K`: hover for the symbol under the outline cursor -- a "preview
    /// without navigating" (Phase 2 item 7's outline "preview" gap),
    /// distinct from `Enter`/`l`/`o`'s actual jump. `request_language`
    /// always reads the position from `self.cursor()`, so this briefly
    /// moves the buffer's real cursor there, fires the request (which
    /// embeds that position in the outgoing JSON synchronously, before
    /// this function returns), and restores it immediately -- the
    /// response arrives later and doesn't depend on where the cursor
    /// ends up, so this never disturbs the user's actual editing
    /// position. A no-op if the outline is showing a different
    /// document than the one currently open (stale after a buffer
    /// switch), so it never hovers the wrong file's position.
    pub fn hover_outline_symbol(&mut self) {
        let Some(o) = &self.outline else { return };
        if o.buffer_path.as_ref() != self.buf().path.as_ref() {
            return;
        }
        let Some((line, col)) = o.nodes.get(o.cursor).map(|n| (n.line, n.col)) else {
            return;
        };
        let saved = self.cursor();
        self.set_cursor(line, col);
        self.request_language("outlineHover", None);
        self.set_cursor(saved.0, saved.1);
    }

    /// Jumps to `line`/`col` in the editing pane the outline was entered
    /// from (`Ctrl-W p`), else the first editing pane -- never the file
    /// tree or another sidebar.
    fn jump_from_outline(&mut self, line: usize, col: usize) {
        let edit = |i: &usize| {
            self.windows
                .get(*i)
                .is_some_and(crate::filetree::is_edit_window)
        };
        let Some(other) = self
            .prev_window
            .filter(edit)
            .or_else(|| (0..self.windows.len()).find(edit))
        else {
            return;
        };
        self.focus_window(other);
        self.push_jump();
        self.set_cursor(line, col);
        self.enter_normal();
        self.store_window();
    }
}

/// A key while a `/` or `?` query is being typed in the sidebar: edits it
/// and moves to the first match as it changes; Enter keeps the match, Esc
/// goes back to where the search started.
fn search_key(ed: &mut Editor, key: Key) {
    let (ic, sc) = (ed.config.ignorecase, ed.config.smartcase);
    let Some(o) = ed.outline.as_mut() else {
        return;
    };
    let Some(mut query) = o.search_input.take() else {
        return;
    };
    match key {
        Key::Esc => {
            o.cursor = o.search_origin;
            return;
        }
        Key::Enter => {
            let query = if query.is_empty() {
                o.search.clone()
            } else {
                query
            };
            let forward = o.search_forward;
            let origin = o.search_origin;
            let result = o.find(&query, origin, false, forward, ic, sc);
            if !query.is_empty() {
                o.search = query.clone();
            }
            if !query.is_empty() {
                ed.hl_search = true;
            }
            match result {
                Ok(()) => ed.set_message(format!("{}{query}", if forward { '/' } else { '?' })),
                Err(e) => {
                    if let Some(o) = ed.outline.as_mut() {
                        o.cursor = origin;
                    }
                    ed.set_message(e);
                }
            }
            return;
        }
        Key::Backspace => {
            if query.pop().is_none() {
                // Vim: Backspace on an empty query leaves the search.
                o.cursor = o.search_origin;
                return;
            }
        }
        Key::Ctrl('u') => query.clear(),
        Key::Ctrl('w') => {
            let trimmed = query.trim_end_matches(char::is_whitespace);
            let keep = trimmed
                .char_indices()
                .rev()
                .find(|(_, c)| !c.is_alphanumeric() && *c != '_')
                .map_or(0, |(i, c)| i + c.len_utf8());
            query.truncate(keep);
        }
        Key::Char(c) | Key::Literal(c) => query.push(c),
        _ => {}
    }
    // Incsearch: the cursor follows the first match from where `/` started,
    // and returns there while nothing matches.
    let (origin, forward) = (o.search_origin, o.search_forward);
    if query.is_empty() || o.find(&query, origin, false, forward, ic, sc).is_err() {
        o.cursor = origin;
    }
    o.search_input = Some(query);
}

pub fn handle_key(ed: &mut Editor, key: Key) {
    if ed
        .outline
        .as_ref()
        .is_some_and(|o| o.search_input.is_some())
    {
        search_key(ed, key);
        return;
    }
    if ed.outline.as_ref().is_some_and(|o| o.pending_g) {
        if let Some(o) = &mut ed.outline {
            o.pending_g = false;
            if key == Key::Char('g') {
                o.cursor = 0;
                return;
            }
        }
    }
    match key {
        Key::Ctrl('q') => {
            let Some(outline) = ed.outline.as_ref() else {
                return;
            };
            let Some(path) = outline.buffer_path.clone() else {
                ed.set_message("Outline has no file locations to send to quickfix");
                return;
            };
            let entries = outline
                .nodes
                .iter()
                .map(|n| {
                    crate::results::Entry::location(
                        path.clone(),
                        n.line,
                        n.col,
                        format!("{} {}", n.kind, n.name),
                    )
                })
                .collect();
            let mut results = crate::results::Results::new("Document outline", entries);
            results.quickfix = true;
            ed.set_quickfix_list(results.clone());
            ed.show_results(results);
        }
        Key::Char('j') | Key::Down => {
            if let Some(o) = &mut ed.outline {
                if !o.nodes.is_empty() {
                    o.cursor = (o.cursor + 1).min(o.nodes.len() - 1);
                }
            }
        }
        Key::Char('k') | Key::Up => {
            if let Some(o) = &mut ed.outline {
                o.cursor = o.cursor.saturating_sub(1);
            }
        }
        Key::Home => {
            if let Some(o) = &mut ed.outline {
                o.cursor = 0;
            }
        }
        Key::Char('g') => {
            if let Some(o) = &mut ed.outline {
                o.pending_g = true;
            }
        }
        Key::Char('0') | Key::Char('^') => {
            if let Some(o) = &mut ed.outline {
                o.cursor = 0;
            }
        }
        Key::End | Key::Char('$') | Key::Char('G') => {
            if let Some(o) = &mut ed.outline {
                o.cursor = o.nodes.len().saturating_sub(1);
            }
        }
        Key::Ctrl('d') | Key::Ctrl('u') => {
            let page = ed.screen_rows.saturating_sub(4).max(2) / 2;
            let down = key == Key::Ctrl('d');
            if let Some(o) = &mut ed.outline {
                if !o.nodes.is_empty() {
                    if down {
                        o.cursor = o.cursor.saturating_add(page).min(o.nodes.len() - 1);
                    } else {
                        o.cursor = o.cursor.saturating_sub(page);
                    }
                }
            }
        }
        Key::Ctrl('f') | Key::PageDown | Key::Ctrl('b') | Key::PageUp => {
            let page = ed.screen_rows.saturating_sub(4).max(2);
            let down = matches!(key, Key::Ctrl('f') | Key::PageDown);
            if let Some(o) = &mut ed.outline {
                if !o.nodes.is_empty() {
                    if down {
                        o.cursor = o.cursor.saturating_add(page).min(o.nodes.len() - 1);
                    } else {
                        o.cursor = o.cursor.saturating_sub(page);
                    }
                }
            }
        }
        Key::Char('l') => {
            let expanded = ed.outline.as_mut().is_some_and(Outline::expand);
            if expanded {
                return;
            }
            let target = ed
                .outline
                .as_ref()
                .and_then(|o| o.nodes.get(o.cursor))
                .map(|n| (n.line, n.col));
            if let Some((line, col)) = target {
                ed.jump_from_outline(line, col);
            }
        }
        Key::Char('h') => {
            if let Some(o) = &mut ed.outline {
                o.collapse();
            }
        }
        Key::Enter | Key::Char('o') => {
            let target = ed
                .outline
                .as_ref()
                .and_then(|o| o.nodes.get(o.cursor))
                .map(|n| (n.line, n.col));
            if let Some((line, col)) = target {
                ed.jump_from_outline(line, col);
            }
        }
        Key::Char('R') => ed.refresh_outline(),
        Key::Char('K') => ed.hover_outline_symbol(),
        Key::Char('f') => {
            let label = ed.outline.as_mut().map(|o| {
                o.cycle_kind_filter();
                o.kind_filter.unwrap_or("all")
            });
            if let Some(label) = label {
                ed.set_message(format!("Outline filter: {label}"));
            }
        }
        Key::Char('/') | Key::Char('?') => {
            if let Some(o) = &mut ed.outline {
                o.begin_search(key == Key::Char('/'));
            }
        }
        Key::Char('n') | Key::Char('N') => {
            let (ic, sc) = (ed.config.ignorecase, ed.config.smartcase);
            let result = ed.outline.as_mut().map(|o| {
                let forward = o.search_forward == (key == Key::Char('n'));
                let query = o.search.clone();
                let from = o.cursor;
                o.find(&query, from, false, forward, ic, sc)
                    .map(|()| format!("{}{query}", if forward { '/' } else { '?' }))
            });
            if matches!(result, Some(Ok(_))) {
                ed.hl_search = true;
            }
            match result {
                Some(Ok(msg)) => ed.set_message(msg),
                Some(Err(e)) => ed.set_message(e),
                None => {}
            }
        }
        Key::Char(':') => ed.enter_command(crate::mode::CommandKind::Ex),
        Key::Char('q') | Key::Esc => ed.toggle_outline(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattens_nested_document_symbols_with_depth() {
        let v = serde_json::json!([
            {"name":"Foo","kind":5,"range":{"start":{"line":0,"character":0}},
             "children":[
                {"name":"bar","kind":6,"range":{"start":{"line":1,"character":4}}}
             ]},
            {"name":"top_fn","kind":12,"range":{"start":{"line":10,"character":0}}}
        ]);
        let mut nodes = Vec::new();
        flatten(&v, 0, &mut nodes);
        assert_eq!(nodes.len(), 3);
        assert_eq!(
            (nodes[0].name.as_str(), nodes[0].kind, nodes[0].depth),
            ("Foo", "class", 0)
        );
        assert_eq!(
            (nodes[1].name.as_str(), nodes[1].kind, nodes[1].depth),
            ("bar", "method", 1)
        );
        assert_eq!(
            (nodes[2].name.as_str(), nodes[2].depth, nodes[2].line),
            ("top_fn", 0, 10)
        );
    }

    #[test]
    fn flatten_reads_end_line_from_the_full_range_not_selection_range() {
        let v = serde_json::json!([
            {"name":"foo","kind":12,
             "selectionRange":{"start":{"line":5,"character":3},"end":{"line":5,"character":6}},
             "range":{"start":{"line":5,"character":0},"end":{"line":9,"character":1}}}
        ]);
        let mut nodes = Vec::new();
        flatten(&v, 0, &mut nodes);
        assert_eq!(nodes.len(), 1);
        // line/col come from selectionRange (the name's own short span).
        assert_eq!((nodes[0].line, nodes[0].col), (5, 3));
        // end_line comes from the *full* range, not selectionRange.
        assert_eq!(nodes[0].end_line, 9);
    }

    #[test]
    fn flatten_end_line_falls_back_to_line_when_no_end_is_present() {
        let v = serde_json::json!([
            {"name":"legacy_fn","kind":12,"range":{"start":{"line":3,"character":2}}}
        ]);
        let mut nodes = Vec::new();
        flatten(&v, 0, &mut nodes);
        assert_eq!(nodes[0].line, 3);
        assert_eq!(nodes[0].end_line, 3);
    }

    #[test]
    fn flattens_flat_symbol_information() {
        let v = serde_json::json!([
            {"name":"legacy_fn","kind":12,"location":{"range":{"start":{"line":3,"character":2}}}}
        ]);
        let mut nodes = Vec::new();
        flatten(&v, 0, &mut nodes);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].line, 3);
        assert_eq!(nodes[0].col, 2);
    }

    #[test]
    fn caps_depth_and_count() {
        let mut v =
            serde_json::json!({"name":"leaf","kind":12,"range":{"start":{"line":0,"character":0}}});
        for _ in 0..100 {
            v = serde_json::json!([{"name":"wrap","kind":5,"range":{"start":{"line":0,"character":0}},"children":[v]}]);
        }
        let mut nodes = Vec::new();
        flatten(&v, 0, &mut nodes);
        assert!(
            nodes.len() <= 65,
            "depth cap should stop recursion well short of 100 levels"
        );
    }

    fn node(name: &str, kind: &'static str, line: usize) -> SymbolNode {
        node_at(name, kind, line, 0)
    }

    fn node_at(name: &str, kind: &'static str, line: usize, depth: usize) -> SymbolNode {
        SymbolNode {
            name: name.into(),
            kind,
            line,
            col: 0,
            depth,
            end_line: line,
        }
    }

    #[test]
    fn cycle_kind_filter_narrows_then_wraps_back_to_all() {
        let mut o = Outline::default();
        o.set_nodes(vec![
            node("Foo", "class", 0),
            node("bar", "method", 1),
            node("baz", "method", 2),
            node("x", "var", 3),
        ]);
        assert_eq!(o.nodes.len(), 4, "no filter yet -- everything shows");

        o.cycle_kind_filter(); // first kind seen: "class"
        assert_eq!(o.kind_filter, Some("class"));
        assert_eq!(o.nodes.len(), 1);
        assert_eq!(o.nodes[0].name, "Foo");

        o.cycle_kind_filter(); // "method"
        assert_eq!(o.kind_filter, Some("method"));
        let names: Vec<_> = o.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["bar", "baz"]);

        o.cycle_kind_filter(); // "var"
        assert_eq!(o.kind_filter, Some("var"));
        assert_eq!(o.nodes.len(), 1);

        o.cycle_kind_filter(); // wraps back to "all"
        assert_eq!(o.kind_filter, None);
        assert_eq!(o.nodes.len(), 4);
    }

    #[test]
    fn set_nodes_reapplies_the_current_filter_to_a_fresh_response() {
        let mut o = Outline::default();
        o.set_nodes(vec![node("a", "fn", 0), node("b", "var", 1)]);
        o.cycle_kind_filter(); // "fn"
        assert_eq!(o.nodes.len(), 1);
        // A refresh (`R`) with a different symbol set must keep the filter.
        o.set_nodes(vec![
            node("c", "fn", 0),
            node("d", "fn", 1),
            node("e", "var", 2),
        ]);
        assert_eq!(o.kind_filter, Some("fn"));
        let names: Vec<_> = o.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["c", "d"]);
    }

    #[test]
    fn collapse_hides_descendants_and_expand_restores_them() {
        let mut o = Outline::default();
        // Foo (depth 0)
        //   bar (depth 1)
        //     baz (depth 2)
        // Sibling (depth 0)
        o.set_nodes(vec![
            node_at("Foo", "class", 0, 0),
            node_at("bar", "method", 1, 1),
            node_at("baz", "method", 2, 2),
            node_at("Sibling", "class", 3, 0),
        ]);
        assert_eq!(o.nodes.len(), 4);
        o.cursor = 0; // on Foo
        o.collapse();
        let names: Vec<_> = o.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Foo", "Sibling"],
            "collapsing Foo should hide bar and baz but not Sibling"
        );
        assert_eq!(o.cursor, 0, "cursor should stay on Foo after collapsing");

        o.cursor = 1; // Sibling, a leaf with no children
        assert!(
            !o.expand(),
            "l on a leaf (Sibling) with no children is not an expand"
        );
        o.cursor = 0; // back on Foo, which is now collapsed
        assert!(o.expand(), "l on a collapsed node should expand it");
        let names: Vec<_> = o.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["Foo", "bar", "baz", "Sibling"]);
    }

    #[test]
    fn sync_to_line_selects_the_nearest_preceding_symbol() {
        let mut o = Outline::default();
        // Foo (line 0)
        //   bar (line 2)
        // top_fn (line 10)
        o.set_nodes(vec![
            node_at("Foo", "class", 0, 0),
            node_at("bar", "method", 2, 1),
            node_at("top_fn", "fn", 10, 0),
        ]);
        o.sync_to_line(3); // inside bar's body
        assert_eq!(o.nodes[o.cursor].name, "bar");
        o.sync_to_line(1); // inside Foo but above bar
        assert_eq!(o.nodes[o.cursor].name, "Foo");
        o.sync_to_line(20); // past every symbol, still inside top_fn
        assert_eq!(o.nodes[o.cursor].name, "top_fn");
    }

    #[test]
    fn sync_to_line_is_a_noop_above_every_symbol() {
        let mut o = Outline::default();
        o.set_nodes(vec![node_at("Foo", "class", 5, 0)]);
        o.cursor = 0;
        o.sync_to_line(0); // above the first symbol's start line
        assert_eq!(
            o.cursor, 0,
            "nothing precedes line 0, so cursor is untouched"
        );
    }

    #[test]
    fn collapse_is_a_noop_on_a_leaf_node() {
        let mut o = Outline::default();
        o.set_nodes(vec![node("leaf", "fn", 0)]);
        o.collapse();
        assert_eq!(
            o.nodes.len(),
            1,
            "collapsing a childless node changes nothing"
        );
        assert!(o.collapsed.is_empty());
    }
}
