//! One searchable, selectable result model for every producer and quickfix.
use crate::{
    editor::{Editor, ResumeTarget},
    key::Key,
    mode::Mode,
};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: Option<PathBuf>,
    pub buffer_id: Option<u64>,
    pub line: usize,
    pub col: usize,
    pub text: String,
    pub detail: String,
    pub note_id: Option<u64>,
    pub action: Option<serde_json::Value>,
    /// When `path` is set but the row's own `text` is already a
    /// complete, self-describing label (a git-status file row's `"M
    /// src/foo.rs"`, say), this skips `display`'s usual `path:line:col`
    /// prefix -- which would otherwise both duplicate the path already
    /// in `text` and read like a location entry that isn't one. `path`
    /// itself is kept either way, since `preview_rows`/`,P`/anything
    /// else that reads it directly for the *file*, not the display
    /// string, still needs it.
    pub no_path_prefix: bool,
}
impl Entry {
    pub fn location(path: PathBuf, line: usize, col: usize, text: impl Into<String>) -> Self {
        Self {
            path: Some(path),
            buffer_id: None,
            line,
            col,
            text: text.into(),
            detail: String::new(),
            note_id: None,
            action: None,
            no_path_prefix: false,
        }
    }
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            path: None,
            buffer_id: None,
            line: 0,
            col: 0,
            text: text.into(),
            detail: String::new(),
            note_id: None,
            action: None,
            no_path_prefix: false,
        }
    }
    pub fn display(&self, root: &std::path::Path) -> String {
        match &self.path {
            Some(p) if !self.no_path_prefix => format!(
                "{}:{}:{}  {}",
                p.strip_prefix(root).unwrap_or(p).display(),
                self.line + 1,
                self.col + 1,
                self.text
            ),
            _ => self.text.clone(),
        }
    }
    pub fn export(&self, root: &std::path::Path) -> String {
        let mut text = self.display(root);
        if !self.detail.is_empty() && self.detail != self.text {
            text.push('\n');
            text.push_str(&self.detail);
        }
        text
    }
}
/// How many lines of context `preview_rows` shows above the current
/// entry's own line, before any `preview_scroll` adjustment -- shared
/// with `max_preview_scroll` (see its own doc comment for why the two
/// must agree) instead of two call sites each hardcoding the same `1`.
pub const PREVIEW_CONTEXT_BEFORE: usize = 1;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultsPending {
    Delete,
    G(usize),
    /// `Ctrl-W` was pressed: `v` / `s` next open the list in a split.
    Window,
}
#[derive(Clone, Debug)]
pub struct Results {
    pub title: String,
    pub entries: Vec<Entry>,
    pub cursor: usize,
    pub selected: BTreeSet<usize>,
    pub query: String,
    pub search_input: Option<bool>,
    pub search_forward: bool,
    pub quickfix: bool,
    pub live: bool,
    /// `Ctrl-f`, only meaningful while `live`: ripgrep `-F` (treat the
    /// query as a literal string, not a regex) -- toggled from the query
    /// bar so a query containing regex metacharacters (`.`, `(`, `[`, ...)
    /// can be searched for literally without escaping.
    pub grep_fixed: bool,
    /// Which paths a `live` grep searches, relative to `project_root` --
    /// `["."]` (the default `Editor::open_grep` uses) for the whole
    /// project, or specific file paths for a buffer-scoped grep
    /// (`,fb`/`,fB`, see `Editor::open_grep_scoped`).
    pub grep_paths: Vec<String>,
    pub busy: bool,
    pub error: Option<String>,
    /// `p` toggles a file-content preview pane (for entries with a path)
    /// in place of the plain `detail`/`text` area.
    pub preview: bool,
    /// `w`, only meaningful while `preview` is on: long source lines wrap
    /// into extra preview rows instead of being clipped to one row each.
    pub preview_wrap: bool,
    /// Ctrl-e/Ctrl-y adjust this while `preview` is on, scrolling the
    /// preview window down/up without moving the list cursor. Reset to 0
    /// on every cursor move so it never carries over to an unrelated entry.
    pub preview_scroll: usize,
    /// The full, unfiltered list from the last producer call. `entries`
    /// (what's actually rendered/navigated) is re-derived from this by
    /// `apply_filter` -- the same `all_nodes`/`nodes` split
    /// `outline::Outline` already established, so every existing reader
    /// of `entries` throughout the codebase keeps working unchanged: it
    /// just sees a possibly-narrower list, with no call site needing to
    /// know filtering exists.
    pub all_entries: Vec<Entry>,
    /// `f` toggles editing this (case-insensitive substring against an
    /// entry's text/detail) -- including for a `live` list: a fresh
    /// batch of grep-as-you-type results is written into `all_entries`
    /// (see `Editor::poll_jobs`), then re-derived through `apply_filter`
    /// the same as any other producer's results, so this narrower
    /// substring filter keeps working across every new ripgrep query
    /// instead of only filtering whatever the last one happened to be.
    pub filter: String,
    pub filter_input: bool,
    /// Cursor + Insert/Normal sub-mode for whichever of `query`
    /// (`search_input`) or `filter` (`filter_input`) is currently being
    /// edited -- the two are mutually exclusive, so one field covers
    /// both. See `crate::queryline`.
    pub qcursor: crate::queryline::QueryCursor,
    /// Set only by `Editor::open_git_status`, the same "which specific
    /// producer is this" flag `quickfix`/`live` already establish --
    /// gates the `s`/`u`/`D`/`c`/`C`/`r` git-workspace keys in
    /// `results::handle` so they don't activate for and don't collide
    /// with any other Results list's own key meanings for those letters.
    pub git_status: bool,
    /// Set only by `Editor::test_output`: the test runner's output pane,
    /// which `Editor::poll_tests` keeps appending to while a run streams.
    pub test_output: bool,
    pub task_list: bool,
    pub tour_list: bool,
    pub show_help: bool,
    pub help_scroll: usize,
    pub pending: Option<ResultsPending>,
    pub delete_prompt: Option<crate::task_tracker::TaskDeletePrompt>,
    /// Set on the review lists (comments, reviews, agent runs/output),
    /// which have their own keys.
    pub review: Option<crate::notes::ReviewList>,
    /// A plain chooser (AI prompts, agent sessions, context kinds): Enter
    /// picks an entry; multi-select, quickfix, splits and the review agent
    /// keys do not apply and are neither offered nor shown.
    pub menu: bool,
    /// Give the selected entry's `detail` as many rows as it needs (up to
    /// half the list), like task and review lists do. `:worktrees` uses it
    /// for each worktree's full description.
    pub tall_detail: bool,
}
impl Results {
    pub fn new(title: impl Into<String>, entries: Vec<Entry>) -> Self {
        Self {
            title: title.into(),
            all_entries: entries.clone(),
            entries,
            cursor: 0,
            selected: BTreeSet::new(),
            query: String::new(),
            search_input: None,
            search_forward: true,
            quickfix: false,
            live: false,
            grep_fixed: false,
            grep_paths: vec![".".to_string()],
            busy: false,
            error: None,
            preview: false,
            preview_wrap: false,
            preview_scroll: 0,
            filter: String::new(),
            filter_input: false,
            qcursor: crate::queryline::QueryCursor::default(),
            git_status: false,
            test_output: false,
            task_list: false,
            tour_list: false,
            show_help: false,
            help_scroll: 0,
            pending: None,
            delete_prompt: None,
            review: None,
            menu: false,
            tall_detail: false,
        }
    }
    pub fn is_task_list(&self) -> bool {
        self.task_list
            || self
                .all_entries
                .iter()
                .any(|e| crate::task_tracker::TaskTarget::from_result(e).is_some())
    }
    pub fn help_entries(&self, leader: &str) -> Vec<(String, String)> {
        let mut entries = Vec::new();
        if self.tour_list {
            entries.extend(
                [
                    ("n", "Create a tour with the configured AI agent"),
                    ("e", "Edit the selected tour definition"),
                    ("r", "Start the selected tour from step one"),
                    ("R", "Refresh tours"),
                    ("K", "Start / resume with lesson focused"),
                ]
                .map(|(k, d)| (k.to_string(), d.to_string())),
            );
        }
        if self.is_task_list() {
            entries.extend(
                [
                    ("D", "Mark the current task done (saved immediately)"),
                    ("O", "Mark the current task open (saved immediately)"),
                    ("dd", "Delete the current entry after a yes/no confirmation"),
                    (":tasknotes", "Browse activity notes"),
                    (":comments", "Browse private review notes attached to files"),
                ]
                .map(|(k, d)| (k.to_string(), d.to_string())),
            );
        }
        if self.git_status {
            entries.extend(
                [
                    ("s / u", "Stage / unstage the current file"),
                    ("D", "Prompt to discard changes to the current file"),
                    ("c / C", "Commit / amend"),
                    ("r", "Refresh Git status"),
                ]
                .map(|(k, d)| (k.to_string(), d.to_string())),
            );
        }
        match &self.review {
            Some(crate::notes::ReviewList::Comments { .. }) => entries.extend(
                [
                    ("Enter", "Go to the comment's code"),
                    ("e", "Edit the comment"),
                    ("r", "Reply to the comment"),
                    (
                        "R",
                        "Resolve / reopen selected or current comments (saved at once)",
                    ),
                    ("d", "Delete selected or current comments (asks first)"),
                    ("m", "Move: go to the code, then ,rm on the new lines"),
                    ("o", "Show open → needs attention → resolved → all"),
                    ("A", "Send selected or current comments to the review agent"),
                    ("s", "Reviews in this folder"),
                    ("Ctrl-r", "Reload changes from other sessions"),
                ]
                .map(|(k, d)| (k.to_string(), d.to_string())),
            ),
            Some(crate::notes::ReviewList::Reviews { .. }) => entries.extend(
                [
                    ("Enter", "Switch to the review and list its comments"),
                    ("n", "Start a new review (:reviewnew [--base REV] title)"),
                    ("r", "Rename the review under the cursor"),
                    ("c", "Close / reopen the review under the cursor"),
                    ("D", "Delete the review and its agent runs (asks first)"),
                ]
                .map(|(k, d)| (k.to_string(), d.to_string())),
            ),
            Some(crate::notes::ReviewList::AgentOutput) => entries.extend(
                [
                    ("Enter", "Go to the comment or finding"),
                    ("c", "Turn the finding under the cursor into a comment"),
                ]
                .map(|(k, d)| (k.to_string(), d.to_string())),
            ),
            Some(crate::notes::ReviewList::Runs) => {
                entries.push(("Enter".to_string(), "Open the run's output".to_string()))
            }
            None => {}
        }
        entries.extend(
            [
                ("?", "Show this keymap help"),
                ("q / Esc", "Close the list and return to editing"),
                ("j / k, arrows", "Move down / up (also Ctrl-n / Ctrl-p)"),
                ("Ctrl-d / Ctrl-u", "Page down / up (also PageDown / PageUp)"),
                ("g / G", "First / last entry"),
                ("Enter", "Open the current entry or run its action"),
                ("Ctrl-v / Ctrl-x", "Open in a vertical / horizontal split"),
                (
                    "Ctrl-W v / Ctrl-W s",
                    "Open this list as a read-only buffer in a vertical / horizontal split",
                ),
                ("Ctrl-t", "Open in a new tab"),
                ("/ / g?", "Search forward / backward; Enter submits"),
                ("n / N", "Repeat the search / reverse its direction"),
                ("f", "Filter by text or detail; Enter keeps the filter"),
                ("Tab / Space", "Toggle selection and move to the next entry"),
                ("a", "Select all / none"),
                ("y / Y", "Copy selected/current entries / all entries"),
                ("p", "Toggle file preview"),
                ("w", "Toggle wrapping in file preview"),
                ("Ctrl-e / Ctrl-y", "Scroll file preview down / up"),
                ("P", "Copy a permalink for the current source entry"),
                ("A", "Run a review on selected/current entries"),
                ("Ctrl-Q", "Send the list or selected entries to quickfix"),
                (":", "Enter an Ex command"),
            ]
            .map(|(k, d)| (k.to_string(), d.to_string())),
        );
        if self.live {
            entries.extend(
                [
                    ("i", "Edit the live grep query"),
                    ("Ctrl-f", "In the grep query: toggle literal matching"),
                    ("Up / Down", "In the grep query: browse query history"),
                ]
                .map(|(k, d)| (k.to_string(), d.to_string())),
            );
        }
        entries.push((
            leader.to_string(),
            "Start a leader keymap (see :keymaps)".into(),
        ));
        entries
    }
    fn begin_search(&mut self, forward: bool) {
        self.query.clear();
        self.qcursor = crate::queryline::QueryCursor::default();
        self.search_input = Some(forward);
    }
    /// Re-derives the displayed `entries` from `all_entries` by
    /// case-insensitive substring match against `filter` (empty shows
    /// everything), clamping `cursor` and dropping `selected` outright --
    /// indices into the old, differently-sized `entries` can't be
    /// trusted to still mean the same thing after the list is narrowed
    /// or widened, the same invariant `Outline::apply_filter` already
    /// preserves for its own kind-filter.
    pub fn apply_filter(&mut self) {
        self.entries = if self.filter.is_empty() {
            self.all_entries.clone()
        } else {
            let needle = self.filter.to_lowercase();
            self.all_entries
                .iter()
                .filter(|e| {
                    e.text.to_lowercase().contains(&needle)
                        || e.detail.to_lowercase().contains(&needle)
                })
                .cloned()
                .collect()
        };
        self.cursor = self.cursor.min(self.entries.len().saturating_sub(1));
        self.selected.clear();
        self.preview_scroll = 0;
    }
    /// `apply_filter` for a list rebuilt in place: keeps the cursor on the
    /// same entry and keeps the selection when the filter is empty.
    pub fn apply_filter_keep_cursor(&mut self) {
        if self.filter.is_empty() {
            return;
        }
        let current = self.entries.get(self.cursor).and_then(|e| e.note_id);
        self.apply_filter();
        if let Some(id) = current {
            if let Some(i) = self.entries.iter().position(|e| e.note_id == Some(id)) {
                self.cursor = i;
            }
        }
    }
    /// Moves the list cursor, resetting any preview scroll -- a scroll
    /// offset from one entry's preview should never leak into another's.
    pub fn move_cursor(&mut self, new: usize) {
        self.cursor = new;
        self.preview_scroll = 0;
    }
    pub fn find(&mut self, forward: bool, ignorecase: bool, smartcase: bool) -> bool {
        if self.entries.is_empty() || self.query.is_empty() {
            return false;
        }
        let pattern = crate::vimregex::translate_pattern(&self.query);
        let re = match fancy_regex::RegexBuilder::new(&pattern)
            .backtrack_limit(100_000)
            // Match `search::compile`: each entry is searched as a two-line
            // "display\ndetail" blob, so without multi_line `^`/`$` would
            // anchor to the whole blob rather than either line.
            .multi_line(true)
            .crlf(true)
            .case_insensitive(
                ignorecase && !(smartcase && self.query.chars().any(char::is_uppercase)),
            )
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                self.error = Some(e.to_string());
                return false;
            }
        };
        for n in 1..=self.entries.len() {
            let idx = if forward {
                (self.cursor + n) % self.entries.len()
            } else {
                (self.cursor + self.entries.len() - n) % self.entries.len()
            };
            let e = &self.entries[idx];
            let matched = re.is_match(&format!(
                "{}\n{}",
                e.display(std::path::Path::new("")),
                e.detail
            ));
            let matched = match matched {
                Ok(v) => v,
                Err(e) => {
                    self.error = Some(e.to_string());
                    return false;
                }
            };
            if matched {
                self.cursor = idx;
                self.error = None;
                return true;
            }
        }
        self.error = Some("Pattern not found".into());
        false
    }
    pub fn export(&self, all: bool, root: &std::path::Path) -> String {
        self.entries
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                all || self.selected.contains(i) || (self.selected.is_empty() && *i == self.cursor)
            })
            .map(|(_, e)| e.export(root))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
    /// Builds the rows for the file-content preview pane: up to `rows`
    /// terminal rows, starting `context_before` lines above the current
    /// entry's line (further adjusted by `preview_scroll`), each optionally
    /// wrapped to `width` columns. `source` is the target file's lines,
    /// already resolved by the caller (open buffer or disk). Pure and
    /// terminal-independent so it's unit-testable without a real screen;
    /// `render.rs` only turns the result into painted rows. Returns `None`
    /// when preview is off or the current entry has no path (nothing to
    /// preview -- the caller falls back to the plain `detail`/`text` area).
    /// The largest `preview_scroll` value that still shows at least the
    /// source's own last line -- scrolling any further just shows blank
    /// space, forever, since nothing clamps `preview_scroll` itself and
    /// nothing marks "you've reached the end" the way the main buffer's
    /// own viewport does at EOF. `context_before` must match whatever
    /// `preview_rows` is actually called with (`PREVIEW_CONTEXT_BEFORE`)
    /// for this to bound the exact same window it computes.
    pub fn max_preview_scroll(&self, source_len: usize, context_before: usize) -> usize {
        let Some(e) = self.entries.get(self.cursor) else {
            return 0;
        };
        let base = e.line.saturating_sub(context_before);
        source_len.saturating_sub(1).saturating_sub(base)
    }
    pub fn preview_rows(
        &self,
        source: &[String],
        rows: usize,
        width: usize,
        context_before: usize,
    ) -> Option<Vec<PreviewRow>> {
        if !self.preview {
            return None;
        }
        let e = self.entries.get(self.cursor)?;
        e.path.as_ref()?;
        let start = e.line.saturating_sub(context_before) + self.preview_scroll;
        let mut out = Vec::new();
        let mut line_no = start;
        while out.len() < rows && line_no < source.len() {
            let is_match = line_no == e.line;
            let chunks = if self.preview_wrap {
                wrap_chunks(&source[line_no], width)
            } else {
                vec![source[line_no].clone()]
            };
            for c in chunks {
                if out.len() >= rows {
                    break;
                }
                out.push(PreviewRow { text: c, is_match });
            }
            line_no += 1;
        }
        Some(out)
    }
}
/// One ready-to-paint row of `Results::preview_rows` output: its text
/// (already wrapped if requested) and whether it belongs to the entry's
/// own matched source line, for highlighting.
pub struct PreviewRow {
    pub text: String,
    pub is_match: bool,
}
/// The number of lines worth scrolling a preview to, treating a lone
/// trailing empty entry as not real content: `Buffer`/`ropey` (and
/// `preview_source_lines`, which reads through either) count a
/// trailing newline as an extra final empty line, which is correct for
/// editing but would otherwise let a preview's max scroll land one line
/// past what the file visually looks like it has, ending on a blank
/// row instead of the file's actual last line.
pub(crate) fn content_line_count(lines: &[String]) -> usize {
    match lines.last() {
        Some(l) if l.is_empty() && lines.len() > 1 => lines.len() - 1,
        _ => lines.len(),
    }
}
fn wrap_chunks(s: &str, width: usize) -> Vec<String> {
    if width == 0 || s.is_empty() {
        return vec![s.to_string()];
    }
    s.chars()
        .collect::<Vec<_>>()
        .chunks(width)
        .map(|c| c.iter().collect())
        .collect()
}

/// List keys the query/filter field's Normal sub-mode hands back
/// (`j`/`k`/`G`, `gg` as Home, Ctrl-d/u): they move the list cursor, as
/// they do with the field closed. Returns whether `key` was one.
fn query_list_motion(ed: &mut Editor, key: Key) -> bool {
    let half = ed.screen_rows / 2;
    let Some(r) = ed.results.as_mut() else {
        return false;
    };
    if r.qcursor.insert {
        return false;
    }
    let last = r.entries.len().saturating_sub(1);
    let next = match key {
        Key::Char('j') => (r.cursor + 1).min(last),
        Key::Char('k') => r.cursor.saturating_sub(1),
        Key::Char('G') => last,
        Key::Home => 0,
        Key::Ctrl('d') => (r.cursor + half).min(last),
        Key::Ctrl('u') => r.cursor.saturating_sub(half),
        _ => return false,
    };
    r.move_cursor(next);
    true
}

pub fn handle(ed: &mut Editor, key: Key) {
    if ed.results.is_none() {
        ed.enter_normal();
        return;
    }
    if ed.results.as_ref().unwrap().delete_prompt.is_some() {
        match key {
            Key::Char('y') | Key::Char('Y') => ed.task_delete_confirm(),
            Key::Char('n') | Key::Char('N') | Key::Esc | Key::Char('q') => {
                ed.results.as_mut().unwrap().delete_prompt = None;
                ed.set_message("Deletion cancelled");
            }
            _ => {}
        }
        return;
    }
    if ed.results.as_ref().unwrap().show_help {
        let page = ed.screen_rows.saturating_sub(4).max(1);
        let max = ed
            .results
            .as_ref()
            .unwrap()
            .help_entries(&ed.config.leader)
            .len()
            .saturating_sub(page);
        let r = ed.results.as_mut().unwrap();
        match key {
            Key::Char('j') | Key::Down | Key::Ctrl('n') => {
                r.help_scroll = (r.help_scroll + 1).min(max)
            }
            Key::Char('k') | Key::Up | Key::Ctrl('p') => {
                r.help_scroll = r.help_scroll.saturating_sub(1)
            }
            Key::Ctrl('d') | Key::PageDown => r.help_scroll = (r.help_scroll + page / 2).min(max),
            Key::Ctrl('u') | Key::PageUp => r.help_scroll = r.help_scroll.saturating_sub(page / 2),
            Key::Char('g') => r.help_scroll = 0,
            Key::Char('G') => r.help_scroll = max,
            _ => r.show_help = false,
        }
        return;
    }
    let pending = ed.results.as_mut().unwrap().pending.take();
    if let Some(ResultsPending::G(cursor)) = pending {
        if key == Key::Char('?') {
            let r = ed.results.as_mut().unwrap();
            r.move_cursor(cursor.min(r.entries.len().saturating_sub(1)));
            r.begin_search(false);
            return;
        }
    }
    if pending == Some(ResultsPending::Delete) && key == Key::Char('d') {
        ed.task_delete_prompt();
        return;
    }
    if pending == Some(ResultsPending::Window) {
        match key {
            Key::Char('v') | Key::Ctrl('v') => ed.results_to_split(true),
            Key::Char('s' | 'S') | Key::Ctrl('s') => ed.results_to_split(false),
            Key::Esc => {}
            _ => ed.set_message("In a list, Ctrl-W v / Ctrl-W s open it in a split"),
        }
        return;
    }
    let leader_pending = matches!(
        ed.pending.awaiting.as_ref(),
        Some(crate::normal::Awaiting::Leader { .. })
    );
    let leader_key = key.as_char().map(|c| c.to_string()) == Some(ed.config.leader.clone());
    let query_editing = ed
        .results
        .as_ref()
        .is_some_and(|r| r.search_input.is_some() || r.filter_input);
    let query_normal = ed.results.as_ref().is_some_and(|r| !r.qcursor.insert);
    // A half-typed query command (`d`, `f`, `"a`, a count) owns the next
    // key, even the leader or `:` (`f:` finds a colon).
    let query_pending =
        query_editing && ed.results.as_ref().is_some_and(|r| r.qcursor.is_pending());
    if leader_pending || (leader_key && (!query_editing || query_normal) && !query_pending) {
        crate::normal::handle(ed, key);
        return;
    }
    if query_normal && !query_pending && key == Key::Char(':') {
        ed.remember_results();
        ed.enter_command(crate::mode::CommandKind::Ex);
        ed.cmdline_over_results = true;
        return;
    }
    // `Ctrl-W v` / `Ctrl-W s`: the list as a buffer in a split.
    if key == Key::Ctrl('w') && !query_editing && !ed.results.as_ref().unwrap().menu {
        ed.results.as_mut().unwrap().pending = Some(ResultsPending::Window);
        return;
    }
    let searching = ed.results.as_ref().unwrap().search_input;
    if let Some(forward) = searching {
        let r = ed.results.as_mut().unwrap();
        let key =
            match crate::queryline::handle(&mut r.query, &mut r.qcursor, key, &mut ed.registers) {
                crate::queryline::Outcome::Done(changed) => {
                    if changed && r.live {
                        ed.schedule_grep();
                    }
                    return;
                }
                crate::queryline::Outcome::Pass(k) => k,
            };
        if query_list_motion(ed, key) {
            return;
        }
        let r = ed.results.as_mut().unwrap();
        let live = r.live;
        match key {
            Key::Esc => {
                if live {
                    ed.push_grep_history();
                }
                ed.results.as_mut().unwrap().search_input = None;
            }
            Key::Enter => {
                if live {
                    ed.push_grep_history();
                }
                let r = ed.results.as_mut().unwrap();
                r.search_input = None;
                if !r.live {
                    r.search_forward = forward;
                    r.find(forward, ed.config.ignorecase, ed.config.smartcase);
                }
            }
            // Fixed-strings toggle (ripgrep `-F`): the query is searched
            // literally, not as a regex -- handy for a query containing
            // `.`/`(`/`[`/... that would otherwise need escaping.
            Key::Ctrl('f') if live => {
                let r = ed.results.as_mut().unwrap();
                r.grep_fixed = !r.grep_fixed;
                let now_fixed = r.grep_fixed;
                ed.set_message(if now_fixed {
                    "Live grep: fixed-string (literal) matching"
                } else {
                    "Live grep: regex matching"
                });
                ed.schedule_grep();
            }
            Key::Up if live => ed.grep_history_step(true),
            Key::Down if live => ed.grep_history_step(false),
            _ => {}
        }
        return;
    }
    if ed.results.as_ref().unwrap().filter_input {
        let r = ed.results.as_mut().unwrap();
        let key =
            match crate::queryline::handle(&mut r.filter, &mut r.qcursor, key, &mut ed.registers) {
                crate::queryline::Outcome::Done(changed) => {
                    if changed {
                        r.apply_filter();
                    }
                    return;
                }
                crate::queryline::Outcome::Pass(k) => k,
            };
        if query_list_motion(ed, key) {
            return;
        }
        let r = ed.results.as_mut().unwrap();
        match key {
            Key::Esc | Key::Enter => r.filter_input = false,
            _ => {}
        }
        return;
    }
    if let Some(kind) = ed.results.as_ref().and_then(|r| r.review.clone()) {
        if review_key(ed, kind, key) {
            return;
        }
    }
    if ed.results.as_ref().is_some_and(|r| r.tour_list) {
        match key {
            Key::Char('n') => {
                ed.enter_normal();
                ed.tour_new("");
                return;
            }
            Key::Char('R') => {
                ed.list_tours();
                return;
            }
            Key::Char('e') => {
                let path = ed
                    .results
                    .as_ref()
                    .and_then(|r| r.entries.get(r.cursor))
                    .and_then(|e| e.path.clone());
                if let Some(path) = path {
                    ed.enter_normal();
                    if ed.active_tour.is_some() {
                        ed.tour_end();
                    }
                    if let Err(error) = ed.open_file(path) {
                        ed.set_message(error.to_string());
                    }
                }
                return;
            }
            Key::Char('r') => {
                let name = ed
                    .results
                    .as_ref()
                    .and_then(|r| r.entries.get(r.cursor))
                    .and_then(|e| e.action.as_ref())
                    .and_then(|a| a.get("_vaayu_rerun_ex"))
                    .and_then(|c| c.as_str())
                    .and_then(|c| {
                        c.strip_prefix("tour ")
                            .or_else(|| c.strip_prefix("tourresume "))
                    })
                    .map(str::to_string);
                if let Some(name) = name {
                    ed.enter_normal();
                    ed.start_tour(&name);
                }
                return;
            }
            _ => {}
        }
    }
    match key {
        Key::Esc | Key::Char('q') => {
            if let Some(original) = ed.colorscheme_picker_original.take() {
                if let Some(theme) = crate::theme::builtin(&original) {
                    ed.theme = theme;
                    ed.config.colorscheme = original;
                    ed.syntax_stamp = ed.syntax_stamp.wrapping_add(1);
                }
            }
            ed.remember_results();
            ed.enter_normal();
        }
        Key::Enter => ed.open_result(),
        Key::Ctrl('v' | 'x' | 't') | Key::Char('A' | 'R' | 'a' | ' ') | Key::Tab
            if ed.results.as_ref().is_some_and(|r| r.menu) => {}
        Key::Ctrl('v') => ed.open_result_split(true),
        Key::Ctrl('x') => ed.open_result_split(false),
        Key::Ctrl('t') => ed.open_result_tab(),
        Key::Char('A') => ed.run_review(),
        Key::Char('R') => ed.resolve_review(),
        Key::Char('K')
            if ed
                .results
                .as_ref()
                .is_some_and(|results| results.title.starts_with("Tours — Enter starts")) =>
        {
            ed.start_selected_tour_explanation()
        }
        Key::Char('K') if ed.active_tour.is_some() => ed.toggle_tour_explanation(),
        Key::Char('s') if ed.results.as_ref().unwrap().git_status => ed.git_status_stage(),
        Key::Char('u') if ed.results.as_ref().unwrap().git_status => ed.git_status_unstage(),
        Key::Char('D') if ed.results.as_ref().unwrap().git_status => ed.git_status_discard_prompt(),
        Key::Char('D') if ed.results.as_ref().unwrap().is_task_list() => ed.task_done(),
        Key::Char('O') if ed.results.as_ref().unwrap().is_task_list() => {
            ed.task_open_from_results()
        }
        Key::Char('c') if ed.results.as_ref().unwrap().git_status => {
            ed.git_status_commit_prompt(false)
        }
        Key::Char('C') if ed.results.as_ref().unwrap().git_status => {
            ed.git_status_commit_prompt(true)
        }
        Key::Char('r') if ed.results.as_ref().unwrap().git_status => ed.open_git_status(),
        Key::Char('e') => {
            if let Some(id) = ed
                .results
                .as_ref()
                .and_then(|r| r.entries.get(r.cursor))
                .and_then(|e| e.note_id)
            {
                ed.edit_note(id);
            }
        }
        Key::Char('d') if ed.results.as_ref().unwrap().is_task_list() => {
            ed.results.as_mut().unwrap().pending = Some(ResultsPending::Delete);
        }
        Key::Char('d') => ed.delete_selected_notes(),
        Key::Char('P') => ed.permalink_from_results_entry(),
        Key::Char('y') | Key::Char('Y') => {
            let text = ed
                .results
                .as_ref()
                .unwrap()
                .export(key == Key::Char('Y'), &ed.project_root);
            ed.registers.set(Some('+'), text, false);
            ed.set_message("Copied results to clipboard and + register");
        }
        Key::Char('?') => {
            let r = ed.results.as_mut().unwrap();
            r.show_help = true;
            r.help_scroll = 0;
        }
        Key::Char('/') => ed.results.as_mut().unwrap().begin_search(true),
        Key::Char('p') => {
            let r = ed.results.as_mut().unwrap();
            r.preview = !r.preview;
            r.preview_scroll = 0;
        }
        Key::Char('w') if ed.results.as_ref().unwrap().preview => {
            ed.results.as_mut().unwrap().preview_wrap ^= true;
        }
        Key::Ctrl('e') if ed.results.as_ref().unwrap().preview => {
            // Without a bound, this scrolls forever past the source's
            // own last line: nothing stops it, and past that point
            // every further press just shows the same blank preview.
            let path = {
                let r = ed.results.as_ref().unwrap();
                r.entries.get(r.cursor).and_then(|e| e.path.clone())
            };
            let max = path
                .map(|p| {
                    let len = content_line_count(&ed.preview_source_lines(&p));
                    ed.results
                        .as_ref()
                        .unwrap()
                        .max_preview_scroll(len, PREVIEW_CONTEXT_BEFORE)
                })
                .unwrap_or(0);
            let r = ed.results.as_mut().unwrap();
            r.preview_scroll = (r.preview_scroll + 1).min(max);
        }
        Key::Ctrl('y') if ed.results.as_ref().unwrap().preview => {
            let r = ed.results.as_mut().unwrap();
            r.preview_scroll = r.preview_scroll.saturating_sub(1);
        }
        Key::Char('f') => {
            let r = ed.results.as_mut().unwrap();
            r.filter.clear();
            r.apply_filter();
            r.qcursor = crate::queryline::QueryCursor::default();
            r.filter_input = true;
        }
        Key::Char('i') if ed.results.as_ref().unwrap().live => {
            let r = ed.results.as_mut().unwrap();
            r.qcursor = crate::queryline::QueryCursor::at_end(&r.query);
            r.search_input = Some(true)
        }
        Key::Char('n') | Key::Char('N') => {
            let r = ed.results.as_mut().unwrap();
            let f = if key == Key::Char('n') {
                r.search_forward
            } else {
                !r.search_forward
            };
            r.find(f, ed.config.ignorecase, ed.config.smartcase);
        }
        Key::Tab | Key::Char(' ') => {
            let r = ed.results.as_mut().unwrap();
            if !r.entries.is_empty() {
                if !r.selected.insert(r.cursor) {
                    r.selected.remove(&r.cursor);
                }
                let next = (r.cursor + 1).min(r.entries.len() - 1);
                r.move_cursor(next);
            }
        }
        Key::Char('a') => {
            let r = ed.results.as_mut().unwrap();
            if r.selected.len() == r.entries.len() {
                r.selected.clear();
            } else {
                r.selected = (0..r.entries.len()).collect();
            }
        }
        Key::Char('j') | Key::Down | Key::Ctrl('n') => {
            let r = ed.results.as_mut().unwrap();
            let next = (r.cursor + 1).min(r.entries.len().saturating_sub(1));
            r.move_cursor(next);
        }
        Key::Char('k') | Key::Up | Key::Ctrl('p') => {
            let r = ed.results.as_mut().unwrap();
            let next = r.cursor.saturating_sub(1);
            r.move_cursor(next);
        }
        Key::Ctrl('d') | Key::PageDown => {
            let r = ed.results.as_mut().unwrap();
            let next = (r.cursor + ed.screen_rows / 2).min(r.entries.len().saturating_sub(1));
            r.move_cursor(next);
        }
        Key::Ctrl('u') | Key::PageUp => {
            let r = ed.results.as_mut().unwrap();
            let next = r.cursor.saturating_sub(ed.screen_rows / 2);
            r.move_cursor(next);
        }
        Key::Char('g') => {
            let r = ed.results.as_mut().unwrap();
            let cursor = r.cursor;
            r.move_cursor(0);
            r.pending = Some(ResultsPending::G(cursor));
        }
        Key::Char('G') => {
            let r = ed.results.as_mut().unwrap();
            let last = r.entries.len().saturating_sub(1);
            r.move_cursor(last);
        }
        Key::Char(':') => {
            ed.remember_results();
            ed.enter_command(crate::mode::CommandKind::Ex);
            // So `:q` here dismisses the panel rather than quitting the editor.
            ed.cmdline_over_results = true;
        }
        _ => {}
    }
}
/// Keys specific to the review lists. Returns whether `key` was handled.
fn review_key(ed: &mut Editor, kind: crate::notes::ReviewList, key: Key) -> bool {
    use crate::notes::ReviewList;
    let current_note = ed
        .results
        .as_ref()
        .and_then(|r| r.entries.get(r.cursor))
        .and_then(|e| e.note_id);
    match kind {
        ReviewList::Comments {
            confirm_delete: Some(_),
            ..
        } => {
            ed.confirm_delete_notes(key == Key::Char('y'));
            true
        }
        ReviewList::Reviews {
            confirm_delete: Some(id),
        } => {
            if let Some(r) = &mut ed.results {
                r.review = Some(ReviewList::Reviews {
                    confirm_delete: None,
                });
            }
            if key == Key::Char('y') {
                match ed.reviews.delete(&id) {
                    Ok(()) => {
                        ed.review_ui.live.clear();
                        ed.reviews_list();
                        ed.set_message("Review deleted");
                    }
                    Err(e) => ed.set_message(format!("Could not delete: {e}")),
                }
            } else {
                ed.set_message("Nothing deleted");
            }
            true
        }
        ReviewList::Comments { .. } => match key {
            Key::Char('e') => {
                if let Some(id) = current_note {
                    ed.remember_results();
                    ed.edit_note(id);
                }
                true
            }
            Key::Char('r') => {
                if let Some(id) = current_note {
                    ed.remember_results();
                    ed.reply_to(id);
                }
                true
            }
            Key::Char('R') => {
                ed.resolve_review();
                true
            }
            Key::Char('m') => {
                ed.begin_move_from_list();
                true
            }
            Key::Char('o') => {
                ed.review_ui.filter = ed.review_ui.filter.next();
                ed.rebuild_comments_list();
                let label = ed.review_ui.filter.label();
                ed.set_message(format!("Showing {label} comments — o for the next view"));
                true
            }
            Key::Char('s') => {
                ed.reviews_list();
                true
            }
            Key::Ctrl('r') => {
                ed.review_sync();
                true
            }
            _ => false,
        },
        ReviewList::Reviews { .. } => {
            let id = ed.listed_review_id();
            match key {
                Key::Enter => {
                    if let Some(id) = id {
                        ed.review_switch_to(&id, true);
                    }
                    true
                }
                Key::Char('n') => {
                    ed.remember_results();
                    ed.enter_normal();
                    ed.enter_command(crate::mode::CommandKind::Ex);
                    ed.set_cmdline("reviewnew ");
                    true
                }
                Key::Char('r') => {
                    if let Some(id) = id {
                        ed.review_switch_to(&id, false);
                        let title = ed
                            .reviews
                            .view()
                            .map(|v| v.title.clone())
                            .unwrap_or_default();
                        ed.remember_results();
                        ed.enter_normal();
                        ed.enter_command(crate::mode::CommandKind::Ex);
                        ed.set_cmdline(format!("reviewrename {title}"));
                    }
                    true
                }
                Key::Char('c') => {
                    if let Some(id) = id {
                        let closed = ed
                            .reviews
                            .list()
                            .iter()
                            .find(|s| s.id == id)
                            .is_some_and(|s| s.status == crate::review_store::ReviewStatus::Closed);
                        let to = if closed {
                            crate::review_store::ReviewStatus::Open
                        } else {
                            crate::review_store::ReviewStatus::Closed
                        };
                        match ed.review_apply(&id, vec![crate::review_store::Op::ReviewStatus(to)])
                        {
                            Ok(_) => {
                                ed.reviews.generation += 1;
                                ed.reviews_list();
                                ed.set_message(if closed {
                                    "Review reopened"
                                } else {
                                    "Review closed"
                                });
                            }
                            Err(e) => ed.set_message(e.to_string()),
                        }
                    }
                    true
                }
                Key::Char('D') => {
                    if let Some(id) = id {
                        let title = ed
                            .reviews
                            .list()
                            .into_iter()
                            .find(|s| s.id == id)
                            .map(|s| format!("\"{}\" ({} comments)", s.title, s.open + s.resolved))
                            .unwrap_or_default();
                        if let Some(r) = &mut ed.results {
                            r.review = Some(ReviewList::Reviews {
                                confirm_delete: Some(id),
                            });
                        }
                        ed.set_message(format!(
                            "Delete review {title} and its agent runs? y yes · n no"
                        ));
                    }
                    true
                }
                _ => false,
            }
        }
        ReviewList::AgentOutput => match key {
            Key::Char('c') => {
                ed.finding_to_comment();
                true
            }
            _ => false,
        },
        ReviewList::Runs => match key {
            Key::Enter => {
                let run = ed
                    .results
                    .as_ref()
                    .and_then(|r| r.entries.get(r.cursor))
                    .and_then(|e| e.action.as_ref())
                    .and_then(|a| a.get("_vaayu_review_run"))
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from);
                if let Some(run) = run {
                    ed.open_run(&run);
                }
                true
            }
            _ => false,
        },
    }
}

impl Editor {
    pub fn show_results(&mut self, results: Results) {
        self.close_completion();
        self.pending.reset();
        self.results = Some(results);
        self.mode = Mode::Results;
    }
    /// Source lines for the Results/file-picker preview pane: from the
    /// matching open buffer if there is one (so unsaved edits show up in
    /// the preview, same reasoning as `language.rs`'s outline
    /// column-correction fallback), else read fresh from disk -- refused
    /// past a generous size bound (an open buffer, already fully in
    /// memory regardless, is exempt) so a preview pane can't be made to
    /// read an arbitrarily large file into memory just by fuzzy-matching
    /// or grep-matching it; the caller (`Results::preview_rows`) already
    /// degrades gracefully when `source` doesn't reach as far as the
    /// entry's own line.
    pub(crate) fn preview_source_lines(&self, path: &std::path::Path) -> Vec<String> {
        if let Some(b) = self
            .buffers
            .iter()
            .find(|b| b.path.as_deref() == Some(path))
        {
            return (0..b.rope.len_lines()).map(|i| b.line_text(i)).collect();
        }
        const MAX_PREVIEW_BYTES: u64 = 8 * 1024 * 1024;
        if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_PREVIEW_BYTES) {
            return vec!["(file too large to preview)".to_string()];
        }
        std::fs::read_to_string(path)
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }
    /// Called at every point a Results list is dismissed or acted on
    /// (Esc/q, opening a location, entering `:`). Preserves it to
    /// `quickfix` if it's flagged as one, and marks it as the most
    /// recently active resumable session (`self.results` itself is never
    /// cleared, so ":resume" just needs to know it should switch back).
    pub fn remember_results(&mut self) {
        if let Some(r) = &self.results {
            if r.quickfix {
                self.quickfix = Some(r.clone());
                // Revisiting/dismissing the current list updates its
                // history slot in place (so cursor/selection changes
                // stick) rather than growing history -- only a genuinely
                // new list (export_quickfix) does that.
                if let Some(slot) = self.quickfix_history.get_mut(self.quickfix_history_pos) {
                    *slot = r.clone();
                }
            }
            self.last_resume = Some(ResumeTarget::Results);
        }
    }
    pub fn export_quickfix(&mut self) {
        self.flush_pending_jk();
        let mut r = if let Some(c) = &self.completion {
            Results::new(
                "Completions",
                c.items
                    .iter()
                    .map(|i| {
                        let mut e = Entry::text(&i.label);
                        e.detail = i.detail.clone().unwrap_or_else(|| i.insert_text.clone());
                        e
                    })
                    .collect(),
            )
        } else if matches!(self.mode, Mode::Picker) {
            let mut r = Results::new(
                "Files",
                self.file_picker
                    .as_ref()
                    .map(|p| {
                        p.matches
                            .iter()
                            .map(|(_, p)| {
                                Entry::location(self.project_root.join(p), 0, 0, p.clone())
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            );
            // `Tab`-marked matches (see `picker::FilePicker::marked`) scope
            // the export the same way a Results list's own `selected` does
            // below -- send only those, or everything when nothing's marked.
            if let Some(p) = &self.file_picker {
                r.selected = p.marked.clone();
            }
            r
        } else if let Some(r) = &self.results {
            r.clone()
        } else if let Some(t) = &self.hover_text {
            Results::new("Hover", t.lines().map(Entry::text).collect())
        } else {
            self.diagnostic_results()
        };
        if !r.selected.is_empty() {
            r.entries = r
                .entries
                .into_iter()
                .enumerate()
                .filter(|(i, _)| r.selected.contains(i))
                .map(|(_, e)| e)
                .collect();
            r.cursor = 0;
            r.selected.clear();
            r.all_entries = r.entries.clone();
            r.filter.clear();
        }
        if self.mode == Mode::Insert {
            crate::insert::leave_insert(self);
        }
        r.quickfix = true;
        r.live = false;
        r.busy = false;
        r.search_input = None;
        r.pending = None;
        self.quickfix = Some(r.clone());
        if !self.quickfix_history.is_empty() {
            self.quickfix_history
                .truncate(self.quickfix_history_pos + 1);
        }
        self.quickfix_history.push(r.clone());
        self.quickfix_history_pos = self.quickfix_history.len() - 1;
        self.show_quickfix(r);
    }
    /// Shows a new current quickfix list: in the quickfix window when it is
    /// open (leaving any full-screen list), else full-screen.
    fn show_quickfix(&mut self, r: Results) {
        match self.quickfix_window() {
            Some(idx) => {
                self.results = None;
                self.enter_normal();
                self.qf_pane.top = 0;
                self.focus_window(idx);
            }
            None => self.show_results(r),
        }
    }
    /// `:colder`: switches to the previous (older) quickfix list.
    pub fn quickfix_older(&mut self) {
        if self.quickfix_history_pos == 0 || self.quickfix_history.is_empty() {
            self.set_message("Already at the oldest quickfix list");
            return;
        }
        self.quickfix_history_pos -= 1;
        let r = self.quickfix_history[self.quickfix_history_pos].clone();
        self.quickfix = Some(r.clone());
        self.show_quickfix(r);
    }
    /// `:cnewer`: switches to the next (newer) quickfix list.
    pub fn quickfix_newer(&mut self) {
        if self.quickfix_history.is_empty()
            || self.quickfix_history_pos + 1 >= self.quickfix_history.len()
        {
            self.set_message("Already at the newest quickfix list");
            return;
        }
        self.quickfix_history_pos += 1;
        let r = self.quickfix_history[self.quickfix_history_pos].clone();
        self.quickfix = Some(r.clone());
        self.show_quickfix(r);
    }
    /// The quickfix list full-screen, with filter, preview and multi-select
    /// (`F` in the quickfix window; `:copen` opens the window).
    pub fn open_quickfix(&mut self) {
        if let Some(r) = self.quickfix.clone() {
            self.show_results(r);
        } else {
            self.set_message("Quickfix is empty — Ctrl-Q sends current results");
        }
    }
    pub fn quickfix_step(&mut self, forward: bool) {
        self.list_step(false, forward);
    }

    /// The quickfix list, or the current window's location list.
    pub fn list(&self, loc: bool) -> Option<&Results> {
        if loc {
            self.loclist()
        } else {
            self.quickfix.as_ref()
        }
    }

    /// `:cnext`/`:cprev` (`loc`: `:lnext`/`:lprev`). Stops at either end
    /// with Vim's E553 rather than wrapping.
    pub fn list_step(&mut self, loc: bool, forward: bool) {
        let Some(r) = self.list(loc).filter(|r| !r.entries.is_empty()) else {
            return self.set_message(if loc {
                "E776: No location list"
            } else {
                "E42: No Errors"
            });
        };
        let next = if forward {
            Some(r.cursor + 1).filter(|&i| i < r.entries.len())
        } else {
            r.cursor.checked_sub(1)
        };
        match next {
            Some(i) => self.list_goto(loc, i),
            None => self.set_message("E553: No more items"),
        }
    }

    /// `:cc N`, `:cfirst`, `:clast` (and the location-list forms): goes to
    /// entry `idx` (clamped to the last).
    pub fn list_goto(&mut self, loc: bool, idx: usize) {
        let Some(mut r) = self.list(loc).filter(|r| !r.entries.is_empty()).cloned() else {
            return self.set_message(if loc {
                "E776: No location list"
            } else {
                "E42: No Errors"
            });
        };
        let idx = idx.min(r.entries.len() - 1);
        r.cursor = idx;
        // From the quickfix window, the entry opens in the editing pane.
        self.leave_quickfix_window();
        self.results = Some(r.clone());
        if loc {
            self.set_loclist(r.clone());
        } else {
            self.quickfix = Some(r.clone());
            if let Some(slot) = self.quickfix_history.get_mut(self.quickfix_history_pos) {
                *slot = r.clone();
            }
        }
        self.open_result();
        if loc {
            // The location list belongs to the window: it follows it into
            // the file the entry opened.
            self.set_loclist(r.clone());
        }
        let text = r.entries[idx].text.trim().to_string();
        self.set_message(format!("({} of {}): {text}", idx + 1, r.entries.len()));
    }

    /// `:ldiagnostics`: fills the location list from the current buffer's
    /// diagnostics (a second list, independent of the quickfix one) and opens
    /// it. Unlike `:cbuffer`-style quickfix, a loclist is scoped to one buffer.
    pub fn loclist_from_diagnostics(&mut self) {
        let Some(path) = self.buf().path.clone() else {
            self.set_message("No file for a location list");
            return;
        };
        let mut entries = Vec::new();
        if let Some(ds) = self.diagnostics.get(&path) {
            let mut ds = ds.clone();
            ds.sort_by_key(|d| (d.line, d.col));
            for d in &ds {
                let col = crate::language::utf16_to_col(&self.buf().line_text(d.line), d.col);
                entries.push(Entry::location(
                    path.clone(),
                    d.line,
                    col,
                    format!(
                        "{:?}{}: {}",
                        d.severity,
                        crate::lsp::code_source_label(d),
                        d.message
                    ),
                ));
            }
        }
        if entries.is_empty() {
            self.set_message("No diagnostics in this buffer for the location list");
            return;
        }
        let mut r = Results::new(
            format!("Location list — {} diagnostic(s)", entries.len()),
            entries,
        );
        r.live = false;
        self.set_loclist(r.clone());
        self.show_results(r);
    }
    /// The current buffer's location list, if any.
    pub fn loclist(&self) -> Option<&Results> {
        self.loclists.get(&self.buf().id)
    }
    /// Store `r` as the current buffer's location list.
    pub fn set_loclist(&mut self, r: Results) {
        let id = self.buf().id;
        self.loclists.insert(id, r);
    }
    /// `:lopen`: reopen the current buffer's stored location list.
    pub fn open_loclist(&mut self) {
        if let Some(r) = self.loclist().cloned() {
            self.show_results(r);
        } else {
            self.set_message("Location list is empty — :ldiagnostics populates it");
        }
    }
    /// `:lnext`/`:lprev`: step through the location list (wrapping) and jump.
    pub fn loclist_step(&mut self, forward: bool) {
        self.list_step(true, forward);
    }
    pub fn open_result(&mut self) {
        let Some(entry) = self
            .results
            .as_ref()
            .and_then(|r| r.entries.get(r.cursor))
            .cloned()
        else {
            return;
        };
        self.remember_results();
        if let Some(action) = entry.action {
            if let Some(path) = action
                .get("_vaayu_tour_edit_path")
                .and_then(|v| serde_json::from_value::<PathBuf>(v.clone()).ok())
            {
                self.enter_normal();
                if self.active_tour.is_some() {
                    self.tour_end();
                }
                if let Err(error) = self.open_file(path) {
                    self.set_message(error.to_string());
                }
                return;
            }
            if let Some(id) = action.get("_vaayu_action_id").and_then(|v| v.as_str()) {
                self.enter_normal();
                if let Some(a) = crate::actions::find(id) {
                    (a.handler)(self);
                }
                return;
            }
            if let Some(v) = action.get("_vaayu_review_publish") {
                self.review_publish_post(v);
                return;
            }
            if action.get("_vaayu_git_patch").is_some() {
                self.stage_result(action);
                return;
            }
            if let Some(cmd) = action.get("_vaayu_rerun_ex").and_then(|v| v.as_str()) {
                self.enter_normal();
                crate::command::run_ex(self, cmd);
                return;
            }
            // `:commands`: pre-fills the command line rather than
            // executing immediately like `_vaayu_rerun_ex` -- most
            // commands need arguments the browsing list can't supply
            // (a bare `:rename` or `:grep` would just be a confusing
            // no-op), so this lets the user add them before Enter.
            if let Some(cmd) = action.get("_vaayu_prefill_ex").and_then(|v| v.as_str()) {
                self.enter_normal();
                self.enter_command(crate::mode::CommandKind::Ex);
                self.set_cmdline(cmd);
                return;
            }
            if let Some(pat) = action.get("_vaayu_rerun_search").and_then(|v| v.as_str()) {
                self.enter_normal();
                crate::command::run_search(self, pat, true);
                return;
            }
            // `:documentlinks`: a `file://` target opens directly (same
            // as jumping to any other location); anything else (http(s),
            // an unresolvable scheme) is copied to the clipboard/+
            // register instead of opened -- same "generate/copy, never
            // open a browser" choice already made for `,gp` permalinks.
            if let Some(target) = action.get("_vaayu_open_link").and_then(|v| v.as_str()) {
                self.enter_normal();
                match crate::files::from_uri(target) {
                    Some(path) => {
                        if let Err(e) = self.open_file(path) {
                            self.set_message(format!("Could not open link: {e}"));
                        }
                    }
                    None => {
                        self.registers.set(Some('+'), target.to_string(), false);
                        self.set_message(format!("Copied link: {target}"));
                    }
                }
                return;
            }
            if let Some(path) = action
                .get("_vaayu_worktree_review")
                .and_then(|v| v.as_str())
            {
                self.open_worktree_review(std::path::Path::new(path));
                return;
            }
            if let Some(root) = action.get("_vaayu_switch_project").and_then(|v| v.as_str()) {
                self.enter_normal();
                self.switch_project(std::path::PathBuf::from(root));
                return;
            }
            if let Some(p) = action.get("_vaayu_tree_bookmark").and_then(|v| v.as_str()) {
                self.enter_normal();
                let is_dir = action.get("dir").and_then(|v| v.as_bool()).unwrap_or(false);
                self.open_tree_bookmark(&PathBuf::from(p), is_dir);
                return;
            }
            if let Some(p) = action.get("_vaayu_tree_restore").and_then(|v| v.as_str()) {
                self.enter_normal();
                self.tree_restore(&PathBuf::from(p));
                return;
            }
            if let Some(stash_ref) = action.get("_vaayu_git_stash_show").and_then(|v| v.as_str()) {
                self.enter_normal();
                self.show_git_stash_diff(stash_ref);
                return;
            }
            if let Some(v) = action.get("_vaayu_git_hunk_reset") {
                self.enter_normal();
                self.apply_hunk_reset(v);
                return;
            }
            if let Some(v) = action.get("_vaayu_git_hunk_reset_range") {
                self.enter_normal();
                self.apply_hunk_reset_range(v);
                return;
            }
            if let Some(v) = action.get("_vaayu_git_status_entry") {
                self.enter_normal();
                if let Ok(path) = serde_json::from_value::<PathBuf>(v["path"].clone()) {
                    self.jump_to(path, 0, 0);
                }
                return;
            }
            if let Some(v) = action.get("_vaayu_git_status_discard") {
                self.enter_normal();
                self.apply_git_status_discard(v);
                return;
            }
            if let Some(hash) = action
                .get("_vaayu_git_show_commit")
                .and_then(|v| v.as_str())
            {
                self.enter_normal();
                self.show_commit_diff(hash);
                return;
            }
            if let Some(name) = action.get("_vaayu_git_checkout").and_then(|v| v.as_str()) {
                self.enter_normal();
                self.checkout_branch(name);
                return;
            }
            if let Some(v) = action.get("_vaayu_gh_log") {
                self.enter_normal();
                self.gh_check_log(v);
                return;
            }
            for (key, run) in [
                (
                    "_vaayu_gh_pr",
                    Editor::gh_pr_view as fn(&mut Editor, Option<u64>),
                ),
                ("_vaayu_gh_checkout", Editor::gh_pr_checkout),
                ("_vaayu_gh_diff", Editor::gh_pr_diff),
                ("_vaayu_gh_threads", Editor::gh_pr_threads),
                ("_vaayu_gh_checks", Editor::gh_pr_checks),
            ] {
                if let Some(n) = action.get(key).and_then(|v| v.as_u64()) {
                    self.enter_normal();
                    run(self, Some(n));
                    return;
                }
            }
            if let Some(n) = action.get("_vaayu_pr_review").and_then(|v| v.as_u64()) {
                self.enter_normal();
                self.pr_review(Some(n));
                return;
            }
            if let Some(n) = action.get("_vaayu_gh_issue").and_then(|v| v.as_u64()) {
                self.enter_normal();
                self.gh_issue_view(n);
                return;
            }
            if let Some(id) = action.get("_vaayu_agent_reattach").and_then(|v| v.as_u64()) {
                self.reattach_agent_session(id);
                return;
            }
            if let Some(v) = action.get("_vaayu_context_send") {
                self.enter_normal();
                self.send_context(v);
                return;
            }
            // Set on `:ai` picker entries opened via `:vert ai` / `:hor ai`.
            let split = action.get("_vaayu_split").and_then(|v| v.as_bool());
            if action.get("_vaayu_ai_start").and_then(|v| v.as_bool()) == Some(true) {
                self.enter_normal();
                self.with_split_override(split, |ed| ed.open_ai_sidebar());
                return;
            }
            if action.get("_vaayu_ai_new").and_then(|v| v.as_bool()) == Some(true) {
                self.enter_normal();
                self.with_split_override(split, |ed| ed.new_ai_session());
                return;
            }
            if action.get("_vaayu_ai_restart").and_then(|v| v.as_bool()) == Some(true) {
                self.enter_normal();
                self.with_split_override(split, |ed| ed.restart_ai_agent());
                return;
            }
            if action.get("_vaayu_ai_stop").and_then(|v| v.as_bool()) == Some(true) {
                self.enter_normal();
                let kind = self.config.ai_agent().to_string();
                self.stop_agent_session(&kind);
                return;
            }
            if let Some(v) = action.get("_vaayu_ai_prompt") {
                self.enter_normal();
                self.with_split_override(split, |ed| ed.send_ai_prompt(v));
                return;
            }
            if let Some(name) = action.get("_vaayu_colorscheme").and_then(|v| v.as_str()) {
                if let Some(theme) = crate::theme::builtin(name) {
                    self.theme = theme;
                    self.config.colorscheme = name.to_string();
                    self.syntax_stamp = self.syntax_stamp.wrapping_add(1);
                }
                self.colorscheme_picker_original = None;
                self.enter_normal();
                self.set_message(format!("colorscheme {name}"));
                return;
            }
            if let Some(i) = action.get("_vaayu_tour_goto").and_then(|v| v.as_u64()) {
                self.enter_normal();
                self.tour_goto(i as usize);
                return;
            }
            if let Some(v) = action.get("_vaayu_tool_install") {
                self.enter_normal();
                if v["installed"] == true {
                    self.set_message(format!(
                        "{} is already installed",
                        v["name"].as_str().unwrap_or("tool")
                    ));
                } else if let Some(cmd) = v["install"].as_str() {
                    self.run_tool_install(cmd);
                }
                return;
            }
            if let Some(r) = action.get("_vaayu_spell_replace") {
                let line = r["line"].as_u64().unwrap_or(0) as usize;
                let start = r["start"].as_u64().unwrap_or(0) as usize;
                let end = r["end"].as_u64().unwrap_or(0) as usize;
                let replacement = r["replacement"].as_str().unwrap_or("").to_string();
                self.enter_normal();
                self.buf_mut().begin_edit();
                let s = self.buf().char_idx(line, start);
                let e = self.buf().char_idx(line, end);
                self.buf_mut().delete_char_range(s, e);
                self.buf_mut().insert_str_at(s, &replacement);
                self.buf_mut().commit_edit();
                self.set_cursor(line, start + replacement.chars().count());
                return;
            }
            if let Some(draft) = action.get("_vaayu_recovery") {
                self.restore_recovery(draft.clone());
            } else {
                self.apply_code_action(action);
            }
            return;
        }
        if let Some(id) = entry.buffer_id {
            if let Some(i) = self.buffers.iter().position(|b| b.id == id) {
                self.push_jump();
                if i != self.cur {
                    self.note_alternate_buffer();
                }
                self.cur = i;
                self.touch_buffer_mru(id);
                self.set_cursor(entry.line, entry.col);
                self.enter_normal();
                return;
            }
        }
        if let Some(path) = entry.path {
            self.jump_to(path, entry.line, entry.col);
            self.enter_normal();
        } else {
            self.set_message(entry.export(&self.project_root));
        }
    }

    /// Like `open_result`, but opens a location entry into a new split
    /// instead of the current pane. Action/text entries (nothing to
    /// "split" into) fall back to plain `open_result`.
    pub fn open_result_split(&mut self, vertical: bool) {
        let Some(entry) = self
            .results
            .as_ref()
            .and_then(|r| r.entries.get(r.cursor))
            .cloned()
        else {
            return;
        };
        if entry.action.is_some() {
            self.open_result();
            return;
        }
        self.remember_results();
        if let Some(id) = entry.buffer_id {
            if let Some(i) = self.buffers.iter().position(|b| b.id == id) {
                self.push_jump();
                self.split_window(vertical, false);
                if i != self.cur {
                    self.note_alternate_buffer();
                }
                self.cur = i;
                self.touch_buffer_mru(id);
                self.set_cursor(entry.line, entry.col);
                self.enter_normal();
                return;
            }
        }
        if let Some(path) = entry.path {
            self.split_window(vertical, false);
            self.jump_to(path, entry.line, entry.col);
            self.enter_normal();
        } else {
            self.set_message(entry.export(&self.project_root));
        }
    }
    /// Like `open_result`, but opens a location entry into a brand-new tab
    /// instead of the current pane, mirroring `open_result_split`'s
    /// buffer_id vs. path handling.
    pub fn open_result_tab(&mut self) {
        let Some(entry) = self
            .results
            .as_ref()
            .and_then(|r| r.entries.get(r.cursor))
            .cloned()
        else {
            return;
        };
        if entry.action.is_some() {
            self.open_result();
            return;
        }
        self.remember_results();
        if let Some(id) = entry.buffer_id {
            if let Some(i) = self.buffers.iter().position(|b| b.id == id) {
                self.push_jump();
                self.new_tab();
                if i != self.cur {
                    self.note_alternate_buffer();
                }
                self.cur = i;
                self.touch_buffer_mru(id);
                self.set_cursor(entry.line, entry.col);
                self.enter_normal();
                return;
            }
        }
        if let Some(path) = entry.path {
            self.new_tab();
            self.jump_to(path, entry.line, entry.col);
            self.enter_normal();
        } else {
            self.set_message(entry.export(&self.project_root));
        }
    }
    /// `,b`/`:buffer`'s ordering: most-recently-activated first (see
    /// `Editor::buffer_mru`), then any buffer `buffer_mru` never recorded
    /// (e.g. one only ever reached via session-restore/pane-focus
    /// bookkeeping, not a genuine user switch) in its natural order --
    /// every open buffer appears exactly once either way.
    fn buffers_in_mru_order(&self) -> Vec<&crate::buffer::Buffer> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<&crate::buffer::Buffer> = self
            .buffer_mru
            .iter()
            .filter_map(|id| self.buffers.iter().find(|b| b.id == *id))
            .filter(|b| seen.insert(b.id))
            .collect();
        out.extend(self.buffers.iter().filter(|b| !seen.contains(&b.id)));
        out
    }
    pub fn show_buffers(&mut self) {
        let entries = self
            .buffers_in_mru_order()
            .into_iter()
            .map(|b| {
                let mut e = Entry::text(format!(
                    "{}{}",
                    b.name(),
                    if b.is_modified() { " [+]" } else { "" }
                ));
                e.path = b.path.clone();
                e.line = b.cursor_line;
                e.col = b.cursor_col;
                e.buffer_id = Some(b.id);
                e.note_id = b.note_id();
                e
            })
            .collect();
        self.show_results(Results::new("Buffers", entries));
    }
    /// `:blines`: every line in the current buffer as a jump-to-line
    /// picker source, matching this plan's "current-buffer lines" item.
    /// Blank lines are skipped (nothing to search or usefully jump to
    /// that isn't already one `j`/`k` away), matching fzf.vim/Telescope's
    /// own current-buffer-lines behavior.
    pub fn show_buffer_lines(&mut self) {
        let id = self.buf().id;
        let entries = (0..self.buf().line_count())
            .filter_map(|line| {
                let text = self.buf().line_text(line);
                if text.trim().is_empty() {
                    return None;
                }
                let mut e = Entry::text(format!("{:>5} {}", line + 1, text));
                e.buffer_id = Some(id);
                e.line = line;
                Some(e)
            })
            .collect();
        self.show_results(Results::new("Buffer lines", entries));
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn results_with_entry(line: usize) -> Results {
        let mut r = Results::new("t", vec![Entry::location("f.rs".into(), line, 0, "hit")]);
        r.preview = true;
        r
    }

    fn lines(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("line{i}")).collect()
    }

    #[test]
    fn preview_rows_is_none_when_preview_is_off() {
        let mut r = results_with_entry(5);
        r.preview = false;
        assert!(r.preview_rows(&lines(10), 4, 80, 1).is_none());
    }

    #[test]
    fn preview_rows_is_none_without_a_path() {
        let mut r = Results::new("t", vec![Entry::text("no path")]);
        r.preview = true;
        assert!(r.preview_rows(&lines(10), 4, 80, 1).is_none());
    }

    #[test]
    fn preview_rows_centers_on_the_entry_line_and_marks_the_match() {
        let r = results_with_entry(5);
        let rows = r.preview_rows(&lines(10), 4, 80, 1).unwrap();
        // context_before=1: starts at line 4, four rows -> lines 4..8
        let texts: Vec<_> = rows.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(texts, vec!["line4", "line5", "line6", "line7"]);
        assert_eq!(
            rows.iter().filter(|row| row.is_match).count(),
            1,
            "exactly the entry's own line should be marked as the match"
        );
        assert_eq!(rows[1].text, "line5");
        assert!(rows[1].is_match);
    }

    #[test]
    fn content_line_count_trims_one_trailing_empty_line() {
        // A file ending with a newline reads as an extra trailing empty
        // "line" through ropey/`preview_source_lines` -- shouldn't count
        // as real content to scroll to.
        let lines: Vec<String> = vec!["a".into(), "b".into(), String::new()];
        assert_eq!(content_line_count(&lines), 2);
    }

    #[test]
    fn content_line_count_keeps_a_single_empty_line_as_is() {
        // Not trimmed to 0 -- an entirely empty file is still "one line"
        // (matching how the rest of this codebase already treats an
        // empty buffer, e.g. `line_count()` never returning 0).
        let lines: Vec<String> = vec![String::new()];
        assert_eq!(content_line_count(&lines), 1);
    }

    #[test]
    fn content_line_count_leaves_a_non_empty_last_line_alone() {
        let lines: Vec<String> = vec!["a".into(), "b".into()];
        assert_eq!(content_line_count(&lines), 2);
    }

    #[test]
    fn max_preview_scroll_bounds_at_the_sources_last_line() {
        let r = results_with_entry(0);
        // 5 source lines, entry.line=0, context_before=1 -> base=0.
        assert_eq!(r.max_preview_scroll(5, 1), 4);
        assert_eq!(r.max_preview_scroll(1, 1), 0);
        // A match deep into the file shrinks the room left to scroll.
        let r = results_with_entry(3);
        assert_eq!(r.max_preview_scroll(5, 1), 2);
    }

    #[test]
    fn preview_scroll_shifts_the_window_down() {
        let mut r = results_with_entry(5);
        r.preview_scroll = 2;
        let rows = r.preview_rows(&lines(10), 3, 80, 1).unwrap();
        let texts: Vec<_> = rows.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(texts, vec!["line6", "line7", "line8"]);
    }

    #[test]
    fn preview_rows_stops_at_the_end_of_the_source_without_padding() {
        let r = results_with_entry(9);
        let rows = r.preview_rows(&lines(10), 6, 80, 1).unwrap();
        // context_before=1 starts at line 8; only lines 8 and 9 exist.
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn preview_wrap_splits_a_long_line_into_multiple_rows_sharing_is_match() {
        let mut r = results_with_entry(0);
        r.preview_wrap = true;
        let source = vec!["x".repeat(25)];
        let rows = r.preview_rows(&source, 10, 10, 0).unwrap();
        assert_eq!(rows.len(), 3, "25 chars at width 10 wraps into 3 rows");
        assert!(rows.iter().all(|row| row.is_match));
        assert_eq!(rows[0].text.len(), 10);
        assert_eq!(rows[2].text.len(), 5);
    }

    #[test]
    fn move_cursor_resets_preview_scroll() {
        let mut r = results_with_entry(5);
        r.preview_scroll = 3;
        r.move_cursor(0);
        assert_eq!(r.cursor, 0);
        assert_eq!(r.preview_scroll, 0);
    }

    #[test]
    fn apply_filter_narrows_entries_by_a_case_insensitive_substring() {
        let mut r = Results::new(
            "t",
            vec![
                Entry::text("alpha item"),
                Entry::text("beta item"),
                Entry::text("gamma other"),
            ],
        );
        r.filter = "ALPHA".into();
        r.apply_filter();
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.entries[0].text, "alpha item");
        // The full backing set is untouched.
        assert_eq!(r.all_entries.len(), 3);
    }

    #[test]
    fn apply_filter_also_matches_detail_text() {
        let mut e = Entry::text("summary");
        e.detail = "needle in the haystack".into();
        let mut r = Results::new("t", vec![e, Entry::text("unrelated")]);
        r.filter = "needle".into();
        r.apply_filter();
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.entries[0].text, "summary");
    }

    #[test]
    fn apply_filter_empty_shows_everything_again() {
        let mut r = Results::new("t", vec![Entry::text("a"), Entry::text("b")]);
        r.filter = "a".into();
        r.apply_filter();
        assert_eq!(r.entries.len(), 1);
        r.filter.clear();
        r.apply_filter();
        assert_eq!(
            r.entries.len(),
            2,
            "clearing the filter restores everything"
        );
    }

    #[test]
    fn apply_filter_clamps_cursor_and_drops_stale_selection() {
        let mut r = Results::new(
            "t",
            vec![Entry::text("a"), Entry::text("bb"), Entry::text("ccc")],
        );
        r.cursor = 2;
        r.selected.insert(0);
        r.selected.insert(2);
        // Narrows to exactly one entry, at an index lower than the stale
        // cursor, to prove clamping actually moves it.
        r.filter = "bb".into();
        r.apply_filter();
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.cursor, 0, "cursor should clamp into the narrowed list");
        assert!(
            r.selected.is_empty(),
            "stale selection indices must not survive a filter change"
        );
    }
}
