//! Floating window primitive -- a bordered, scrollable, dismissable box
//! painted over the panes -- and the LSP peek views (goto-preview style)
//! built on it: definition / type definition / implementation as a source
//! preview, references (or any multi-location answer) as a list above a
//! preview of the selected location.
//!
//! A float opens focused: keys go to it (scroll, select, open, close)
//! until it's closed or unfocused with Tab / Ctrl-W, after which it stays
//! up as a read-only overlay until the cursor moves, the mode changes or
//! Esc is pressed (`,pf` focuses it again). Only one float exists at a
//! time; opening another replaces it.
use crate::editor::Editor;
use crate::key::Key;
use crate::results::{Entry, Results};
use crate::windows::Rect;
use std::cell::Cell;
use std::path::Path;
use unicode_width::UnicodeWidthChar;

/// Content rows a float shows at most (the border adds two more).
pub const MAX_INNER_HEIGHT: usize = 14;
/// Lines of context kept above a peeked location when it's first shown.
pub const PEEK_CONTEXT_BEFORE: usize = 2;

#[derive(Clone, Debug)]
pub enum FloatBody {
    /// Plain scrollable text (hover documentation, ...).
    Text(Vec<String>),
    /// One or more locations: a single one previews its source; several
    /// show a list above a preview of the selected entry.
    Peek {
        entries: Vec<Entry>,
        selected: usize,
    },
    /// Focused PTY terminal rendered as a compact floating window.
    Terminal { terminal_id: u64 },
}

#[derive(Clone, Debug)]
pub struct Float {
    pub title: String,
    pub body: FloatBody,
    /// First visible line of the text / previewed source.
    pub top: usize,
    pub focused: bool,
    /// `(buffer id, line, col)` when opened: an unfocused float closes as
    /// soon as the cursor leaves this spot.
    pub anchor: (u64, usize, usize),
    /// Placed beside the file tree sidebar, level with its cursor row,
    /// instead of under the text cursor (the tree's `v` preview).
    pub beside_tree: bool,
    /// Drawn at this screen cell instead of the text cursor: hover shown
    /// for the word under the mouse pointer.
    pub at_screen: Option<(usize, usize)>,
    /// Cursor, visual selection and pending keys of a text float.
    pub view: TextView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowStyle {
    Text,
    /// The previewed location's own line.
    Target,
    ListItem,
    ListSelected,
    /// Separator between the location list and the preview.
    Rule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloatRow {
    pub text: String,
    pub style: RowStyle,
}

impl Float {
    pub fn text(title: impl Into<String>, lines: Vec<String>, anchor: (u64, usize, usize)) -> Self {
        // Tabs become spaces so a char is a cell (bar wide glyphs) and the
        // cursor, wrapping and selection all agree on columns.
        let lines = lines.into_iter().map(|l| l.replace('\t', "    ")).collect();
        Float {
            title: title.into(),
            body: FloatBody::Text(lines),
            top: 0,
            focused: true,
            anchor,
            beside_tree: false,
            at_screen: None,
            view: TextView::default(),
        }
    }

    pub fn peek(
        title: impl Into<String>,
        entries: Vec<Entry>,
        anchor: (u64, usize, usize),
    ) -> Self {
        let top = entries
            .first()
            .map_or(0, |e| e.line.saturating_sub(PEEK_CONTEXT_BEFORE));
        Float {
            title: title.into(),
            body: FloatBody::Peek {
                entries,
                selected: 0,
            },
            top,
            focused: true,
            anchor,
            beside_tree: false,
            at_screen: None,
            view: TextView::default(),
        }
    }

    /// The entry a peek is previewing (and Enter would open).
    pub fn selected_entry(&self) -> Option<&Entry> {
        match &self.body {
            FloatBody::Peek { entries, selected } => entries.get(*selected),
            FloatBody::Text(_) => None,
            FloatBody::Terminal { .. } => None,
        }
    }

    /// Rows of the location list shown above the preview: none for a
    /// single location, otherwise up to half the content height (at least
    /// one, leaving room for the rule and a preview row) -- the same split
    /// the results list uses with its preview on.
    pub fn list_rows(&self, height: usize) -> usize {
        match &self.body {
            FloatBody::Peek { entries, .. } if entries.len() > 1 => entries
                .len()
                .min((height / 2).max(1))
                .min(height.saturating_sub(2)),
            _ => 0,
        }
    }

    /// Content rows needed to show everything without scrolling, capped at
    /// `MAX_INNER_HEIGHT` -- a two-line hover doesn't get a 14-row box.
    pub fn wanted_height(&self, source_len: usize) -> usize {
        let want = match &self.body {
            FloatBody::Text(lines) => lines.len(),
            FloatBody::Terminal { .. } => MAX_INNER_HEIGHT,
            // The whole file, not just what's below `top`, so the box
            // doesn't change height as j/k moves the selection.
            FloatBody::Peek { entries, .. } if entries.len() > 1 => {
                self.list_rows(MAX_INNER_HEIGHT) + 1 + source_len
            }
            FloatBody::Peek { .. } => source_len.saturating_sub(self.top),
        };
        want.clamp(1, MAX_INNER_HEIGHT)
    }

    /// The content rows for a `height`-row float. `source` is the selected
    /// entry's file (ignored for a text float); `root` shortens list paths.
    pub fn rows(&self, source: &[String], root: &Path, height: usize) -> Vec<FloatRow> {
        let row = |text: String, style| FloatRow { text, style };
        let mut out = Vec::with_capacity(height);
        let (lines, target) = match &self.body {
            FloatBody::Text(lines) => (lines.as_slice(), None),
            FloatBody::Terminal { .. } => (&[][..], None),
            FloatBody::Peek { entries, selected } => {
                let list = self.list_rows(height);
                if list > 0 {
                    let first = selected.saturating_sub(list - 1);
                    for (i, e) in entries.iter().enumerate().skip(first).take(list) {
                        let style = if i == *selected {
                            RowStyle::ListSelected
                        } else {
                            RowStyle::ListItem
                        };
                        out.push(row(list_label(e, root), style));
                    }
                    out.push(row(
                        format!("{}/{}", selected + 1, entries.len()),
                        RowStyle::Rule,
                    ));
                }
                (source, entries.get(*selected).map(|e| e.line))
            }
        };
        let numbered = target.is_some();
        for (n, line) in lines
            .iter()
            .enumerate()
            .skip(self.top)
            .take(height.saturating_sub(out.len()))
        {
            let style = if Some(n) == target {
                RowStyle::Target
            } else {
                RowStyle::Text
            };
            let text = if numbered {
                format!("{:>4} {line}", n + 1)
            } else {
                line.clone()
            };
            out.push(row(text, style));
        }
        out
    }

    /// Scrolls the text / preview by `delta` lines, keeping at least the
    /// last line visible.
    pub fn scroll(&mut self, delta: isize, len: usize) {
        let top = self.top as isize + delta;
        self.top = top.clamp(0, len.saturating_sub(1) as isize) as usize;
    }

    /// Moves a multi-location peek's selection, re-centering the preview
    /// on the newly selected entry. A text float or single location
    /// scrolls instead (returns false so the caller can).
    pub fn select(&mut self, delta: isize) -> bool {
        let FloatBody::Peek { entries, selected } = &mut self.body else {
            return false;
        };
        if entries.len() < 2 {
            return false;
        }
        let next = (*selected as isize + delta).clamp(0, entries.len() as isize - 1) as usize;
        *selected = next;
        self.top = entries[next].line.saturating_sub(PEEK_CONTEXT_BEFORE);
        true
    }
}

/// `path:line  text` for a location list row.
fn list_label(e: &Entry, root: &Path) -> String {
    match &e.path {
        Some(p) => format!(
            "{}:{}  {}",
            p.strip_prefix(root).unwrap_or(p).display(),
            e.line + 1,
            e.text.trim()
        ),
        None => e.text.clone(),
    }
}

/// Smallest float worth shrinking to rather than covering the cursor's
/// line: the border plus two content rows.
const MIN_HEIGHT: usize = 4;

/// Where a `w`x`h` float (border included) goes on a `screen_w`x`screen_h`
/// screen: just below the cursor cell if it fits above the message line,
/// else just above it, else shrunk into the roomier of the two sides, and
/// only when even that is too cramped, over the cursor line (clamped to
/// the top). Its left edge follows the cursor column, shifted left to stay
/// on screen.
pub fn place(cursor: (usize, usize), w: usize, h: usize, screen_w: usize, screen_h: usize) -> Rect {
    let w = w.min(screen_w);
    // The bottom row is the message line; never cover it.
    let usable = screen_h.saturating_sub(1);
    let mut h = h.min(usable);
    let x = cursor.0.min(screen_w - w);
    let below = usable.saturating_sub(cursor.1 + 1);
    let above = cursor.1.min(usable);
    let y = if h <= below {
        cursor.1 + 1
    } else if h <= above {
        cursor.1 - h
    } else if below.max(above) >= MIN_HEIGHT {
        if below >= above {
            h = below;
            cursor.1 + 1
        } else {
            h = above;
            0
        }
    } else {
        usable - h
    };
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// Outer width for a float on a `screen_w`-column screen: most of the
/// screen, capped so a wide terminal doesn't get a wall of text.
pub fn outer_width(screen_w: usize) -> usize {
    (screen_w * 4 / 5).clamp(screen_w.min(24), 100)
}

/// Key handling while a float is focused. Everything is consumed -- a
/// focused float is modal, like the results list -- except that `:` falls
/// through so commands still work (the float is unfocused first).
pub fn handle(ed: &mut Editor, key: Key) -> bool {
    let terminal_id = ed.float.as_ref().and_then(|f| match &f.body {
        FloatBody::Terminal { terminal_id } => Some(*terminal_id),
        _ => None,
    });
    if let Some(id) = terminal_id {
        if matches!(key, Key::Ctrl('\\' | '4')) {
            ed.toggle_terminal_float();
            return true;
        }
        match key {
            Key::Esc | Key::Ctrl('q') => {
                ed.close_float();
            }
            Key::Ctrl('w') => {
                if let Some(f) = ed.float.as_mut() {
                    f.focused = false;
                }
            }
            _ => crate::pty::write_terminal_key(ed, id, key),
        }
        return true;
    }
    if matches!(ed.float.as_ref().map(|f| &f.body), Some(FloatBody::Text(_))) {
        return handle_text(ed, key);
    }
    let Some(f) = ed.float.as_mut() else {
        return false;
    };
    let half = (MAX_INNER_HEIGHT / 2) as isize;
    let source_len = |ed: &Editor| -> usize {
        match ed.float.as_ref().map(|f| &f.body) {
            Some(FloatBody::Text(lines)) => lines.len(),
            _ => ed
                .float
                .as_ref()
                .and_then(Float::selected_entry)
                .and_then(|e| e.path.clone())
                .map_or(0, |p| ed.preview_source_lines(&p).len()),
        }
    };
    match key {
        Key::Esc | Key::Char('q') => ed.float = None,
        Key::Tab | Key::Ctrl('w') => f.focused = false,
        Key::Char(':') => {
            f.focused = false;
            return false;
        }
        Key::Char('j') | Key::Down => {
            if !f.select(1) {
                let len = source_len(ed);
                if let Some(f) = ed.float.as_mut() {
                    f.scroll(1, len);
                }
            }
        }
        Key::Char('k') | Key::Up => {
            if !f.select(-1) {
                let len = source_len(ed);
                if let Some(f) = ed.float.as_mut() {
                    f.scroll(-1, len);
                }
            }
        }
        Key::Ctrl('e') | Key::Ctrl('y') | Key::Ctrl('d') | Key::Ctrl('u') => {
            let delta = match key {
                Key::Ctrl('e') => 1,
                Key::Ctrl('y') => -1,
                Key::Ctrl('d') => half,
                _ => -half,
            };
            let len = source_len(ed);
            if let Some(f) = ed.float.as_mut() {
                f.scroll(delta, len);
            }
        }
        Key::Enter | Key::Char('o') => open_selected(ed, None),
        Key::Char('s') => open_selected(ed, Some(false)),
        Key::Char('v') => open_selected(ed, Some(true)),
        _ => {}
    }
    true
}

/// Opens the peek's selected location (in the current window, or a
/// horizontal/vertical split) and closes the float. Goes through the
/// results list so the jump is recorded and the locations stay
/// retrievable afterwards (`:resume`, Ctrl-Q), exactly like `gd`'s list.
fn open_selected(ed: &mut Editor, split: Option<bool>) {
    let Some(f) = ed.float.take() else {
        return;
    };
    let FloatBody::Peek { entries, selected } = f.body else {
        // A text float has nothing to open; Enter just dismisses it.
        return;
    };
    let mut r = Results::new(f.title, entries);
    r.cursor = selected;
    ed.results = Some(r);
    match split {
        None => ed.open_result(),
        Some(vertical) => ed.open_result_split(vertical),
    }
}

impl Editor {
    pub fn open_terminal_float(&mut self) {
        self.close_float();
        let rows = self.screen_rows.max(1);
        let cols = self.screen_cols.max(1);
        let inner_rows = ((rows * 2 / 3)
            .clamp(6, 24)
            .min(rows.saturating_sub(5).max(1))) as u16;
        let inner_cols = crate::float::outer_width(cols).saturating_sub(2).max(1) as u16;
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        match crate::pty::PtySession::spawn(&[shell], &self.project_root, inner_rows, inner_cols) {
            Ok(session) => {
                let id = session.id;
                let title = session.title.clone();
                self.terminals.push(session);
                self.floating_terminal_id = Some(id);
                self.show_terminal_float(id, &title);
            }
            Err(e) => self.set_message(format!("Could not start terminal: {e}")),
        }
    }

    pub fn toggle_terminal_float(&mut self) {
        if let Some(id) = self.float.as_ref().and_then(|f| match f.body {
            FloatBody::Terminal { terminal_id } => Some(terminal_id),
            _ => None,
        }) {
            self.float = None;
            self.floating_terminal_id = Some(id);
            self.set_message("Terminal hidden · Ctrl-\\ to reopen · Esc closes it");
            return;
        }
        if let Some(id) = self
            .floating_terminal_id
            .filter(|id| self.terminals.iter().any(|p| p.id == *id))
        {
            let title = self
                .terminals
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.title.clone())
                .unwrap_or_default();
            self.close_float();
            self.show_terminal_float(id, &title);
        } else {
            self.floating_terminal_id = None;
            self.open_terminal_float();
        }
    }

    fn show_terminal_float(&mut self, id: u64, title: &str) {
        self.float = Some(Float {
            title: format!("Terminal: {title}"),
            body: FloatBody::Terminal { terminal_id: id },
            top: 0,
            focused: true,
            anchor: self.float_anchor(),
            beside_tree: false,
            at_screen: None,
            view: TextView::default(),
        });
        self.mode = crate::mode::Mode::Normal;
        self.set_message("Floating terminal · Esc closes · Ctrl-W unfocuses");
    }
    /// Opens a peek float over the cursor for `entries` (already resolved
    /// to char columns and line text), or reports there's nothing to show.
    pub fn open_peek(&mut self, title: &str, entries: Vec<Entry>) {
        // A late reply after the user moved on to Insert, a picker, ...:
        // a float would only cover what they're doing now.
        if self.mode != crate::mode::Mode::Normal {
            return;
        }
        if entries.is_empty() {
            self.set_message(format!("No {} found", title.to_lowercase()));
            return;
        }
        let title = if entries.len() > 1 {
            format!("{title} — {}", entries.len())
        } else {
            title.to_string()
        };
        self.dismiss_float();
        self.float = Some(Float::peek(title, entries, self.float_anchor()));
    }

    /// Opens a plain text float over the cursor.
    pub fn open_text_float(&mut self, title: &str, text: &str) {
        if self.mode != crate::mode::Mode::Normal {
            return;
        }
        let lines = tidy_doc_lines(text);
        if lines.is_empty() {
            self.set_message(format!("No {}", title.to_lowercase()));
            return;
        }
        self.dismiss_float();
        self.float = Some(Float::text(title, lines, self.float_anchor()));
    }

    pub fn float_anchor(&self) -> (u64, usize, usize) {
        let (line, col) = self.cursor();
        (self.buf().id, line, col)
    }

    /// `,pf`: refocus a float left open in the background.
    pub fn focus_float(&mut self) {
        match self.float.as_mut() {
            Some(f) => f.focused = true,
            None => self.set_message("No floating window"),
        }
    }

    pub fn close_float(&mut self) {
        let terminal_id = self.float.take().and_then(|f| match f.body {
            FloatBody::Terminal { terminal_id } => Some(terminal_id),
            _ => None,
        });
        if let Some(id) = terminal_id {
            // In case the terminal was active --> I don't want to close it.
            // We can toggle the terminal instead.
            // self.toggle_terminal_float();
            self.float = None;
            self.floating_terminal_id = Some(id);
            // if self.floating_terminal_id == Some(id) {
            //     self.floating_terminal_id = None;
            // }
            // self.shutdown_terminal(id);
        }
    }

    /// Takes the float off screen without the user asking to close it (a
    /// mode change, the cursor moving, another float taking its place). A
    /// terminal float is only hidden: its shell keeps running, and Ctrl-\
    /// brings it back with its output. Esc / Ctrl-Q in the focused float
    /// still close it (`close_float`).
    pub fn dismiss_float(&mut self) {
        let terminal_id = self.float.as_ref().and_then(|f| match f.body {
            FloatBody::Terminal { terminal_id } => Some(terminal_id),
            _ => None,
        });
        match terminal_id {
            Some(id) => {
                self.float = None;
                self.floating_terminal_id = Some(id);
                self.set_message("Terminal hidden · Ctrl-\\ to reopen");
            }
            None => self.close_float(),
        }
    }

    /// Called after every key: any float closes once Normal mode is left
    /// (a command, Insert, a picker), and an unfocused one is also tied to
    /// where it was opened, closing once the cursor moves or the buffer
    /// changes -- like a hover in other editors.
    pub fn maybe_dismiss_float(&mut self) {
        let Some(f) = &self.float else {
            return;
        };
        if self.mode != crate::mode::Mode::Normal || (!f.focused && self.float_anchor() != f.anchor)
        {
            self.dismiss_float();
        }
    }
}

/// Blank columns kept inside the border on each side of a text float.
pub const TEXT_PAD_X: usize = 2;
/// Blank rows kept inside the border above and below a text float's text.
pub const TEXT_PAD_Y: usize = 1;
/// Narrowest text float (border included), so a one-word hover still
/// reads as a box.
const MIN_TEXT_WIDTH: usize = 24;

/// Hover text as shown: blank lines trimmed from both ends and runs of
/// blank lines collapsed to one.
fn tidy_doc_lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        out.push(line.to_string());
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out
}

fn cw(c: char) -> usize {
    UnicodeWidthChar::width(c).unwrap_or(0)
}

/// One screen row of a wrapped text float: chars `start..end` of `line`.
/// A line's rows cover it without gaps, so a cursor column always falls in
/// exactly one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrapRow {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// Word-wraps `lines` to `width` cells: breaks after the last space that
/// fits (the spaces stay at the end of the row), mid-word only when a word
/// is wider than the row. An empty line is one empty row.
pub fn wrap_rows(lines: &[String], width: usize) -> Vec<WrapRow> {
    let width = width.max(1);
    let mut out = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        if n == 0 {
            out.push(WrapRow {
                line,
                start: 0,
                end: 0,
            });
            continue;
        }
        let mut start = 0;
        while start < n {
            let mut cells = 0;
            let mut end = start;
            while end < n {
                let w = cw(chars[end]);
                if cells + w > width && end > start {
                    break;
                }
                cells += w;
                end += 1;
            }
            if end < n {
                if chars[end] == ' ' {
                    while end < n && chars[end] == ' ' {
                        end += 1;
                    }
                } else if let Some(sp) = (start + 1..end).rev().find(|&i| chars[i] == ' ') {
                    end = sp + 1;
                }
            }
            out.push(WrapRow { line, start, end });
            start = end;
        }
    }
    out
}

/// A visual selection in a text float: from `anchor` to the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Visual {
    pub linewise: bool,
    pub anchor: (usize, usize),
}

/// The vim-ish reading state of a text float (hover docs, ...): a cursor
/// as `(line, char)` in the unwrapped text, so it survives a re-wrap.
#[derive(Clone, Debug, Default)]
pub struct TextView {
    pub cursor: (usize, usize),
    /// Screen column `j`/`k` aim for (`usize::MAX` after `$`).
    want_x: Option<usize>,
    pub visual: Option<Visual>,
    /// `g` or `y` waiting for its second key.
    pending: Option<char>,
    count: usize,
    /// `(wrap width, text rows)` of the last paint, which key handling
    /// needs to move by screen rows. `(0, 0)` before the first paint.
    pub layout: Cell<(usize, usize)>,
}

/// An ordered visual selection: `(from, to, linewise)`, both ends inclusive.
type Selection = ((usize, usize), (usize, usize), bool);

/// What a key in a focused text float asks of the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextAction {
    None,
    Close,
    Unfocus,
    /// Not the float's key: unfocus and let the editor have it (`:`).
    PassThrough,
    Yank {
        text: String,
        linewise: bool,
    },
}

/// Character class for word motions: 0 blank, 1 word, 2 punctuation.
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

impl Float {
    /// Lines of a text float (empty for other kinds).
    pub fn text_lines(&self) -> &[String] {
        match &self.body {
            FloatBody::Text(lines) => lines,
            _ => &[],
        }
    }

    /// Hints shown on the bottom border of a text float.
    pub fn text_hints(&self) -> &'static str {
        if !self.focused {
            ",pf focus · Esc close"
        } else if self.view.visual.is_some() {
            "VISUAL · y yank · Esc cancel"
        } else {
            "q close · v/V select · y yank"
        }
    }

    /// `(outer width, inner height)` of a text float fitted to its content
    /// plus margins, within `max_w` columns and `max_h` content rows.
    pub fn text_box(&self, max_w: usize, max_h: usize) -> (usize, usize) {
        let lines = self.text_lines();
        let chrome = 2 + 2 * TEXT_PAD_X;
        let content = lines
            .iter()
            .map(|l| l.chars().map(cw).sum::<usize>())
            .max()
            .unwrap_or(0);
        let label = |s: &str| s.chars().map(cw).sum::<usize>() + 5;
        let min_w = label(&self.title)
            .max(label("VISUAL · y yank · Esc cancel"))
            .max(label("q close · v/V select · y yank"))
            .max(MIN_TEXT_WIDTH);
        let w = (content + chrome).max(min_w).min(max_w);
        let rows = wrap_rows(lines, w.saturating_sub(chrome)).len();
        (w, (rows + 2 * TEXT_PAD_Y).clamp(1, max_h.max(1)))
    }

    /// The `[start, end)` chars of `line` the visual selection covers.
    pub fn selected_cols(&self, line: usize) -> Option<(usize, usize)> {
        let ((l0, c0), (l1, c1), linewise) = self.selection()?;
        if line < l0 || line > l1 {
            return None;
        }
        let len = self.text_lines().get(line).map_or(0, |l| l.chars().count());
        if linewise {
            return Some((0, len.max(1)));
        }
        let s = if line == l0 { c0 } else { 0 };
        let e = if line == l1 { c1 + 1 } else { len.max(1) };
        Some((s, e))
    }

    /// The visual selection, ordered: `(from, to, linewise)`.
    fn selection(&self) -> Option<Selection> {
        let v = self.view.visual?;
        let (a, b) = if v.anchor <= self.view.cursor {
            (v.anchor, self.view.cursor)
        } else {
            (self.view.cursor, v.anchor)
        };
        Some((a, b, v.linewise))
    }

    fn selection_text(&self) -> Option<(String, bool)> {
        let ((l0, c0), (l1, c1), linewise) = self.selection()?;
        let lines = self.text_lines();
        if linewise {
            return Some((lines[l0..=l1].join("\n") + "\n", true));
        }
        let mut out = Vec::new();
        for (l, line) in lines.iter().enumerate().take(l1 + 1).skip(l0) {
            let chars: Vec<char> = line.chars().collect();
            let s = if l == l0 { c0.min(chars.len()) } else { 0 };
            let e = if l == l1 {
                (c1 + 1).min(chars.len())
            } else {
                chars.len()
            };
            out.push(chars[s..e.max(s)].iter().collect::<String>());
        }
        Some((out.join("\n"), false))
    }

    /// Handles a key in a focused text float: vim motions over the wrapped
    /// text (`j`/`k` move by screen row, like `gj`/`gk`), `v`/`V` select,
    /// `y` yanks.
    pub fn text_key(&mut self, key: Key) -> TextAction {
        let (width, height) = self.view.layout.get();
        let width = if width == 0 { 80 } else { width };
        let height = if height == 0 {
            MAX_INNER_HEIGHT
        } else {
            height
        }
        .max(1);
        let lines = self.text_lines().to_vec();
        if lines.is_empty() {
            return match key {
                Key::Char(':') => TextAction::PassThrough,
                _ => TextAction::Close,
            };
        }
        let rows = wrap_rows(&lines, width);
        let len = |l: usize| lines[l].chars().count();
        let last_col = |l: usize| len(l).saturating_sub(1);
        let row_of = |(l, c): (usize, usize)| {
            rows.iter()
                .rposition(|r| r.line == l && r.start <= c)
                .unwrap_or(0)
        };
        let x_of = |(l, c): (usize, usize)| {
            let r = rows[row_of((l, c))];
            lines[l]
                .chars()
                .skip(r.start)
                .take(c - r.start)
                .map(cw)
                .sum::<usize>()
        };
        // The char of row `ri` under screen column `x`.
        let at_x = |ri: usize, x: usize| {
            let r = rows[ri];
            let mut col = r.start;
            let mut acc = 0;
            for (i, c) in lines[r.line]
                .chars()
                .enumerate()
                .skip(r.start)
                .take(r.end - r.start)
            {
                if acc > x {
                    break;
                }
                col = i;
                acc += cw(c);
            }
            (r.line, col.min(last_col(r.line)))
        };

        if let Some(p) = self.view.pending.take() {
            let n = std::mem::take(&mut self.view.count);
            match (p, key) {
                ('g', Key::Char('g')) => {
                    let l = n.max(1).min(lines.len()) - 1;
                    self.view.cursor = (l, first_non_blank(&lines[l]));
                    self.view.want_x = None;
                }
                ('y', Key::Char('y')) => {
                    let l = self.view.cursor.0;
                    let end = (l + n.max(1)).min(lines.len());
                    return TextAction::Yank {
                        text: lines[l..end].join("\n") + "\n",
                        linewise: true,
                    };
                }
                _ => {}
            }
            self.follow_cursor(&rows, height);
            return TextAction::None;
        }
        if let Key::Char(c @ '0'..='9') = key {
            if c != '0' || self.view.count > 0 {
                self.view.count = (self.view.count * 10 + (c as usize - '0' as usize)).min(99_999);
                return TextAction::None;
            }
        }
        let raw = std::mem::take(&mut self.view.count);
        let n = raw.max(1);
        let cur = self.view.cursor;
        let mut keep_want = false;
        let mut follow_top = false;
        match key {
            Key::Esc if self.view.visual.is_some() => self.view.visual = None,
            Key::Esc | Key::Char('q') | Key::Ctrl('c') | Key::Enter => return TextAction::Close,
            Key::Tab | Key::Ctrl('w') => return TextAction::Unfocus,
            Key::Char(':') => return TextAction::PassThrough,
            Key::Char('h') | Key::Left | Key::Backspace => {
                self.view.cursor.1 = cur.1.saturating_sub(n);
            }
            Key::Char('l') | Key::Right | Key::Char(' ') => {
                self.view.cursor.1 = (cur.1 + n).min(last_col(cur.0));
            }
            Key::Char('j')
            | Key::Down
            | Key::Ctrl('n')
            | Key::Char('k')
            | Key::Up
            | Key::Ctrl('p') => {
                let down = matches!(key, Key::Char('j') | Key::Down | Key::Ctrl('n'));
                let ri = row_of(cur);
                let to = if down {
                    (ri + n).min(rows.len() - 1)
                } else {
                    ri.saturating_sub(n)
                };
                let x = *self.view.want_x.get_or_insert(x_of(cur));
                self.view.cursor = at_x(to, x);
                keep_want = true;
            }
            Key::Char('0') | Key::Home => self.view.cursor.1 = 0,
            Key::Char('^') => self.view.cursor.1 = first_non_blank(&lines[cur.0]),
            Key::Char('$') | Key::End => {
                let l = (cur.0 + n - 1).min(lines.len() - 1);
                self.view.cursor = (l, last_col(l));
                self.view.want_x = Some(usize::MAX);
                keep_want = true;
            }
            Key::Char(c @ ('w' | 'W' | 'b' | 'B' | 'e' | 'E')) => {
                let mut p = cur;
                for _ in 0..n {
                    p = word_motion(&lines, p, c);
                }
                self.view.cursor = p;
            }
            Key::Char('G') => {
                let l = if raw > 0 {
                    raw.min(lines.len()) - 1
                } else {
                    lines.len() - 1
                };
                self.view.cursor = (l, first_non_blank(&lines[l]));
            }
            Key::Char(c @ ('g' | 'y')) if c == 'g' || self.view.visual.is_none() => {
                self.view.pending = Some(c);
                self.view.count = raw;
                return TextAction::None;
            }
            Key::Char('H' | 'M' | 'L') => {
                let top = self.top.min(rows.len() - 1);
                let bottom = (top + height - 1).min(rows.len() - 1);
                let ri = match key {
                    Key::Char('H') => top,
                    Key::Char('L') => bottom,
                    _ => (top + bottom) / 2,
                };
                self.view.cursor = at_x(ri, 0);
            }
            Key::Ctrl('d' | 'u' | 'f' | 'b' | 'e' | 'y') => {
                let page = match key {
                    Key::Ctrl('d' | 'u') => (height / 2).max(1),
                    Key::Ctrl('f' | 'b') => height.saturating_sub(2).max(1),
                    _ => n,
                } as isize;
                let delta = if matches!(key, Key::Ctrl('u' | 'b' | 'y')) {
                    -page
                } else {
                    page
                };
                let max_top = rows.len().saturating_sub(height) as isize;
                self.top = (self.top as isize + delta).clamp(0, max_top) as usize;
                if matches!(key, Key::Ctrl('e' | 'y')) {
                    follow_top = true;
                } else {
                    let ri = (row_of(cur) as isize + delta).clamp(0, rows.len() as isize - 1);
                    let x = *self.view.want_x.get_or_insert(x_of(cur));
                    self.view.cursor = at_x(ri as usize, x);
                    keep_want = true;
                }
            }
            Key::Char(c @ ('v' | 'V')) => {
                let linewise = c == 'V';
                self.view.visual = match self.view.visual {
                    Some(v) if v.linewise == linewise => None,
                    Some(v) => Some(Visual { linewise, ..v }),
                    None => Some(Visual {
                        linewise,
                        anchor: cur,
                    }),
                };
            }
            Key::Char('o') if self.view.visual.is_some() => {
                if let Some(v) = self.view.visual.as_mut() {
                    self.view.cursor = std::mem::replace(&mut v.anchor, cur);
                }
            }
            Key::Char('y' | 'Y') if self.view.visual.is_some() => {
                let (text, linewise) = self.selection_text().unwrap_or_default();
                let start = self.selection().map_or(cur, |s| s.0);
                self.view.visual = None;
                self.view.cursor = if linewise {
                    (start.0, cur.1.min(last_col(start.0)))
                } else {
                    start
                };
                self.follow_cursor(&rows, height);
                return TextAction::Yank { text, linewise };
            }
            Key::Char('Y') => {
                let end = (cur.0 + n).min(lines.len());
                return TextAction::Yank {
                    text: lines[cur.0..end].join("\n") + "\n",
                    linewise: true,
                };
            }
            _ => {}
        }
        if !keep_want {
            self.view.want_x = None;
        }
        if follow_top {
            // Scrolling drags the cursor along to stay on screen.
            let ri = row_of(self.view.cursor);
            let lo = self.top;
            let hi = (self.top + height - 1).min(rows.len() - 1);
            if ri < lo || ri > hi {
                let x = x_of(self.view.cursor);
                self.view.cursor = at_x(ri.clamp(lo, hi), x);
            }
        } else {
            self.follow_cursor(&rows, height);
        }
        TextAction::None
    }

    /// Scrolls just enough to keep the cursor's row among the `height`
    /// visible ones.
    fn follow_cursor(&mut self, rows: &[WrapRow], height: usize) {
        let (l, c) = self.view.cursor;
        let ri = rows
            .iter()
            .rposition(|r| r.line == l && r.start <= c)
            .unwrap_or(0);
        if ri < self.top {
            self.top = ri;
        } else if ri >= self.top + height {
            self.top = ri + 1 - height;
        }
    }
}

fn first_non_blank(line: &str) -> usize {
    line.chars().position(|c| !c.is_whitespace()).unwrap_or(0)
}

/// One `w`/`b`/`e` (or `W`/`B`/`E`) step from `p` over `lines`, with line
/// breaks counting as blanks and an empty line as a word of its own.
fn word_motion(lines: &[String], p: (usize, usize), motion: char) -> (usize, usize) {
    let big = motion.is_ascii_uppercase();
    // Flattened positions; `None` marks the break between two lines.
    let mut pos: Vec<Option<(usize, usize)>> = Vec::new();
    let mut cls: Vec<u8> = Vec::new();
    let mut here = 0;
    for (l, line) in lines.iter().enumerate() {
        if l > 0 {
            pos.push(None);
            cls.push(0);
        }
        if line.is_empty() {
            if (l, 0) == p {
                here = pos.len();
            }
            pos.push(Some((l, 0)));
            cls.push(3);
        }
        for (c, ch) in line.chars().enumerate() {
            if (l, c) == p {
                here = pos.len();
            }
            pos.push(Some((l, c)));
            cls.push(class(ch, big));
        }
    }
    let n = pos.len();
    let mut i = here;
    match motion.to_ascii_lowercase() {
        'w' => {
            let c = cls[i];
            if c != 0 {
                while i < n && cls[i] == c && pos[i].is_some() {
                    i += 1;
                }
            }
            while i < n && cls[i] == 0 {
                i += 1;
            }
            if i >= n {
                i = n - 1;
            }
        }
        'e' => {
            if i + 1 < n {
                i += 1;
            }
            while i + 1 < n && cls[i] == 0 {
                i += 1;
            }
            let c = cls[i];
            while i + 1 < n && cls[i + 1] == c && c != 0 && c != 3 {
                i += 1;
            }
        }
        _ => {
            i = i.saturating_sub(1);
            while i > 0 && cls[i] == 0 {
                i -= 1;
            }
            let c = cls[i];
            while i > 0 && cls[i - 1] == c && c != 3 {
                i -= 1;
            }
        }
    }
    pos[i].unwrap_or(p)
}

/// Key handling for a focused text float; see `Float::text_key`.
fn handle_text(ed: &mut Editor, key: Key) -> bool {
    let Some(f) = ed.float.as_mut() else {
        return false;
    };
    match f.text_key(key) {
        TextAction::None => {}
        TextAction::Close => ed.close_float(),
        TextAction::Unfocus => f.focused = false,
        TextAction::PassThrough => {
            f.focused = false;
            return false;
        }
        TextAction::Yank { text, linewise } => {
            if !ed.config.clipboard_unnamedplus {
                crate::clipboard::copy(&text);
            }
            let n = text.trim_end_matches('\n').lines().count().max(1);
            let chars = text.chars().count();
            ed.registers.yank(None, text, linewise);
            ed.set_message(match (linewise, n) {
                (true, 1) => "Yanked 1 line".to_string(),
                (true, _) => format!("Yanked {n} lines"),
                (false, _) => format!("Yanked {chars} chars"),
            });
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(line: usize, text: &str) -> Entry {
        Entry::location(PathBuf::from("/p/src/a.rs"), line, 0, text)
    }

    fn src(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("line{i}")).collect()
    }

    #[test]
    fn single_peek_previews_source_from_just_above_the_target() {
        let f = Float::peek("Definition", vec![entry(10, "")], (0, 0, 0));
        let rows = f.rows(&src(30), Path::new("/p"), 5);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].text, "   9 line8");
        assert_eq!(rows[2].text, "  11 line10");
        assert_eq!(rows[2].style, RowStyle::Target);
        assert!(rows
            .iter()
            .enumerate()
            .all(|(i, r)| (i == 2) == (r.style == RowStyle::Target)));
    }

    #[test]
    fn target_near_the_top_of_the_file_does_not_underflow() {
        let f = Float::peek("Definition", vec![entry(0, "")], (0, 0, 0));
        assert_eq!(f.top, 0);
        let rows = f.rows(&src(3), Path::new("/p"), 10);
        assert_eq!(rows.len(), 3, "never pads past the end of the file");
        assert_eq!(rows[0].style, RowStyle::Target);
    }

    #[test]
    fn references_show_a_list_rule_and_preview_of_the_selection() {
        let mut f = Float::peek(
            "References",
            vec![entry(1, "  a()"), entry(5, "b"), entry(9, "c")],
            (0, 0, 0),
        );
        let rows = f.rows(&src(20), Path::new("/p"), 12);
        assert_eq!(f.list_rows(12), 3);
        assert_eq!(rows[0].text, "src/a.rs:2  a()");
        assert_eq!(rows[0].style, RowStyle::ListSelected);
        assert_eq!(rows[1].style, RowStyle::ListItem);
        assert_eq!(
            rows[3],
            FloatRow {
                text: "1/3".into(),
                style: RowStyle::Rule
            }
        );
        assert_eq!(rows.len(), 12);
        assert!(rows
            .iter()
            .any(|r| r.style == RowStyle::Target && r.text.ends_with("line1")));

        assert!(f.select(1));
        assert_eq!(f.top, 3, "preview re-centers on the new selection");
        let rows = f.rows(&src(20), Path::new("/p"), 12);
        assert_eq!(rows[1].style, RowStyle::ListSelected);
        assert!(rows
            .iter()
            .any(|r| r.style == RowStyle::Target && r.text.ends_with("line5")));

        // Clamped at both ends.
        f.select(10);
        assert!(matches!(f.body, FloatBody::Peek { selected: 2, .. }));
        f.select(-10);
        assert!(matches!(f.body, FloatBody::Peek { selected: 0, .. }));
    }

    #[test]
    fn a_long_reference_list_scrolls_to_keep_the_selection_visible() {
        let entries: Vec<Entry> = (0..20).map(|i| entry(i, "x")).collect();
        let mut f = Float::peek("References", entries, (0, 0, 0));
        f.select(15);
        let rows = f.rows(&src(30), Path::new("/p"), 12);
        let list = f.list_rows(12);
        assert_eq!(list, 6);
        assert_eq!(rows[list - 1].style, RowStyle::ListSelected);
        assert!(rows[list - 1].text.starts_with("src/a.rs:16"));
        assert_eq!(rows[list].text, "16/20");
    }

    #[test]
    fn single_location_and_text_floats_scroll_instead_of_selecting() {
        let mut f = Float::peek("Definition", vec![entry(4, "")], (0, 0, 0));
        assert!(!f.select(1));
        f.scroll(3, 10);
        assert_eq!(f.top, 5);
        f.scroll(100, 10);
        assert_eq!(f.top, 9, "keeps the last line visible");
        f.scroll(-100, 10);
        assert_eq!(f.top, 0);

        let mut t = Float::text("Hover", vec!["a".into(), "b".into()], (0, 0, 0));
        assert!(!t.select(1));
        assert_eq!(t.wanted_height(0), 2);
        t.scroll(1, 2);
        let rows = t.rows(&[], Path::new("/"), 5);
        assert_eq!(
            rows,
            vec![FloatRow {
                text: "b".into(),
                style: RowStyle::Text
            }]
        );
    }

    #[test]
    fn placement_prefers_below_then_above_and_stays_on_screen() {
        // Room below the cursor.
        let r = place((10, 2), 30, 8, 80, 24);
        assert_eq!((r.x, r.y, r.width, r.height), (10, 3, 30, 8));
        // Too close to the bottom: goes above.
        let r = place((70, 20), 30, 8, 80, 24);
        assert_eq!((r.x, r.y), (50, 12));
        // Neither fits: shrunk into the roomier side (below here, above
        // there) rather than covering the cursor line.
        let r = place((0, 5), 30, 20, 80, 24);
        assert_eq!((r.y, r.height), (6, 17));
        let r = place((0, 15), 30, 20, 80, 24);
        assert_eq!((r.y, r.height), (0, 15));
        let r = place((0, 0), 200, 50, 40, 12);
        assert_eq!((r.x, r.y, r.width, r.height), (0, 1, 40, 10));
        // Too cramped either side: over the cursor line, above the
        // message row.
        let r = place((0, 2), 30, 6, 30, 7);
        assert_eq!((r.y, r.height), (0, 6));
    }

    #[test]
    fn outer_width_is_most_of_a_narrow_screen_and_capped_on_a_wide_one() {
        assert_eq!(outer_width(40), 32);
        assert_eq!(outer_width(20), 20);
        assert_eq!(outer_width(300), 100);
    }

    fn doc(text: &str, width: usize, height: usize) -> Float {
        let f = Float::text(
            "Hover",
            text.lines().map(str::to_string).collect(),
            (0, 0, 0),
        );
        f.view.layout.set((width, height));
        f
    }

    fn press(f: &mut Float, keys: &str) -> TextAction {
        let mut last = TextAction::None;
        for c in keys.chars() {
            last = f.text_key(match c {
                '\x1b' => Key::Esc,
                c => Key::Char(c),
            });
        }
        last
    }

    #[test]
    fn wrap_breaks_at_spaces_and_mid_word_only_when_it_must() {
        let lines = vec![
            "aaa bbb ccc".to_string(),
            String::new(),
            "abcdefghij".to_string(),
        ];
        let rows = wrap_rows(&lines, 7);
        let spans: Vec<_> = rows.iter().map(|r| (r.line, r.start, r.end)).collect();
        assert_eq!(
            spans,
            vec![(0, 0, 8), (0, 8, 11), (1, 0, 0), (2, 0, 7), (2, 7, 10)]
        );
    }

    #[test]
    fn tidy_doc_lines_trims_and_collapses_blank_runs() {
        assert_eq!(
            tidy_doc_lines("\n\nfn a()  \n\n\n\ndocs\n\n"),
            vec!["fn a()", "", "docs"]
        );
        assert!(tidy_doc_lines(" \n\t\n").is_empty());
    }

    #[test]
    fn dollar_zero_caret_and_word_motions() {
        let mut f = doc("  fn foo(bar: u8)\nnext line", 80, 10);
        press(&mut f, "$");
        assert_eq!(f.view.cursor, (0, 16));
        press(&mut f, "0");
        assert_eq!(f.view.cursor, (0, 0));
        press(&mut f, "^");
        assert_eq!(f.view.cursor, (0, 2));
        press(&mut f, "w");
        assert_eq!(f.view.cursor, (0, 5), "fn -> foo");
        press(&mut f, "w");
        assert_eq!(f.view.cursor, (0, 8), "foo -> (");
        press(&mut f, "e");
        assert_eq!(
            f.view.cursor,
            (0, 11),
            "from a one-char word, e goes to the end of the next"
        );
        press(&mut f, "$w");
        assert_eq!(f.view.cursor, (1, 0), "w crosses the line break");
        press(&mut f, "b");
        assert_eq!(f.view.cursor, (0, 16));
        press(&mut f, "2W");
        assert_eq!(f.view.cursor, (1, 5));
        press(&mut f, "gg");
        assert_eq!(f.view.cursor, (0, 2));
        press(&mut f, "G");
        assert_eq!(f.view.cursor, (1, 0));
    }

    #[test]
    fn j_and_k_move_by_wrapped_row_keeping_the_column() {
        // Width 7: "aaa bbb ccc" wraps to "aaa bbb " / "ccc" (the space hangs).
        let mut f = doc("aaa bbb ccc\nxy", 7, 10);
        press(&mut f, "ll");
        press(&mut f, "j");
        assert_eq!(f.view.cursor, (0, 10), "second row of the same line");
        press(&mut f, "j");
        assert_eq!(f.view.cursor, (1, 1), "clamped to the short line");
        press(&mut f, "k");
        assert_eq!(f.view.cursor, (0, 10), "the wanted column comes back");
        press(&mut f, "$j");
        assert_eq!(f.view.cursor, (1, 1));
    }

    #[test]
    fn scrolling_follows_the_cursor() {
        let text: String = (0..30).map(|i| format!("line {i}\n")).collect();
        let mut f = doc(&text, 40, 5);
        press(&mut f, "7j");
        assert_eq!(f.view.cursor.0, 7);
        assert_eq!(f.top, 3);
        f.text_key(Key::Ctrl('d'));
        assert_eq!((f.view.cursor.0, f.top), (9, 5));
        press(&mut f, "G");
        assert_eq!(f.top, 25);
        f.text_key(Key::Ctrl('y'));
        f.text_key(Key::Ctrl('y'));
        assert_eq!(f.top, 23);
        assert_eq!(f.view.cursor.0, 27, "dragged back on screen");
    }

    #[test]
    fn visual_selection_yanks_charwise_and_linewise() {
        let mut f = doc("hello world\nsecond line\nthird", 80, 10);
        press(&mut f, "wvj");
        assert_eq!(f.selected_cols(0), Some((6, 11)));
        assert_eq!(f.selected_cols(1), Some((0, 7)));
        assert_eq!(f.selected_cols(2), None);
        assert_eq!(
            press(&mut f, "y"),
            TextAction::Yank {
                text: "world\nsecond ".into(),
                linewise: false
            }
        );
        assert!(f.view.visual.is_none());
        assert_eq!(f.view.cursor, (0, 6));
        assert_eq!(
            press(&mut f, "Vjy"),
            TextAction::Yank {
                text: "hello world\nsecond line\n".into(),
                linewise: true
            }
        );
        assert_eq!(
            press(&mut f, "jyy"),
            TextAction::Yank {
                text: "second line\n".into(),
                linewise: true
            }
        );
        // Esc leaves visual mode first, then closes.
        press(&mut f, "v");
        assert_eq!(press(&mut f, "\x1b"), TextAction::None);
        assert!(f.view.visual.is_none());
        assert_eq!(press(&mut f, "\x1b"), TextAction::Close);
    }

    #[test]
    fn text_box_fits_the_content_with_margins() {
        let f = doc("a short line", 0, 0);
        // Content 12 + 2*pad 2 + border 2 = 18, but the hints need more.
        let (w, h) = f.text_box(100, 20);
        assert_eq!(w, "q close · v/V select · y yank".chars().count() + 5);
        assert_eq!(h, 1 + 2 * TEXT_PAD_Y);
        let long = "word ".repeat(40);
        let f = doc(&long, 0, 0);
        let (w, h) = f.text_box(60, 20);
        assert_eq!(w, 60, "capped, then wrapped");
        assert_eq!(
            h,
            wrap_rows(f.text_lines(), 60 - 2 - 2 * TEXT_PAD_X).len() + 2 * TEXT_PAD_Y
        );
        assert_eq!(f.text_box(60, 3).1, 3, "height capped");
    }
}
