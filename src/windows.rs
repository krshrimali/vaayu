use crate::{editor::Editor, key::Key};
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Window {
    pub buffer: u64,
    pub cursor: (usize, usize),
    pub top: usize,
    pub wrap_row: usize,
    pub left: usize,
    pub preview: bool,
    pub preview_scroll: usize,
    #[serde(default)]
    pub preview_left: usize,
    #[serde(default = "default_preview_zoom")]
    pub preview_zoom: u16,
    /// `Some(id)` when this pane shows an embedded PTY job instead of
    /// `buffer`'s text. Never persisted: a saved session restores plain
    /// buffer panes only, never resurrects a process (see
    /// NEOVIM_PARITY_PLAN.md's "session round trips... without restoring
    /// unsafe jobs").
    #[serde(skip)]
    pub terminal: Option<u64>,
    /// `true` when this pane shows the file tree sidebar instead of
    /// `buffer`'s text. Never persisted, same reasoning as `terminal`.
    #[serde(skip)]
    pub file_tree: bool,
    /// `true` when this pane shows the outline/symbol sidebar. Never
    /// persisted, same reasoning as `terminal`/`file_tree`.
    #[serde(skip)]
    pub outline: bool,
    /// `true` when this pane shows the review screen's table of contents
    /// (`:reviewstart`). Never persisted, same reasoning as `outline`.
    #[serde(skip)]
    pub review_toc: bool,
    /// `true` when this pane is the `:reviewsplit` pane, showing a file at
    /// the review base beside its current content. Never persisted, same
    /// reasoning as `outline`.
    #[serde(skip)]
    pub review_split: bool,
    /// `true` when this pane is the quickfix window (`:copen`), showing
    /// `Editor::quickfix`. Never persisted, same reasoning as `outline`.
    #[serde(skip)]
    pub quickfix: bool,
}
/// A tab's saved pane-tree state, restored into the live
/// `windows`/`window_layout`/`active_window`/`cur` fields on switch. Never
/// persisted across sessions, same as terminals: a saved session restores
/// tab 1's layout only (see `crate::session`).
#[derive(Clone, Default)]
pub struct Tab {
    pub windows: Vec<Window>,
    pub window_layout: Option<Layout>,
    pub active_window: usize,
    pub cur: usize,
}

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}
pub fn default_ratio() -> f32 {
    0.5
}
pub fn default_preview_zoom() -> u16 {
    100
}
/// First pane's size (cells) for a split of `size` at `ratio`; one cell of the
/// total is the separator between the two panes. At the default 0.5 this is
/// exactly `size / 2`, so an un-resized layout renders byte-identically.
fn split_at(size: usize, ratio: f32) -> usize {
    if (ratio - 0.5).abs() < 1e-6 {
        size / 2
    } else {
        ((size as f32) * ratio).round() as usize
    }
    .clamp(1, size.saturating_sub(1).max(1))
}
/// The two child rects of a split of `r`, matching `Layout::rects`. The
/// separator column/row sits between them (at `first.x + first.width` for a
/// vertical split, `first.y + first.height` for a horizontal one).
fn child_rects(r: Rect, vertical: bool, ratio: f32, fixed: Option<(bool, usize)>) -> (Rect, Rect) {
    let mut a = r;
    let mut b = r;
    if vertical {
        // Clamp to the available width so a 0-width rect (deep nesting or a
        // tiny terminal) can't drive `b.width` below zero.
        let at = match fixed {
            Some((second, size)) => {
                // A pinned sidebar keeps its width, but never squeezes the
                // other side below ~20 cells (or half a narrow terminal).
                let size = size
                    .min((r.width / 2).max(r.width.saturating_sub(20)))
                    .max(1);
                if second {
                    r.width.saturating_sub(size)
                } else {
                    size + 1
                }
            }
            None => split_at(r.width, ratio),
        }
        .min(r.width);
        a.width = at.saturating_sub(1);
        b.x += at;
        b.width = b.width.saturating_sub(at);
    } else {
        let at = match fixed {
            Some((second, size)) => {
                // A pinned top/bottom pane (the review contents) keeps its
                // height, but never squeezes the other side below ~6 rows.
                let size = size
                    .min((r.height / 2).max(r.height.saturating_sub(6)))
                    .max(1);
                if second {
                    r.height.saturating_sub(size)
                } else {
                    size + 1
                }
            }
            None => split_at(r.height, ratio),
        }
        .min(r.height);
        a.height = at.saturating_sub(1);
        b.y += at;
        b.height = b.height.saturating_sub(at);
    }
    (a, b)
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Layout {
    Leaf(usize),
    Split {
        vertical: bool,
        first: Box<Layout>,
        second: Box<Layout>,
        /// Fraction of the split's space given to `first` (0..1). Defaulted for
        /// sessions written before resizable splits existed.
        #[serde(default = "default_ratio")]
        ratio: f32,
        /// A pinned side (`false` = first, `true` = second) with a fixed
        /// size in cells, overriding `ratio` -- the file tree sidebar keeps
        /// its width when the terminal resizes or splits are equalized.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed: Option<(bool, usize)>,
    },
}
impl Layout {
    pub(crate) fn tour_pair_mut(&mut self, source: usize, lesson: usize) -> Option<&mut Self> {
        let pair = match self {
            Self::Split { first, second, .. } => {
                matches!((&**first, &**second), (Self::Leaf(a), Self::Leaf(b)) if (*a == source && *b == lesson) || (*b == source && *a == lesson))
            }
            _ => false,
        };
        if pair {
            return Some(self);
        }
        match self {
            Self::Split { first, second, .. } => first
                .tour_pair_mut(source, lesson)
                .or_else(|| second.tour_pair_mut(source, lesson)),
            _ => None,
        }
    }
    fn split(&mut self, active: usize, next: usize, vertical: bool) {
        match self {
            Self::Leaf(i) if *i == active => {
                *self = Self::Split {
                    vertical,
                    first: Box::new(Self::Leaf(active)),
                    second: Box::new(Self::Leaf(next)),
                    ratio: 0.5,
                    fixed: None,
                }
            }
            Self::Split { first, second, .. } => {
                first.split(active, next, vertical);
                second.split(active, next, vertical);
            }
            _ => {}
        }
    }
    fn remove(self, index: usize) -> Option<Self> {
        match self {
            Self::Leaf(i) => {
                if i == index {
                    None
                } else {
                    Some(Self::Leaf(if i > index { i - 1 } else { i }))
                }
            }
            Self::Split {
                vertical,
                first,
                second,
                ratio,
                fixed,
            } => match (first.remove(index), second.remove(index)) {
                (Some(a), Some(b)) => Some(Self::Split {
                    vertical,
                    first: Box::new(a),
                    second: Box::new(b),
                    ratio,
                    fixed,
                }),
                (a, b) => a.or(b),
            },
        }
    }
    /// Like `remove`, but leaves every other leaf's index unchanged (for
    /// re-arranging the layout without removing the pane itself).
    pub fn remove_keep_index(self, index: usize) -> Option<Self> {
        match self {
            Self::Leaf(i) => (i != index).then_some(Self::Leaf(i)),
            Self::Split {
                vertical,
                first,
                second,
                ratio,
                fixed,
            } => match (
                first.remove_keep_index(index),
                second.remove_keep_index(index),
            ) {
                (Some(a), Some(b)) => Some(Self::Split {
                    vertical,
                    first: Box::new(a),
                    second: Box::new(b),
                    ratio,
                    fixed,
                }),
                (a, b) => a.or(b),
            },
        }
    }
    /// The size of the pinned split directly holding leaf `index` on its
    /// fixed side.
    fn fixed_split_mut(&mut self, index: usize) -> Option<&mut usize> {
        let Self::Split {
            first,
            second,
            fixed,
            ..
        } = self
        else {
            return None;
        };
        if let Some((side, size)) = fixed {
            let pinned = if *side { &**second } else { &**first };
            if matches!(pinned, Self::Leaf(i) if *i == index) {
                return Some(size);
            }
        }
        first
            .fixed_split_mut(index)
            .or_else(|| second.fixed_split_mut(index))
    }
    /// Width of pinned pane `index`, if it's on a split's fixed side.
    pub fn fixed_size(&self, index: usize) -> Option<usize> {
        let Self::Split {
            first,
            second,
            fixed,
            ..
        } = self
        else {
            return None;
        };
        if let Some((side, size)) = fixed {
            let pinned = if *side { &**second } else { &**first };
            if matches!(pinned, Self::Leaf(i) if *i == index) {
                return Some(*size);
            }
        }
        first.fixed_size(index).or_else(|| second.fixed_size(index))
    }
    pub fn set_fixed_size(&mut self, index: usize, size: usize) -> bool {
        match self.fixed_split_mut(index) {
            Some(s) => {
                *s = size;
                true
            }
            None => false,
        }
    }
    /// Whether pane `index` is anywhere in this subtree.
    fn contains(&self, index: usize) -> bool {
        match self {
            Self::Leaf(i) => *i == index,
            Self::Split { first, second, .. } => first.contains(index) || second.contains(index),
        }
    }
    /// Grow the side containing `active` by `delta` at the nearest ancestor
    /// split of the given orientation. Returns true if a resize happened.
    fn resize(&mut self, active: usize, vertical: bool, delta: f32) -> bool {
        if let Self::Split {
            vertical: v,
            first,
            second,
            ratio,
            fixed,
        } = self
        {
            let in_first = first.contains(active);
            let in_second = second.contains(active);
            // Deepest matching split wins: try children first.
            if in_first && first.resize(active, vertical, delta) {
                return true;
            }
            if in_second && second.resize(active, vertical, delta) {
                return true;
            }
            if *v == vertical && (in_first || in_second) {
                let d = if in_first { delta } else { -delta };
                if let Some((side, size)) = fixed {
                    // Pinned side: step in cells instead (0.05 -> 2 cells).
                    let grow_pinned = if *side { -d } else { d };
                    let step = (grow_pinned * 40.0).round() as isize;
                    *size = (*size as isize + step).clamp(8, 400) as usize;
                } else {
                    *ratio = (*ratio + d).clamp(0.1, 0.9);
                }
                return true;
            }
        }
        false
    }
    /// Reset every split back to an even 50/50.
    fn equalize(&mut self) {
        if let Self::Split {
            first,
            second,
            ratio,
            ..
        } = self
        {
            *ratio = 0.5;
            first.equalize();
            second.equalize();
        }
    }
    fn rects(&self, r: Rect, out: &mut [Rect]) {
        match self {
            Self::Leaf(i) => {
                if let Some(slot) = out.get_mut(*i) {
                    *slot = r;
                }
            }
            Self::Split {
                vertical,
                first,
                second,
                ratio,
                fixed,
            } => {
                let (a, b) = child_rects(r, *vertical, *ratio, *fixed);
                first.rects(a, out);
                second.rects(b, out);
            }
        }
    }
    /// The path (each step false=first, true=second) to the split whose
    /// divider line passes through `(x, y)` within root rect `r`, plus whether
    /// that split is vertical. `None` when the point is not on a divider.
    fn divider_path(&self, r: Rect, x: usize, y: usize) -> Option<(Vec<bool>, bool)> {
        let Self::Split {
            vertical,
            first,
            second,
            ratio,
            fixed,
        } = self
        else {
            return None;
        };
        let (a, b) = child_rects(r, *vertical, *ratio, *fixed);
        let on_divider = if *vertical {
            x == a.x + a.width && y >= r.y && y < r.y + r.height
        } else {
            y == a.y + a.height && x >= r.x && x < r.x + r.width
        };
        if on_divider {
            return Some((Vec::new(), *vertical));
        }
        let inside = |q: Rect| x >= q.x && x < q.x + q.width && y >= q.y && y < q.y + q.height;
        if inside(a) {
            if let Some((mut p, v)) = first.divider_path(a, x, y) {
                p.insert(0, false);
                return Some((p, v));
            }
        }
        if inside(b) {
            if let Some((mut p, v)) = second.divider_path(b, x, y) {
                p.insert(0, true);
                return Some((p, v));
            }
        }
        None
    }

    /// Set the ratio of the split reached by `path` so its divider tracks the
    /// pointer at `(x, y)`, recomputing each level's rect from `r`. Clamped to
    /// [0.1, 0.9] like keyboard resize. Returns true if a split was updated.
    fn set_divider(&mut self, path: &[bool], r: Rect, x: usize, y: usize) -> bool {
        let Self::Split {
            vertical,
            first,
            second,
            ratio,
            fixed,
        } = self
        else {
            return false;
        };
        if path.is_empty() {
            if let (true, Some((side, size))) = (*vertical, fixed.as_mut()) {
                // Dragging a pinned sidebar's border sets its width.
                let w = if *side {
                    (r.x + r.width).saturating_sub(x + 1)
                } else {
                    x.saturating_sub(r.x)
                };
                *size = w.clamp(8, r.width.saturating_sub(10).max(8));
                return true;
            }
            if let (false, Some((side, size))) = (*vertical, fixed.as_mut()) {
                // Dragging a pinned top/bottom pane's border sets its height.
                let h = if *side {
                    (r.y + r.height).saturating_sub(y + 1)
                } else {
                    y.saturating_sub(r.y)
                };
                *size = h.clamp(3, r.height.saturating_sub(6).max(3));
                return true;
            }
            let new = if *vertical {
                if r.width == 0 {
                    return false;
                }
                (x.saturating_sub(r.x) as f32 + 1.0) / r.width as f32
            } else {
                if r.height == 0 {
                    return false;
                }
                (y.saturating_sub(r.y) as f32 + 1.0) / r.height as f32
            };
            *ratio = new.clamp(0.1, 0.9);
            return true;
        }
        let (a, b) = child_rects(r, *vertical, *ratio, *fixed);
        if path[0] {
            second.set_divider(&path[1..], b, x, y)
        } else {
            first.set_divider(&path[1..], a, x, y)
        }
    }

    /// `Ctrl-W _` / `Ctrl-W |`: give pane `active` as much room as every
    /// split of that orientation around it allows.
    pub fn maximize(&mut self, active: usize, vertical: bool) {
        if let Self::Split {
            vertical: v,
            first,
            second,
            ratio,
            fixed,
        } = self
        {
            let in_first = first.contains(active);
            let in_second = second.contains(active);
            if *v == vertical && fixed.is_none() && (in_first || in_second) {
                *ratio = if in_first { 0.9 } else { 0.1 };
            }
            if in_first {
                first.maximize(active, vertical);
            }
            if in_second {
                second.maximize(active, vertical);
            }
        }
    }
    pub fn resize_active(&mut self, active: usize, vertical: bool, delta: f32) -> bool {
        self.resize(active, vertical, delta)
    }
    pub fn equalize_all(&mut self) {
        self.equalize()
    }
}
impl Editor {
    pub fn capture_window(&self) -> Window {
        Window {
            buffer: self.buf().id,
            cursor: self.cursor(),
            top: self.buf().top_line,
            wrap_row: self.buf().top_wrap,
            left: self.buf().left_col,
            preview: false,
            preview_scroll: 0,
            preview_left: 0,
            preview_zoom: 100,
            terminal: None,
            file_tree: false,
            outline: false,
            review_toc: false,
            review_split: false,
            quickfix: false,
        }
    }
    pub fn store_window(&mut self) {
        if !self.windows.is_empty() {
            let preview = self.windows[self.active_window].preview;
            let scroll = self.windows[self.active_window].preview_scroll;
            let terminal = self.windows[self.active_window].terminal;
            let file_tree = self.windows[self.active_window].file_tree;
            let outline = self.windows[self.active_window].outline;
            let review_toc = self.windows[self.active_window].review_toc;
            let review_split = self.windows[self.active_window].review_split;
            let quickfix = self.windows[self.active_window].quickfix;
            let mut w = self.capture_window();
            w.preview = preview;
            w.preview_scroll = scroll;
            w.preview_left = self.windows[self.active_window].preview_left;
            w.preview_zoom = self.windows[self.active_window].preview_zoom;
            w.terminal = terminal;
            w.file_tree = file_tree;
            w.outline = outline;
            w.review_toc = review_toc;
            w.review_split = review_split;
            w.quickfix = quickfix;
            self.windows[self.active_window] = w;
        }
    }
    pub fn split_window(&mut self, vertical: bool, preview: bool) {
        if self.windows.len() >= 32 {
            self.set_message("At most 32 panes are supported");
            return;
        }
        if preview && !self.is_markdown_buffer() {
            self.set_message("Markdown preview needs a .md buffer");
            return;
        }
        self.store_window();
        if self.windows.is_empty() {
            self.windows.push(self.capture_window());
        }
        self.split_vertical = vertical;
        let layout = self.window_layout.get_or_insert(Layout::Leaf(0));
        layout.split(self.active_window, self.windows.len(), vertical);
        let mut w = self.capture_window();
        w.preview = preview;
        self.windows.push(w);
        if !preview {
            self.focus_window(self.windows.len() - 1);
        }
    }
    /// Switches focus to pane `index` and syncs the active buffer/cursor
    /// context (which buffer is current, its cursor, and its scroll/wrap
    /// offsets) to that pane. Split out of `focus_window` so the mouse
    /// handler can reuse the exact same buffer-sync on a click without also
    /// resetting mode/completion state, which it manages itself.
    pub fn focus_pane_buffer(&mut self, index: usize) {
        if self.windows.is_empty() {
            return;
        }
        if index != self.active_window {
            self.prev_window = Some(self.active_window);
        }
        self.store_window();
        self.load_pane(index);
    }
    /// Makes pane `index` active and loads its buffer and view, without
    /// first saving the current state (the caller already did, or just
    /// rearranged the panes).
    fn load_pane(&mut self, index: usize) {
        self.active_window = index.min(self.windows.len() - 1);
        let w = self.windows[self.active_window].clone();
        // Focusing an agent pane makes it the one `:ai` sends to.
        if let Some(id) = w.terminal {
            if self
                .terminals
                .iter()
                .any(|p| p.id == id && p.agent_kind.is_some())
            {
                self.last_agent = Some(id);
            }
        }
        if let Some(i) = self.buffers.iter().position(|b| b.id == w.buffer) {
            self.cur = i;
            self.set_cursor(w.cursor.0, w.cursor.1);
            let b = self.buf_mut();
            b.top_line = w.top;
            b.top_wrap = w.wrap_row;
            b.left_col = w.left;
        }
    }
    pub fn focus_window(&mut self, index: usize) {
        if self.windows.is_empty() {
            return;
        }
        self.focus_pane_buffer(index);
        self.close_completion();
        self.enter_normal();
    }
    /// True when the active pane is the last editing pane and every other
    /// pane is a file tree sidebar or the review contents -- `:q` there means
    /// "quit", like nvim-tree users expect, not "leave just the tree on
    /// screen".
    pub fn only_sidebars_remain(&self) -> bool {
        let sidebar = |w: &Window| w.file_tree || w.review_toc || w.quickfix;
        self.windows.len() > 1
            && !sidebar(&self.windows[self.active_window])
            && self
                .windows
                .iter()
                .enumerate()
                .all(|(i, w)| i == self.active_window || sidebar(w))
    }
    /// Closes the active pane (shutting down a terminal it hosts) and
    /// focuses the pane it was entered from -- see `remove_active_pane`.
    pub fn close_window(&mut self) {
        self.remove_active_pane(true);
    }
    /// Closes (or, with `kill == false`, detaches without killing a
    /// terminal it hosts, for an agent session's toggle) pane `idx` while
    /// keeping focus on the pane the user is in, when that is another
    /// one. For code that closes a pane by index rather than because the
    /// user closed the pane they are in.
    pub fn close_pane(&mut self, idx: usize, kill: bool) {
        if idx >= self.windows.len() {
            return;
        }
        if idx == self.active_window {
            self.remove_active_pane(kill);
            return;
        }
        self.store_window();
        let keep = shift_after_removal(self.active_window, idx);
        let prev = self.prev_window.and_then(|p| shift_after_removal(p, idx));
        self.active_window = idx;
        self.remove_active_pane(kill);
        if let Some(keep) = keep.filter(|&k| k < self.windows.len()) {
            self.load_pane(keep);
            self.prev_window = prev.filter(|&p| p != keep && p < self.windows.len());
        }
    }
    /// Removes the active pane and focuses, in order of preference: the
    /// pane focused before it (`Ctrl-W p`), unless that is a sidebar (file
    /// tree, outline, review contents, quickfix); the pane that takes over its index;
    /// any non-sidebar pane; the pane at its index anyway. So closing the
    /// outline goes back to the buffer it was opened from even with the
    /// file tree open, instead of to whichever pane shifts into its slot.
    fn remove_active_pane(&mut self, kill: bool) {
        if self.windows.len() <= 1 {
            return;
        }
        // `minimap_hover`/`minimap_drag` hold a plain pane index; closing a
        // pane shifts every later one down, so a stale index could label
        // the wrong pane's minimap as hovered (or, mid-drag, scroll it)
        // until the next mouse move recomputes it.
        self.minimap_hover = None;
        self.minimap_drag = None;
        let closed = self.active_window;
        if kill {
            if let Some(id) = self.windows[closed].terminal {
                self.shutdown_terminal(id);
            }
        }
        self.window_layout = self.window_layout.take().and_then(|l| l.remove(closed));
        self.windows.remove(closed);
        let len = self.windows.len();
        let usable = |i: &usize| *i < len && !is_sidebar(&self.windows[*i]);
        let fallback = closed.min(len - 1);
        let target = self
            .prev_window
            .and_then(|p| shift_after_removal(p, closed))
            .filter(usable)
            .or(Some(fallback).filter(usable))
            .or_else(|| (0..len).find(usable))
            .unwrap_or(fallback);
        self.prev_window = None;
        self.load_pane(target);
        if self.windows.len() == 1 {
            self.active_window = 0;
            let w = &self.windows[0];
            if w.terminal.is_some() || w.file_tree || w.outline || w.review_toc || w.quickfix {
                // A lone terminal / file-tree / outline pane can't be shown
                // by the implicit single-window (buffer-only) state, so keep
                // it as an explicit one-leaf layout instead of dropping it.
                self.window_layout = Some(Layout::Leaf(0));
            } else {
                self.windows.clear();
                self.window_layout = None;
            }
        }
    }
    pub(crate) fn capture_tab(&self) -> Tab {
        Tab {
            windows: self.windows.clone(),
            window_layout: self.window_layout.clone(),
            active_window: self.active_window,
            cur: self.cur,
        }
    }

    pub(crate) fn load_tab(&mut self, tab: Tab) {
        self.windows = tab.windows;
        self.window_layout = tab.window_layout;
        self.active_window = tab.active_window;
        self.cur = tab.cur.min(self.buffers.len().saturating_sub(1));
        if let Some(w) = self.windows.get(self.active_window) {
            if let Some(i) = self.buffers.iter().position(|b| b.id == w.buffer) {
                self.cur = i;
            }
        }
    }

    /// `:tabnew`: opens a new tab showing the current buffer, after the
    /// active one (matching `:tabnew`'s placement in real Vim).
    pub fn new_tab(&mut self) {
        self.store_window();
        let cur = self.cur;
        self.tabs[self.active_tab] = self.capture_tab();
        self.tabs.insert(
            self.active_tab + 1,
            Tab {
                windows: Vec::new(),
                window_layout: None,
                active_window: 0,
                cur,
            },
        );
        self.active_tab += 1;
        self.windows.clear();
        self.window_layout = None;
        self.active_window = 0;
        self.cur = cur;
    }

    /// The tabline label of tab `i`: its number and the name of the file
    /// its focused pane shows (`+` when modified), as ` 2 main.rs+ `.
    pub fn tab_label(&self, i: usize) -> String {
        let buffer = if i == self.active_tab {
            Some(self.buf())
        } else {
            self.tabs.get(i).and_then(|t| {
                t.windows
                    .get(t.active_window)
                    .and_then(|w| self.buffers.iter().find(|b| b.id == w.buffer))
                    .or_else(|| self.buffers.get(t.cur))
            })
        };
        let name = buffer.map_or_else(String::new, |b| {
            let name = b
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(|| b.name(), |n| n.to_string_lossy().into_owned());
            let name: String = name.chars().take(24).collect();
            format!(" {name}{}", if b.is_modified() { "+" } else { "" })
        });
        format!(" {}{name} ", i + 1)
    }

    /// `:tabnew` / `,un`: a new tab on a fresh, empty buffer.
    pub fn new_tab_empty(&mut self) {
        self.new_tab();
        crate::command::open_empty_buffer(self);
    }

    /// `:tabclose`/`gT`'s sibling: kills any terminals in the closing
    /// tab's panes first, so a tab full of PTYs can never leak them.
    pub fn close_tab(&mut self) {
        if self.tabs.len() <= 1 {
            self.set_message("Cannot close the last tab");
            return;
        }
        let terminals: Vec<u64> = self.windows.iter().filter_map(|w| w.terminal).collect();
        for id in terminals {
            self.shutdown_terminal(id);
        }
        self.tabs.remove(self.active_tab);
        self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        let tab = self.tabs[self.active_tab].clone();
        self.load_tab(tab);
    }

    pub fn switch_tab(&mut self, index: usize) {
        if index >= self.tabs.len() || index == self.active_tab {
            return;
        }
        self.store_window();
        self.tabs[self.active_tab] = self.capture_tab();
        self.active_tab = index;
        let tab = self.tabs[index].clone();
        self.load_tab(tab);
    }

    /// `:tabonly`: closes every tab except the current one, killing any
    /// terminals that were running in the discarded tabs' panes.
    pub fn tab_only(&mut self) {
        self.store_window();
        self.tabs[self.active_tab] = self.capture_tab();
        let survivor = self.tabs.remove(self.active_tab);
        let terminals: Vec<u64> = self
            .tabs
            .iter()
            .flat_map(|t| t.windows.iter().filter_map(|w| w.terminal))
            .collect();
        for id in terminals {
            self.shutdown_terminal(id);
        }
        self.tabs = vec![survivor];
        self.active_tab = 0;
    }

    pub fn next_tab(&mut self) {
        self.switch_tab((self.active_tab + 1) % self.tabs.len());
    }

    pub fn prev_tab(&mut self) {
        self.switch_tab((self.active_tab + self.tabs.len() - 1) % self.tabs.len());
    }

    pub fn window_key(&mut self, key: Key) {
        // A quick Ctrl-W chord can arrive with Ctrl still held for the
        // direction. Legacy terminals report Ctrl-H/J as Backspace/Enter.
        let key = match key {
            Key::Ctrl(
                c @ ('h' | 'j' | 'k' | 'l' | 'q' | 'n' | 'x' | 'r' | 'p' | 't' | 'b' | 'f' | 's'
                | 'v' | 'w' | 'o' | 'c' | 'z' | ']' | '^'),
            ) => Key::Char(c),
            Key::Ctrl('6') => Key::Char('^'),
            Key::Backspace => Key::Char('h'),
            Key::Enter => Key::Char('j'),
            _ => key,
        };
        match key {
            Key::Char('v') => self.split_window(true, false),
            Key::Char('s') => self.split_window(false, false),
            Key::Char('w') => {
                if !self.windows.is_empty() {
                    self.focus_window((self.active_window + 1) % self.windows.len());
                }
            }
            Key::Char(dir @ ('h' | 'j' | 'k' | 'l')) => {
                // `pane_rects` expects the full terminal size (it subtracts
                // the message line and tabline itself); `self.screen_rows`
                // is already the active pane's body height, so passing it
                // here would subtract `1 + tabline` a second time and yield
                // rects ~2 rows short, picking the wrong neighbour near
                // edges. Use the real terminal size, like the mouse handler.
                let (cols, rows) = crate::display::size()
                    .map(|(c, r)| (c as usize, r as usize))
                    .unwrap_or((self.screen_cols.max(1), self.screen_rows.max(1) + 2));
                let rects = self.pane_rects(cols, rows);
                let r = rects[self.active_window];
                let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
                let next = rects
                    .iter()
                    .enumerate()
                    .filter(|(i, other)| {
                        *i != self.active_window
                            && match dir {
                                'h' => other.x + other.width <= r.x,
                                'l' => other.x >= r.x + r.width,
                                'k' => other.y + other.height <= r.y,
                                _ => other.y >= r.y + r.height,
                            }
                    })
                    .min_by_key(|(_, o)| {
                        let (ox, oy) = (o.x + o.width / 2, o.y + o.height / 2);
                        if matches!(dir, 'h' | 'l') {
                            x.abs_diff(ox) + 4 * y.abs_diff(oy)
                        } else {
                            y.abs_diff(oy) + 4 * x.abs_diff(ox)
                        }
                    })
                    .map(|(i, _)| i);
                if let Some(i) = next {
                    self.focus_window(i);
                }
            }
            Key::Char('c') => self.close_window(),
            Key::Char('q') => crate::command::run_ex(self, "q"),
            Key::Char('n') => crate::command::run_ex(self, "new"),
            Key::Char('p') => match self.prev_window.filter(|&i| i < self.windows.len()) {
                Some(i) => self.focus_window(i),
                None => self.set_message("E441: There is no previous window"),
            },
            Key::Char('t') => self.focus_window(0),
            Key::Char('b') => {
                if !self.windows.is_empty() {
                    self.focus_window(self.windows.len() - 1);
                }
            }
            Key::Char('x') => self.exchange_window(),
            Key::Char('r') => self.rotate_windows(true),
            Key::Char('R') => self.rotate_windows(false),
            Key::Char(c @ ('H' | 'J' | 'K' | 'L')) => self.move_window_to_edge(c),
            Key::Char('T') => self.window_to_tab(),
            Key::Char('_') => {
                let active = self.active_window;
                if let Some(l) = &mut self.window_layout {
                    l.maximize(active, false);
                }
            }
            Key::Char('|') => {
                let active = self.active_window;
                if let Some(l) = &mut self.window_layout {
                    l.maximize(active, true);
                }
            }
            Key::Char('f') | Key::Char('F') => {
                let with_line = key == Key::Char('F');
                self.split_window(false, false);
                if !crate::normal::goto_file(self, with_line) {
                    let msg = self.message.clone();
                    self.close_window();
                    self.set_message(msg);
                }
            }
            Key::Char(']') => {
                self.split_window(false, false);
                self.request_definition();
            }
            Key::Char('^') => {
                if self.alternate_buffer.is_none() {
                    self.set_message("E23: No alternate file");
                } else {
                    self.split_window(false, false);
                    self.switch_to_alternate();
                }
            }
            Key::Char('z') => self.close_float(),
            Key::Char('o') => {
                self.windows.clear();
                self.window_layout = None;
                self.active_window = 0;
            }
            // Resize the active split: `>`/`<` width (vertical split), `+`/`-`
            // height (horizontal split), `=` equalize all.
            Key::Char('>') => self.resize_split(true, 0.05),
            Key::Char('<') => self.resize_split(true, -0.05),
            Key::Char('+') => self.resize_split(false, 0.05),
            Key::Char('-') => self.resize_split(false, -0.05),
            Key::Char('=') => {
                if let Some(l) = &mut self.window_layout {
                    l.equalize_all();
                }
            }
            _ => {}
        }
    }

    /// `Ctrl-W x`: swap this pane's contents with the next pane's (the
    /// previous one for the last pane); the cursor stays in this position.
    fn exchange_window(&mut self) {
        let n = self.windows.len();
        if n < 2 {
            return;
        }
        self.store_window();
        let a = self.active_window;
        let b = if a + 1 < n { a + 1 } else { a - 1 };
        self.windows.swap(a, b);
        self.load_pane(a);
    }

    /// `Ctrl-W r` / `Ctrl-W R`: rotate the panes forward / backward; the
    /// cursor moves with its pane.
    fn rotate_windows(&mut self, forward: bool) {
        let n = self.windows.len();
        if n < 2 {
            return;
        }
        self.store_window();
        let a = self.active_window;
        if forward {
            self.windows.rotate_right(1);
            self.load_pane((a + 1) % n);
        } else {
            self.windows.rotate_left(1);
            self.load_pane((a + n - 1) % n);
        }
    }

    /// `Ctrl-W H/J/K/L`: move this pane to the far left / bottom / top /
    /// right, spanning the whole height or width.
    fn move_window_to_edge(&mut self, edge: char) {
        if self.windows.len() < 2 {
            return;
        }
        let active = self.active_window;
        // The quickfix window keeps its fixed height or width at the new
        // edge, as in Vim (`Ctrl-W L` gives a vertical quickfix window).
        if self.windows[active].quickfix {
            if let Some(e) = crate::quickfix_pane::Edge::from_window_key(edge) {
                self.dock_quickfix(active, e);
            }
            return;
        }
        let Some(layout) = self.window_layout.take() else {
            return;
        };
        let Some(rest) = layout.remove_keep_index(active) else {
            self.window_layout = Some(Layout::Leaf(active));
            return;
        };
        let leaf = Box::new(Layout::Leaf(active));
        let rest = Box::new(rest);
        let vertical = matches!(edge, 'H' | 'L');
        let (first, second) = if matches!(edge, 'H' | 'K') {
            (leaf, rest)
        } else {
            (rest, leaf)
        };
        self.window_layout = Some(Layout::Split {
            vertical,
            first,
            second,
            ratio: 0.5,
            fixed: None,
        });
    }

    /// `Ctrl-W T`: move this pane into a new tab of its own.
    fn window_to_tab(&mut self) {
        self.store_window();
        let w = self.windows.get(self.active_window).cloned();
        if self.windows.len() > 1 {
            self.close_window();
        }
        self.new_tab();
        if let Some(w) = w {
            if let Some(i) = self.buffers.iter().position(|b| b.id == w.buffer) {
                self.cur = i;
                self.set_cursor(w.cursor.0, w.cursor.1);
                self.buf_mut().top_line = w.top;
            }
        }
    }

    fn resize_split(&mut self, vertical: bool, delta: f32) {
        let active = self.active_window;
        if let Some(l) = &mut self.window_layout {
            l.resize_active(active, vertical, delta);
        }
    }
    /// The whole content area the split tree is laid out within (below any
    /// tabline, above the message line and an optional global statusline).
    pub fn layout_root_rect(&self, cols: usize, rows: usize) -> Rect {
        let tabline = usize::from(self.tabs.len() > 1);
        // Reserve the bottom row for the message line, plus one more for the
        // global statusline when it's enabled (drawn just above the message).
        let global_status = usize::from(self.config.global_statusline);
        let tour_rows = self.tour_chrome_rows(rows);
        Rect {
            x: 0,
            y: tabline + usize::from(tour_rows > 0),
            width: cols,
            height: rows.saturating_sub(1 + tabline + global_status + tour_rows),
        }
    }

    pub fn pane_rects(&self, cols: usize, rows: usize) -> Vec<Rect> {
        let r = self.layout_root_rect(cols, rows);
        let mut out = vec![
            if self.window_layout.is_some() {
                Rect {
                    width: 0,
                    height: 0,
                    ..r
                }
            } else {
                r
            };
            self.windows.len().max(1)
        ];
        if self.tour_compact(rows) {
            if let Some(layout) = self.tour_effective_layout(rows) {
                layout.rects(r, &mut out);
            }
        } else if let Some(layout) = &self.window_layout {
            layout.rects(r, &mut out);
        }
        out
    }

    pub(crate) fn sync_tour_layout(&mut self, cols: usize, rows: usize) {
        let Some(focus) = self.tour_explanation else {
            return;
        };
        let Some(lesson) = self
            .windows
            .iter()
            .position(|w| w.buffer == focus.explanation_buffer)
        else {
            return;
        };
        let vertical = match self.tour_ui.layout {
            crate::tour_ui::TourLayout::Auto => cols >= 140 && rows >= 24,
            crate::tour_ui::TourLayout::Vertical => true,
            crate::tour_ui::TourLayout::Horizontal => false,
        };
        if let Some(Layout::Split {
            vertical: orientation,
            ..
        }) = self
            .window_layout
            .as_mut()
            .and_then(|l| l.tour_pair_mut(focus.source_window, lesson))
        {
            *orientation = vertical;
        }
    }

    fn tour_effective_layout(&self, rows: usize) -> Option<Layout> {
        let mut layout = self.window_layout.clone()?;
        if self.tour_compact(rows) {
            if let Some(focus) = self.tour_explanation {
                if let Some(lesson) = self
                    .windows
                    .iter()
                    .position(|w| w.buffer == focus.explanation_buffer)
                {
                    if let Some(pair) = layout.tour_pair_mut(focus.source_window, lesson) {
                        *pair = Layout::Leaf(if self.active_window == lesson {
                            lesson
                        } else {
                            focus.source_window
                        });
                    }
                }
            }
        }
        Some(layout)
    }

    /// Hit-test `(x, y)` against the split dividers: the path/orientation of the
    /// divider under the pointer, or `None`. Used to start a mouse drag-resize.
    pub fn divider_at(&self, cols: usize, rows: usize, x: usize, y: usize) -> Option<Vec<bool>> {
        let r = self.layout_root_rect(cols, rows);
        self.tour_effective_layout(rows)?
            .divider_path(r, x, y)
            .map(|(path, _vertical)| path)
    }

    /// Move the divider at `path` to track a mouse drag at `(x, y)`. Returns
    /// true if the layout changed.
    pub fn drag_divider_to(
        &mut self,
        path: &[bool],
        cols: usize,
        rows: usize,
        x: usize,
        y: usize,
    ) -> bool {
        let r = self.layout_root_rect(cols, rows);
        match self.window_layout.as_mut() {
            Some(layout) => layout.set_divider(path, r, x, y),
            None => false,
        }
    }
}

/// A pane that sits beside the editing panes (file tree, outline, review
/// contents, quickfix) rather than being one the user works in.
fn is_sidebar(w: &Window) -> bool {
    w.file_tree || w.outline || w.review_toc || w.quickfix
}

/// Where pane index `i` ends up once pane `removed` is taken out: `None`
/// for the removed pane itself.
fn shift_after_removal(i: usize, removed: usize) -> Option<usize> {
    match i.cmp(&removed) {
        std::cmp::Ordering::Less => Some(i),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(i - 1),
    }
}
