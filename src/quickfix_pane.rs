//! The quickfix window: the quickfix list shown in a split beside the code,
//! as Vim's `:copen` does, instead of the full-screen Results list.
//!
//! The pane is a `Window` with `quickfix` set. It has no buffer of its own:
//! it draws `Editor::quickfix` directly, so `:cnext`, `:vimgrep`, `:make`
//! and `:colder` show up in it at once, and its cursor is the list's
//! current entry. It docks at an edge of the screen with a fixed size
//! (`Layout::Split::fixed`), like the review contents: `:copen` at the
//! bottom, `:vert copen` on the right, `:topleft`/`:botright` to pick the
//! side, and `Ctrl-W H`/`J`/`K`/`L` move it while it is focused.
use crate::{editor::Editor, key::Key, windows::Layout};

/// Rows above the entries: the list's title and position.
pub const HEADER_ROWS: usize = 1;

/// The screen edge the quickfix window is docked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub fn vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
    /// The window is the split's second child (bottom or right).
    fn second(self) -> bool {
        matches!(self, Edge::Bottom | Edge::Right)
    }
    /// `Ctrl-W H`/`J`/`K`/`L`.
    pub fn from_window_key(c: char) -> Option<Self> {
        match c {
            'H' => Some(Edge::Left),
            'J' => Some(Edge::Bottom),
            'K' => Some(Edge::Top),
            'L' => Some(Edge::Right),
            _ => None,
        }
    }
    /// The edge for `vertical` (a left/right split) on the `first` side
    /// (top/left).
    fn of(vertical: bool, first: bool) -> Self {
        match (vertical, first) {
            (true, true) => Edge::Left,
            (true, false) => Edge::Right,
            (false, true) => Edge::Top,
            (false, false) => Edge::Bottom,
        }
    }
}

/// Where the quickfix window sits and how it is scrolled. Kept while the
/// window is closed, so it reopens where it was.
#[derive(Clone, Debug)]
pub struct QfPane {
    pub edge: Edge,
    /// Rows when docked at the top or bottom (Vim's default is 10).
    pub height: usize,
    /// Columns when docked at the left or right.
    pub width: usize,
    /// First entry shown.
    pub top: usize,
    /// Entry rows the pane showed on the last frame, for paging.
    pub rows: usize,
    /// The editing pane entries open into.
    pub last_edit: usize,
    pending_g: bool,
}

impl Default for QfPane {
    fn default() -> Self {
        Self {
            edge: Edge::Bottom,
            height: 10,
            width: 60,
            top: 0,
            rows: 10,
            last_edit: 0,
            pending_g: false,
        }
    }
}

impl QfPane {
    /// Scrolls so entry `cursor` of `len` is inside `rows` visible rows.
    pub fn ensure_visible(&mut self, cursor: usize, len: usize, rows: usize) {
        let rows = rows.max(1);
        self.rows = rows;
        if cursor < self.top {
            self.top = cursor;
        } else if cursor >= self.top + rows {
            self.top = cursor + 1 - rows;
        }
        self.top = self.top.min(len.saturating_sub(rows));
    }
}

/// A quickfix row's location and text, as Vim's quickfix window shows it:
/// `src/a.rs|12 col 5| the message`. Entries without a file show their text
/// only.
pub fn row_parts(entry: &crate::results::Entry, root: &std::path::Path) -> (String, String) {
    let text = entry.text.trim().to_string();
    match &entry.path {
        Some(p) if !entry.no_path_prefix => (
            format!(
                "{}|{} col {}|",
                p.strip_prefix(root).unwrap_or(p).display(),
                entry.line + 1,
                entry.col + 1
            ),
            text,
        ),
        _ => (String::new(), text),
    }
}

impl Editor {
    /// The quickfix window's pane index, if it is open in this tab.
    pub fn quickfix_window(&self) -> Option<usize> {
        self.windows.iter().position(|w| w.quickfix)
    }

    pub fn active_quickfix_window(&self) -> bool {
        self.windows
            .get(self.active_window)
            .is_some_and(|w| w.quickfix)
    }

    /// `:copen [N]`: opens the quickfix window (or moves to it) and focuses
    /// it. `N` is its height, or its width after `:vert`. `:vert`/`:hor`
    /// pick a left/right or top/bottom split; `:topleft`/`:botright` (and
    /// `:aboveleft`/`:belowright`) pick the side, top or bottom unless
    /// `:vert` is given too. With no modifier it opens where it was last
    /// (moved there with `Ctrl-W H`/`J`/`K`/`L`), at the bottom the first
    /// time.
    pub fn copen(&mut self, arg: &str) {
        let arg = arg.trim();
        let size = if arg.is_empty() {
            None
        } else {
            match arg.parse::<usize>() {
                Ok(n) if n > 0 => Some(n),
                _ => return self.set_message(format!("E488: Trailing characters: {arg}")),
            }
        };
        let current = self.qf_pane.edge;
        // `:topleft copen` without `:vert` is a top window, as in Vim; a
        // bare `:copen` reopens where the window was.
        let vertical = self.split_override.unwrap_or(if self.split_edge.is_some() {
            false
        } else {
            current.vertical()
        });
        let first = self
            .split_edge
            .unwrap_or(if vertical == current.vertical() {
                !current.second()
            } else {
                false
            });
        let edge = Edge::of(vertical, first);
        if let Some(n) = size {
            if edge.vertical() {
                self.qf_pane.width = n;
            } else {
                self.qf_pane.height = n;
            }
        }
        match self.quickfix_window() {
            Some(idx) => {
                if edge != current || size.is_some() {
                    self.dock_quickfix(idx, edge);
                }
                self.focus_window(idx);
            }
            None => {
                self.qf_pane.edge = edge;
                self.open_quickfix_window();
            }
        }
        if self.quickfix.as_ref().is_none_or(|r| r.entries.is_empty()) {
            self.set_message("Quickfix list is empty — :vimgrep, :make or Ctrl-Q fill it");
        }
    }

    /// `:cclose`: closes the quickfix window (and the full-screen list, if
    /// it is showing the quickfix list).
    pub fn cclose(&mut self) {
        if self.mode == crate::mode::Mode::Results
            && self.results.as_ref().is_some_and(|r| r.quickfix)
        {
            self.enter_normal();
        }
        self.close_quickfix_window();
    }

    /// `:cwindow`: opens the quickfix window when the list has entries,
    /// closes it when it has none.
    pub fn cwindow(&mut self, arg: &str) {
        if self
            .quickfix
            .as_ref()
            .is_some_and(|r| !r.entries.is_empty())
        {
            if self.quickfix_window().is_none() {
                self.copen(arg);
            }
        } else {
            self.close_quickfix_window();
        }
    }

    /// `,cq`: opens the quickfix window, or closes it when it is open.
    pub fn toggle_quickfix_window(&mut self) {
        if self.quickfix_window().is_some() {
            self.close_quickfix_window();
        } else {
            self.copen("");
        }
    }

    /// The layout with the quickfix window `idx` docked at its edge around
    /// `rest`.
    fn quickfix_layout(&self, idx: usize, rest: Layout) -> Layout {
        let edge = self.qf_pane.edge;
        let size = if edge.vertical() {
            self.qf_pane.width
        } else {
            self.qf_pane.height + HEADER_ROWS
        };
        let (first, second) = if edge.second() {
            (Box::new(rest), Box::new(Layout::Leaf(idx)))
        } else {
            (Box::new(Layout::Leaf(idx)), Box::new(rest))
        };
        Layout::Split {
            vertical: edge.vertical(),
            first,
            second,
            ratio: 0.5,
            fixed: Some((edge.second(), size)),
        }
    }

    fn open_quickfix_window(&mut self) {
        if self.windows.len() >= 32 {
            self.set_message("At most 32 panes are supported");
            return;
        }
        self.store_window();
        if self.windows.is_empty() {
            self.windows.push(self.capture_window());
            self.window_layout = Some(Layout::Leaf(0));
        }
        let edit = if crate::filetree::is_edit_window(&self.windows[self.active_window]) {
            Some(self.active_window)
        } else {
            self.windows
                .iter()
                .position(crate::filetree::is_edit_window)
        };
        let idx = self.windows.len();
        let mut w = self.capture_window();
        w.quickfix = true;
        self.windows.push(w);
        let rest = self.window_layout.take().unwrap_or(Layout::Leaf(0));
        self.window_layout = Some(self.quickfix_layout(idx, rest));
        self.qf_pane.last_edit = edit.unwrap_or(idx);
        self.qf_pane.top = 0;
        self.focus_window(idx);
    }

    /// Moves the open quickfix window `idx` to `edge`, keeping its size.
    pub fn dock_quickfix(&mut self, idx: usize, edge: Edge) {
        self.remember_quickfix_size(idx);
        self.qf_pane.edge = edge;
        self.store_window();
        let rest = self
            .window_layout
            .take()
            .and_then(|l| l.remove_keep_index(idx));
        self.window_layout = Some(match rest {
            Some(rest) => self.quickfix_layout(idx, rest),
            None => Layout::Leaf(idx),
        });
    }

    /// Keeps a mouse-dragged size for the next open or move.
    fn remember_quickfix_size(&mut self, idx: usize) {
        let Some(size) = self.window_layout.as_ref().and_then(|l| l.fixed_size(idx)) else {
            return;
        };
        if self.qf_pane.edge.vertical() {
            self.qf_pane.width = size;
        } else {
            self.qf_pane.height = size.saturating_sub(HEADER_ROWS).max(1);
        }
    }

    fn close_quickfix_window(&mut self) {
        let Some(idx) = self.quickfix_window() else {
            return;
        };
        self.remember_quickfix_size(idx);
        let back = Some(self.qf_pane.last_edit).filter(|&i| {
            i != idx
                && self
                    .windows
                    .get(i)
                    .is_some_and(crate::filetree::is_edit_window)
        });
        if self.windows.len() == 1 {
            self.windows.clear();
            self.window_layout = None;
            self.active_window = 0;
            self.enter_normal();
            return;
        }
        let was_active = self.active_window;
        self.active_window = idx;
        self.close_window();
        if self.windows.len() > 1 {
            // Back to the pane that had focus, or the one entries open into
            // when the quickfix window itself had it.
            let target = if was_active != idx {
                Some(was_active)
            } else {
                back
            };
            if let Some(b) = target {
                self.focus_window(if b > idx { b - 1 } else { b });
            }
        }
        self.enter_normal();
    }

    /// The pane quickfix entries open into: the one last used, else any
    /// editing pane, else a new one beside the quickfix window.
    fn quickfix_edit_window(&mut self) -> Option<usize> {
        let last = self.qf_pane.last_edit;
        if let Some(i) = Some(last)
            .filter(|&i| {
                self.windows
                    .get(i)
                    .is_some_and(crate::filetree::is_edit_window)
            })
            .or_else(|| {
                self.windows
                    .iter()
                    .position(crate::filetree::is_edit_window)
            })
        {
            return Some(i);
        }
        let qf = self.quickfix_window()?;
        if self.windows.len() >= 32 {
            return None;
        }
        let idx = self.windows.len();
        let mut w = self.capture_window();
        w.quickfix = false;
        w.file_tree = false;
        w.outline = false;
        w.review_toc = false;
        w.review_split = false;
        w.terminal = None;
        w.preview = false;
        self.windows.push(w);
        let rest = self
            .window_layout
            .take()
            .and_then(|l| l.remove_keep_index(qf))
            .map(|l| Layout::Split {
                vertical: true,
                first: Box::new(Layout::Leaf(idx)),
                second: Box::new(l),
                ratio: 0.5,
                fixed: None,
            })
            .unwrap_or(Layout::Leaf(idx));
        self.window_layout = Some(self.quickfix_layout(qf, rest));
        Some(idx)
    }

    /// Called every frame: remembers the editing pane last focused, which
    /// entries chosen in the quickfix window open into.
    pub fn sync_quickfix_window(&mut self) {
        if self.quickfix_window().is_none() {
            return;
        }
        let active = self.active_window;
        if self
            .windows
            .get(active)
            .is_some_and(crate::filetree::is_edit_window)
        {
            self.qf_pane.last_edit = active;
        }
    }

    /// Before a quickfix jump: leaves the quickfix window for the pane
    /// entries open into, so the file never loads into the list's pane.
    /// Returns the quickfix window's index when it had focus.
    pub(crate) fn leave_quickfix_window(&mut self) -> Option<usize> {
        if !self.active_quickfix_window() {
            return None;
        }
        let qf = self.active_window;
        let edit = self.quickfix_edit_window()?;
        self.focus_window(edit);
        Some(qf)
    }

    /// Moves the list's current entry to `idx` without jumping to it.
    fn quickfix_select(&mut self, idx: usize) {
        let Some(r) = self.quickfix.as_mut() else {
            return;
        };
        if r.entries.is_empty() {
            return;
        }
        r.cursor = idx.min(r.entries.len() - 1);
        let cursor = r.cursor;
        if let Some(slot) = self.quickfix_history.get_mut(self.quickfix_history_pos) {
            slot.cursor = cursor;
        }
    }

    fn quickfix_cursor(&self) -> Option<(usize, usize)> {
        self.quickfix
            .as_ref()
            .filter(|r| !r.entries.is_empty())
            .map(|r| (r.cursor, r.entries.len()))
    }

    /// Enter (or `o`): opens the current entry in the editing pane and
    /// focuses it. `stay` (`p`) keeps focus in the quickfix window.
    fn quickfix_open_current(&mut self, stay: bool) {
        let Some((cursor, _)) = self.quickfix_cursor() else {
            return;
        };
        let qf = self.quickfix_window();
        self.list_goto(false, cursor);
        if stay {
            if let Some(qf) = qf {
                self.focus_window(qf);
            }
        }
    }

    /// `Ctrl-V`/`Ctrl-X`: opens the current entry in a new vertical or
    /// horizontal split of the editing pane.
    fn quickfix_open_split(&mut self, vertical: bool) {
        let Some((cursor, _)) = self.quickfix_cursor() else {
            return;
        };
        if self.leave_quickfix_window().is_none() && self.active_quickfix_window() {
            return;
        }
        let mut r = self
            .quickfix
            .clone()
            .unwrap_or_else(|| crate::results::Results::new("Quickfix", Vec::new()));
        r.cursor = cursor;
        self.results = Some(r);
        self.open_result_split(vertical);
    }

    /// `F`: shows the quickfix list full-screen, with its filter, preview
    /// and multi-select.
    fn quickfix_full_screen(&mut self) {
        self.leave_quickfix_window();
        self.open_quickfix();
    }

    /// A click on row `row` of the quickfix window `pane`: the header does
    /// nothing; an entry row selects it and opens it in the editing pane.
    pub fn quickfix_click(&mut self, pane: usize, row: usize) {
        let Some(row) = row.checked_sub(HEADER_ROWS) else {
            return;
        };
        let idx = self.qf_pane.top + row;
        if self.quickfix_cursor().is_none_or(|(_, len)| idx >= len) {
            return;
        }
        if pane != self.active_window {
            self.focus_window(pane);
        }
        self.quickfix_select(idx);
        self.quickfix_open_current(false);
    }

    /// The mouse wheel over the quickfix window scrolls it, keeping the
    /// current entry on screen.
    pub fn quickfix_scroll(&mut self, delta: isize) {
        let Some((cursor, len)) = self.quickfix_cursor() else {
            return;
        };
        let rows = self.qf_pane.rows.max(1);
        let max_top = len.saturating_sub(rows);
        let top = self.qf_pane.top.saturating_add_signed(delta).min(max_top);
        self.qf_pane.top = top;
        let cursor = cursor.clamp(top, (top + rows).saturating_sub(1));
        self.quickfix_select(cursor);
    }
}

/// Keys in the focused quickfix window. The leader, `:` and `Ctrl-W` work
/// as anywhere else (the caller and `Editor::feed_key` route them).
pub fn handle_key(ed: &mut Editor, key: Key) {
    if std::mem::take(&mut ed.qf_pane.pending_g) && key == Key::Char('g') {
        ed.quickfix_select(0);
        return;
    }
    let (cursor, len) = ed.quickfix_cursor().unwrap_or((0, 0));
    let page = ed.qf_pane.rows.max(1);
    let half = (page / 2).max(1);
    match key {
        Key::Char('j') | Key::Down => ed.quickfix_select(cursor + 1),
        Key::Char('k') | Key::Up => ed.quickfix_select(cursor.saturating_sub(1)),
        Key::Char('g') => ed.qf_pane.pending_g = true,
        Key::Char('G') | Key::End => ed.quickfix_select(len.saturating_sub(1)),
        Key::Home => ed.quickfix_select(0),
        Key::Ctrl('d') => ed.quickfix_select(cursor + half),
        Key::Ctrl('u') => ed.quickfix_select(cursor.saturating_sub(half)),
        Key::Ctrl('f') | Key::PageDown => ed.quickfix_select(cursor + page),
        Key::Ctrl('b') | Key::PageUp => ed.quickfix_select(cursor.saturating_sub(page)),
        Key::Enter | Key::Char('o') => ed.quickfix_open_current(false),
        Key::Char('p') => ed.quickfix_open_current(true),
        Key::Ctrl('v') => ed.quickfix_open_split(true),
        Key::Ctrl('x') => ed.quickfix_open_split(false),
        Key::Char('<') => ed.quickfix_older(),
        Key::Char('>') => ed.quickfix_newer(),
        Key::Char('F') => ed.quickfix_full_screen(),
        Key::Char(':') => ed.enter_command(crate::mode::CommandKind::Ex),
        Key::Char('q') | Key::Esc => ed.close_quickfix_window(),
        Key::Char('?') => ed.set_message(
            "Quickfix: j/k move · Enter open · p open, stay · Ctrl-V/Ctrl-X split · \
             </> older/newer list · F full screen · Ctrl-W H/J/K/L move · q close",
        ),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_read_like_vims_quickfix_window() {
        let root = std::path::Path::new("/p");
        let e = crate::results::Entry::location(root.join("src/a.rs"), 11, 4, "  bad thing ");
        assert_eq!(
            row_parts(&e, root),
            ("src/a.rs|12 col 5|".to_string(), "bad thing".to_string())
        );
        let t = crate::results::Entry::text("just text");
        assert_eq!(
            row_parts(&t, root),
            (String::new(), "just text".to_string())
        );
    }

    #[test]
    fn scrolling_keeps_the_cursor_in_view() {
        let mut p = QfPane::default();
        p.ensure_visible(15, 30, 10);
        assert_eq!(p.top, 6);
        p.ensure_visible(2, 30, 10);
        assert_eq!(p.top, 2);
        // A shorter list pulls the top back so no rows are wasted.
        p.top = 25;
        p.ensure_visible(27, 28, 10);
        assert_eq!(p.top, 18);
    }

    #[test]
    fn edges_from_split_direction_and_side() {
        assert_eq!(Edge::of(false, false), Edge::Bottom);
        assert_eq!(Edge::of(false, true), Edge::Top);
        assert_eq!(Edge::of(true, false), Edge::Right);
        assert_eq!(Edge::of(true, true), Edge::Left);
        assert_eq!(Edge::from_window_key('L'), Some(Edge::Right));
    }
}
