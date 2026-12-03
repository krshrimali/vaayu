use crate::editor::Editor;
use crate::key::Key;
use crate::mode::{CommandKind, Mode, VisualKind};
use crate::motion::{self, Span};
use crate::normal::{self, Awaiting};
use crate::operator::OperatorKind;
use crate::textobject;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy)]
pub struct BlockInsert {
    pub first: usize,
    pub last: usize,
    pub column: usize,
    pub pad_short: bool,
    pub at_eol: bool,
    pub short_eol: bool,
    /// Original character column of the selection's left edge on the first
    /// row. I/A return here; c stays on the inserted text.
    pub return_column: Option<usize>,
    pub start: usize,
    pub prepared_seq: u64,
}

#[derive(Clone, Copy)]
pub struct RepeatSelection {
    pub kind: VisualKind,
    pub height: usize,
    pub width: usize,
    pub action: RepeatAction,
    pub to_eol: bool,
    pub includes_newline: bool,
}

#[derive(Clone, Copy)]
pub enum RepeatAction {
    Operator(OperatorKind),
    Paste {
        before: bool,
        register: Option<char>,
        count: usize,
    },
}

/// Place an insertion on a display-cell boundary, splitting only a tab that
/// contains that boundary. Wide glyphs remain whole, with padding as needed.
pub(crate) fn prepare_block_insert(
    ed: &mut Editor,
    line: usize,
    col: usize,
    pad: bool,
) -> Option<usize> {
    let old = ed.buf().line_text(line);
    let width = crate::grapheme::cell(&old, old.chars().count(), ed.buf().tabstop);
    if width < col && !pad {
        return None;
    }
    let (mut before, _, after) = crate::grapheme::split_cells(&old, col, col, ed.buf().tabstop);
    if width < col {
        before.push_str(&" ".repeat(col - width));
    }
    let at = before.chars().count();
    let replacement = format!("{before}{after}");
    if replacement != old {
        let start = ed.buf().char_idx(line, 0);
        let end = start + old.chars().count();
        ed.buf_mut().delete_char_range(start, end);
        ed.buf_mut().insert_str_at(start, &replacement);
    }
    Some(at)
}

pub fn handle(ed: &mut Editor, key: Key) {
    if let Some(awaiting) = ed.pending.awaiting.take() {
        match (&awaiting, key) {
            (&Awaiting::TextObject { inner }, _) => handle_text_object(ed, inner, key),
            // `zf` / `zF` fold the selected lines (Normal mode's `zf` would
            // wait for a motion instead).
            (Awaiting::ZPrefix, Key::Char('f' | 'F')) => {
                if let Mode::Visual(kind) = ed.mode {
                    apply_to_selection(ed, OperatorKind::Fold, kind);
                }
                ed.pending.reset();
            }
            // `[p` / `]p` paste in Normal mode; there is no selection form.
            (Awaiting::Diagnostic(_), Key::Char('p' | 'P')) => ed.pending.reset(),
            _ => normal::handle_awaiting(ed, awaiting, key),
        }
        return;
    }

    if key.as_char().map(|c| c.to_string()) == Some(ed.config.leader.clone()) {
        ed.pending.awaiting = Some(Awaiting::Leader {
            seq: String::new(),
            since: std::time::Instant::now(),
        });
        return;
    }
    if let Key::Char(c) = key {
        if c.is_ascii_digit() && !(c == '0' && ed.pending.count.is_none()) {
            let d = c.to_digit(10).unwrap() as usize;
            let n = ed
                .pending
                .count
                .unwrap_or(0)
                .saturating_mul(10)
                .saturating_add(d)
                .min(crate::normal::MAX_COUNT);
            ed.pending.count = Some(n);
            return;
        }
    }

    let kind = match ed.mode {
        Mode::Visual(k) => k,
        _ => return,
    };

    // Record the live selection on every visual-mode keystroke so `gv` can
    // reselect it: the operator/Esc key that ends visual mode captures the
    // final span just before it is consumed.
    if let Some(anchor) = ed.visual_anchor {
        ed.last_visual = Some((kind, anchor, ed.cursor()));
        // `'<` and `'>`: the selection's first and last position, for
        // `:'<,'>cmd` typed by hand and for mark jumps.
        let cur = ed.cursor();
        let (start, end) = if anchor <= cur {
            (anchor, cur)
        } else {
            (cur, anchor)
        };
        for (mark, (line, col)) in [('<', start), ('>', end)] {
            let loc = crate::navigation::Location {
                buffer: ed.buf().id,
                path: ed.buf().path.clone(),
                line,
                col,
            };
            ed.marks.insert(mark, loc);
        }
    }

    match key {
        Key::Char('g') => {
            ed.pending.awaiting = Some(Awaiting::GPrefix);
            return;
        }
        Key::Char('f') | Key::Char('F') | Key::Char('t') | Key::Char('T') => {
            ed.pending.awaiting = Some(Awaiting::FindChar {
                forward: matches!(key, Key::Char('f' | 't')),
                before: matches!(key, Key::Char('t' | 'T')),
            });
            return;
        }
        Key::Char('"') => {
            ed.pending.awaiting = Some(Awaiting::RegisterName);
            return;
        }
        Key::Ctrl('v') => {
            ed.mode = Mode::Visual(VisualKind::Block);
            return;
        }
        Key::Ctrl('n') => {
            crate::multicursor::from_visual(ed, kind);
            return;
        }
        Key::Ctrl('a') if ed.config.ctrl_a_select_all => {
            ed.select_all();
            return;
        }
        Key::Esc => {
            ed.visual_anchor = None;
            ed.pending.reset();
            ed.enter_normal();
            return;
        }
        Key::Char('v') => {
            if kind == VisualKind::Char {
                ed.visual_anchor = None;
                ed.enter_normal();
            } else {
                ed.mode = Mode::Visual(VisualKind::Char);
            }
            return;
        }
        Key::Char('V') => {
            if kind == VisualKind::Line {
                ed.visual_anchor = None;
                ed.enter_normal();
            } else {
                ed.mode = Mode::Visual(VisualKind::Line);
            }
            return;
        }
        Key::Char('o') => {
            if let Some(anchor) = ed.visual_anchor {
                let cur = ed.cursor();
                ed.visual_anchor = Some(cur);
                ed.set_cursor(anchor.0, anchor.1);
            }
            return;
        }
        Key::Char('i') => {
            ed.pending.awaiting = Some(Awaiting::TextObject { inner: true });
            return;
        }
        Key::Char('a') => {
            ed.pending.awaiting = Some(Awaiting::TextObject { inner: false });
            return;
        }
        Key::Char('d') | Key::Char('x') => {
            apply_to_selection(ed, OperatorKind::Delete, kind);
            return;
        }
        Key::Char('c') | Key::Char('s') => {
            apply_to_selection(ed, OperatorKind::Change, kind);
            return;
        }
        Key::Char('y') => {
            apply_to_selection(ed, OperatorKind::Yank, kind);
            return;
        }
        Key::Char('p') | Key::Char('P') => {
            paste_over_selection(ed, kind, key == Key::Char('P'));
            return;
        }
        Key::Char('I') if kind == VisualKind::Block => {
            block_insert_edge(ed, false);
            return;
        }
        Key::Char('A') if kind == VisualKind::Block => {
            block_insert_edge(ed, true);
            return;
        }
        Key::Char('>') => {
            apply_to_selection(ed, OperatorKind::IndentRight, kind);
            return;
        }
        Key::Char('<') => {
            apply_to_selection(ed, OperatorKind::IndentLeft, kind);
            return;
        }
        Key::Char('~') => {
            toggle_case_selection(ed, kind);
            return;
        }
        Key::Char('u') => {
            apply_to_selection(ed, OperatorKind::Lower, kind);
            return;
        }
        Key::Char('U') => {
            apply_to_selection(ed, OperatorKind::Upper, kind);
            return;
        }
        Key::Char('=') => {
            apply_to_selection(ed, OperatorKind::Reindent, kind);
            return;
        }
        Key::Char('J') => {
            join_selection(ed, true);
            return;
        }
        Key::Char('r') => {
            ed.pending.awaiting = Some(Awaiting::VisualReplace);
            return;
        }
        Key::Char('*') | Key::Char('#') => {
            search_selection(ed, kind, key == Key::Char('*'));
            return;
        }
        Key::Char('S') if kind != VisualKind::Block => {
            if let Some((anchor, cursor, span)) = selection_span(ed, kind) {
                let (start, end, _) = normal::span_to_range(ed, anchor, cursor, span);
                ed.visual_anchor = None;
                ed.enter_normal();
                ed.pending.awaiting = Some(Awaiting::Surround(crate::surround::Stage::AddDelim {
                    start,
                    end,
                }));
            } else {
                ed.enter_normal();
            }
            return;
        }
        Key::Char(':') => {
            ed.enter_command(CommandKind::Ex);
            ed.pending.reset();
            return;
        }
        // Search extends the selection, as in Vim: the command line returns
        // to this Visual mode when the search ends (see `enter_command`).
        Key::Char('/') | Key::Char('?') => {
            ed.enter_command(if key == Key::Char('/') {
                CommandKind::SearchFwd
            } else {
                CommandKind::SearchBack
            });
            ed.pending.reset();
            return;
        }
        Key::Char('n') | Key::Char('N') => {
            normal::search_next(ed, key == Key::Char('n'));
            ed.pending.reset();
            return;
        }
        Key::Char(';') => {
            normal::repeat_find(ed, false);
            ed.pending.reset();
            return;
        }
        // `,` reaches here only when it is not the leader.
        Key::Char(',') => {
            normal::repeat_find(ed, true);
            ed.pending.reset();
            return;
        }
        Key::Char('m') => {
            ed.pending.awaiting = Some(Awaiting::MarkSet);
            return;
        }
        Key::Char('\'') | Key::Char('`') => {
            ed.pending.awaiting = Some(Awaiting::MarkJump {
                exact: key == Key::Char('`'),
            });
            return;
        }
        Key::Char('[') | Key::Char(']') => {
            ed.pending.awaiting = Some(Awaiting::Diagnostic(key == Key::Char(']')));
            return;
        }
        Key::Char('z') => {
            ed.pending.awaiting = Some(Awaiting::ZPrefix);
            return;
        }
        _ => {
            if normal::scroll_key(ed, key) {
                ed.pending.reset();
                return;
            }
        }
    }

    if let Some(motion) = normal::key_to_motion(ed, key) {
        let (line, col) = ed.cursor();
        let count = ed.pending.total_count();
        let vertical = matches!(motion, motion::Motion::Up | motion::Motion::Down);
        let desired = ed.buf().desired_col;
        if let Some((dl, dc, _)) = motion::resolve(ed.buf(), line, col, motion, count) {
            if matches!(
                motion,
                motion::Motion::MatchPair | motion::Motion::Percentage(_)
            ) && (dl, dc) != (line, col)
            {
                ed.push_jump();
            }
            // Charwise `v$` reaches past the last character onto the line
            // end, so `v$d` takes the newline too, as in Vim.
            let dc = if vertical && desired == usize::MAX {
                if matches!(kind, VisualKind::Block | VisualKind::Char) {
                    ed.buf().line_len(dl)
                } else {
                    ed.buf().line_len(dl).saturating_sub(1)
                }
            } else if kind == VisualKind::Char && matches!(motion, motion::Motion::LineEnd) {
                ed.buf().line_len(dl)
            } else if vertical {
                crate::grapheme::raw_column(&ed.buf().line_text(dl), desired, ed.buf().tabstop)
            } else {
                dc
            };
            ed.set_cursor(dl, dc);
            if vertical
                || (desired == usize::MAX
                    && matches!(motion, motion::Motion::Right)
                    && ((kind == VisualKind::Block && dc >= ed.buf().line_len(dl))
                        || (kind == VisualKind::Char && (dl, dc) == (line, col))))
            {
                ed.buf_mut().desired_col = desired;
            } else if matches!(motion, motion::Motion::LineEnd) {
                ed.buf_mut().desired_col = usize::MAX;
            }
        }
        ed.pending.reset();
    } else {
        ed.pending.reset();
    }
}

type SelectionSpan = Option<((usize, usize), (usize, usize), Span)>;
fn selection_span(ed: &Editor, kind: VisualKind) -> SelectionSpan {
    let anchor = ed.visual_anchor?;
    let cursor = ed.cursor();
    match kind {
        VisualKind::Char | VisualKind::Block => Some((anchor, cursor, Span::Inclusive)),
        VisualKind::Line => Some((anchor, cursor, Span::Linewise)),
    }
}

pub(crate) fn apply_to_selection(ed: &mut Editor, op: OperatorKind, kind: VisualKind) {
    let Some((anchor, cursor, span)) = selection_span(ed, kind) else {
        ed.enter_normal();
        return;
    };
    if op != OperatorKind::Yank {
        ed.start_change_recording(Key::Char('v'));
        let (a, b) = if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        };
        let cells = |(line, col)| {
            let text = ed.buf().line_text(line);
            let start = crate::grapheme::cell(&text, col, ed.buf().tabstop);
            let end = crate::grapheme::cell(
                &text,
                crate::grapheme::step(&text, col, 1, true),
                ed.buf().tabstop,
            )
            .max(start + 1);
            (start, end)
        };
        let (a_start, a_end) = cells(a);
        let (b_start, b_end) = cells(b);
        ed.visual_repeat = Some(RepeatSelection {
            kind,
            height: b.0 - a.0,
            width: if kind == VisualKind::Block {
                a_end.max(b_end) - a_start.min(b_start)
            } else if a.0 == b.0 {
                b_end - a_start
            } else {
                b_end
            },
            action: RepeatAction::Operator(op),
            to_eol: kind == VisualKind::Char && ed.buf().desired_col == usize::MAX,
            includes_newline: b.1 >= ed.buf().line_len(b.0),
        });
    }
    if kind == VisualKind::Block {
        apply_block(ed, op, anchor, cursor);
    } else {
        normal::apply_operator_motion(ed, op, anchor, cursor, span);
    }
    ed.pending.reset();
    // Retain the selection after Visual >/< the way a `gv`-after-indent
    // remap does, so repeated presses keep indenting the same block --
    // only for Char/Line kinds; Block indent leaves the selection as-is.
    if matches!(op, OperatorKind::IndentLeft | OperatorKind::IndentRight)
        && kind != VisualKind::Block
    {
        let l2 = anchor.0.max(cursor.0);
        ed.visual_anchor = Some((l2, ed.buf().first_non_blank(l2)));
    } else {
        ed.visual_anchor = None;
        if !matches!(op, OperatorKind::Change) {
            ed.enter_normal();
        }
    }
}

/// Visual `J` / `gJ`: join the selected lines (at least two).
pub(crate) fn join_selection(ed: &mut Editor, spaces: bool) {
    let Some(anchor) = ed.visual_anchor else {
        ed.enter_normal();
        return;
    };
    let cursor = ed.cursor();
    let (first, last) = (anchor.0.min(cursor.0), anchor.0.max(cursor.0));
    ed.visual_anchor = None;
    ed.enter_normal();
    ed.set_cursor(first, 0);
    ed.pending.count = Some((last - first + 1).max(2));
    if spaces {
        crate::normal::handle(ed, Key::Char('J'));
    } else {
        crate::normal::handle(ed, Key::Char('g'));
        crate::normal::handle(ed, Key::Char('J'));
    }
}

/// Visual `r{c}`: replace every selected character with `c`.
pub(crate) fn replace_selection(ed: &mut Editor, c: char) {
    let Mode::Visual(kind) = ed.mode else {
        return;
    };
    let Some(anchor) = ed.visual_anchor else {
        return;
    };
    let cursor = ed.cursor();
    ed.buf_mut().begin_edit();
    let (first, last) = (anchor.0.min(cursor.0), anchor.0.max(cursor.0));
    let tab = ed.buf().tabstop;
    for line in first..=last {
        let text: Vec<char> = ed.buf().line_text(line).chars().collect();
        let (from, to) = match kind {
            VisualKind::Line => (0, text.len()),
            VisualKind::Char => {
                let (s, e) = if anchor <= cursor {
                    (anchor, cursor)
                } else {
                    (cursor, anchor)
                };
                let from = if line == s.0 { s.1 } else { 0 };
                let to = if line == e.0 {
                    (e.1 + 1).min(text.len())
                } else {
                    text.len()
                };
                (from, to)
            }
            VisualKind::Block => {
                let a = crate::grapheme::cell(&ed.buf().line_text(anchor.0), anchor.1, tab);
                let b = crate::grapheme::cell(&ed.buf().line_text(cursor.0), cursor.1, tab);
                let s = text.iter().collect::<String>();
                let from = crate::grapheme::raw_column(&s, a.min(b), tab);
                let to = (crate::grapheme::raw_column(&s, a.max(b), tab) + 1).min(text.len());
                (from, to)
            }
        };
        if from >= to {
            continue;
        }
        let start = ed.buf().char_idx(line, from);
        let end = ed.buf().char_idx(line, to);
        ed.buf_mut().delete_char_range(start, end);
        ed.buf_mut()
            .insert_str_at(start, &c.to_string().repeat(to - from));
    }
    ed.buf_mut().commit_edit();
    let top = if anchor <= cursor { anchor } else { cursor };
    ed.visual_anchor = None;
    ed.enter_normal();
    let col = if kind == VisualKind::Line { 0 } else { top.1 };
    ed.set_cursor(top.0, col);
}

/// Visual `*` / `#`: search for the selected text literally.
fn search_selection(ed: &mut Editor, kind: VisualKind, forward: bool) {
    let Some((anchor, cursor, span)) = selection_span(ed, kind) else {
        ed.enter_normal();
        return;
    };
    let (start, end, _) = normal::span_to_range(ed, anchor, cursor, span);
    let text = ed.buf().rope.slice(start..end).to_string();
    ed.visual_anchor = None;
    ed.enter_normal();
    if text.is_empty() {
        return;
    }
    let pattern = format!("\\V{}", text.replace('\\', "\\\\").replace('\n', "\\n"));
    let (sl, sc) = ed.buf().pos_from_char_idx(start);
    ed.push_jump();
    ed.set_cursor(sl, sc);
    crate::command::push_search_history(ed, &pattern);
    crate::command::run_search(ed, &pattern, forward);
}

fn toggle_case_selection(ed: &mut Editor, kind: VisualKind) {
    apply_to_selection(ed, OperatorKind::ToggleCase, kind);
}

/// Visual-block `I`/`A`: enter Insert at the block's left (`I`) or right (`A`)
/// edge on the first line; on leaving Insert, `leave_insert`'s `block_insert`
/// replication repeats the typed text down every line of the block.
fn block_insert_edge(ed: &mut Editor, append: bool) {
    let Some(anchor) = ed.visual_anchor else {
        ed.enter_normal();
        return;
    };
    let cursor = ed.cursor();
    let (first, last) = (anchor.0.min(cursor.0), anchor.0.max(cursor.0));
    let a = crate::grapheme::cell(&ed.buf().line_text(anchor.0), anchor.1, ed.buf().tabstop);
    let c = crate::grapheme::cell(&ed.buf().line_text(cursor.0), cursor.1, ed.buf().tabstop);
    let end_cell = |(line, col)| {
        let text = ed.buf().line_text(line);
        crate::grapheme::cell(
            &text,
            crate::grapheme::step(&text, col, 1, true),
            ed.buf().tabstop,
        )
        .max(crate::grapheme::cell(&text, col, ed.buf().tabstop) + 1)
    };
    let at_eol = ed.buf().desired_col == usize::MAX;
    let col = if append && at_eol {
        crate::grapheme::cell(
            &ed.buf().line_text(first),
            ed.buf().line_len(first),
            ed.buf().tabstop,
        )
    } else if append {
        end_cell(anchor).max(end_cell(cursor))
    } else {
        a.min(c)
    };
    ed.start_change_recording(Key::Char(if append { 'A' } else { 'I' }));
    ed.buf_mut().begin_edit();
    let text = ed.buf().line_text(first);
    let floor = crate::grapheme::raw_column(&text, col, ed.buf().tabstop);
    let at = if !append {
        floor
    } else if text.chars().nth(floor) == Some('\t')
        && crate::grapheme::cell(&text, floor, ed.buf().tabstop) < col
    {
        floor + 1
    } else {
        prepare_block_insert(ed, first, col, true).unwrap_or(ed.buf().line_len(first))
    };
    ed.set_cursor_insert(first, at);
    ed.block_insert = Some(BlockInsert {
        first,
        last,
        column: col,
        pad_short: append,
        at_eol: append && at_eol,
        short_eol: at_eol,
        return_column: Some(crate::grapheme::raw_column(
            &text,
            a.min(c),
            ed.buf().tabstop,
        )),
        start: ed.buf().char_idx(
            first,
            if append && at > floor && text.chars().nth(floor) == Some('\t') {
                floor
            } else {
                at
            },
        ),
        prepared_seq: ed.buf().edit_seq,
    });
    ed.visual_anchor = None;
    ed.pending.reset();
    ed.enter_insert();
}

/// Visual `p` replaces the unnamed register with the removed selection;
/// `P` preserves it, allowing the same replacement to be repeated.
fn paste_over_selection(ed: &mut Editor, kind: VisualKind, before: bool) {
    // Capture the register to paste *before* the delete overwrites the unnamed
    // register (the common `p` from unnamed would otherwise paste what it just
    // deleted).
    let reg = ed.pending.register;
    let Some(entry) = ed.registers.get(reg).cloned() else {
        ed.visual_anchor = None;
        ed.pending.reset();
        ed.enter_normal();
        return;
    };
    let Some((anchor, cursor, span)) = selection_span(ed, kind) else {
        ed.enter_normal();
        return;
    };
    if entry.text.is_empty() {
        ed.visual_anchor = None;
        ed.pending.reset();
        ed.enter_normal();
        return;
    }
    let count = ed.pending.total_count().min(10000);
    if kind == VisualKind::Block {
        let (first, last, left, right) = block_cells(ed, anchor, cursor);
        ed.start_change_recording(Key::Char(if before { 'P' } else { 'p' }));
        ed.visual_repeat = Some(RepeatSelection {
            kind,
            height: last - first,
            width: right - left,
            action: RepeatAction::Paste {
                before,
                register: reg,
                count,
            },
            to_eol: ed.buf().desired_col == usize::MAX,
            includes_newline: false,
        });
        paste_block_cells(ed, &entry, before, count, (first, last, left, right));
        ed.visual_anchor = None;
        ed.pending.reset();
        ed.enter_normal();
        ed.finish_change_recording();
        return;
    }
    let (start, end, linewise_sel) = normal::span_to_range(ed, anchor, cursor, span);
    ed.start_change_recording(Key::Char(if before { 'P' } else { 'p' }));
    ed.buf_mut().begin_edit();
    let deleted = ed.buf_mut().delete_char_range(start, end);
    let mut text = entry.text;
    if entry.linewise && !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let text = text.repeat(count);
    ed.buf_mut().insert_str_at(start, &text);
    ed.buf_mut().commit_edit();
    // The replaced text becomes the unnamed/numbered delete, like `d`.
    if !before {
        ed.registers.delete(None, deleted, linewise_sel);
    }
    let (l, c) = ed.buf().pos_from_char_idx(start);
    ed.set_cursor(l, c);
    ed.visual_anchor = None;
    ed.pending.reset();
    ed.enter_normal();
    ed.finish_change_recording();
}

/// Delete the rectangle and put the captured source in one undo transaction.
/// A single characterwise line is repeated down the selection; multiline
/// characterwise text is inserted once. Block rows retain their own height.
pub(crate) fn paste_block_cells(
    ed: &mut Editor,
    entry: &crate::registers::RegisterEntry,
    before: bool,
    count: usize,
    (first, last, left, right): (usize, usize, usize, usize),
) {
    let tab = ed.buf().tabstop;
    let origin = crate::grapheme::raw_column(&ed.buf().line_text(first), left, tab);
    ed.buf_mut().begin_edit_at((first, origin));
    let mut deleted = Vec::new();
    for line in first..=last {
        let old = ed.buf().line_text(line);
        let (prefix, selected, suffix) = crate::grapheme::split_cells(&old, left, right, tab);
        deleted.push(selected);
        let start = ed.buf().char_idx(line, 0);
        ed.buf_mut()
            .delete_char_range(start, start + old.chars().count());
        ed.buf_mut()
            .insert_str_at(start, &format!("{prefix}{suffix}"));
    }
    let cursor = if entry.linewise {
        let line = if before { first } else { last + 1 };
        let mut text = entry.text.clone();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        if line >= ed.buf().line_count() {
            let end = ed.buf().rope.len_chars();
            if end > 0 && ed.buf().rope.char(end - 1) != '\n' {
                ed.buf_mut().insert_char_at(end, '\n');
            }
        }
        let at = ed.buf().char_idx(line, 0);
        ed.buf_mut()
            .insert_str_at(at, &text.repeat(count.min(10000)));
        (line, ed.buf().first_non_blank(line))
    } else {
        let rows: Vec<&str> = if entry.block_width.is_some() {
            entry.text.split('\n').collect()
        } else if !entry.text.contains('\n') {
            vec![entry.text.as_str(); last - first + 1]
        } else {
            vec![entry.text.as_str()]
        };
        let mut cursor = (first, origin);
        for (i, row) in rows.into_iter().enumerate() {
            let line = first + i;
            while line >= ed.buf().line_count() {
                let end = ed.buf().rope.len_chars();
                ed.buf_mut().insert_char_at(end, '\n');
            }
            let at = prepare_block_insert(ed, line, left, true).unwrap();
            let mut text = String::new();
            for n in 0..count.min(10000) {
                text.push_str(row);
                if let Some(width) = entry.block_width {
                    // Inter-copy padding always applies; final padding is
                    // unnecessary when there is no following text.
                    if n + 1 < count.min(10000) || at < ed.buf().line_len(line) {
                        let cells = crate::grapheme::cell(row, row.chars().count(), tab);
                        text.push_str(&" ".repeat(width.saturating_sub(cells)));
                    }
                }
            }
            ed.buf_mut().insert_str(line, at, &text);
            if i == 0 {
                cursor = (
                    line,
                    if entry.block_width.is_some() || text.contains('\n') {
                        at
                    } else {
                        at + crate::grapheme::step(&text, text.chars().count(), 1, false)
                    },
                );
            }
        }
        cursor
    };
    ed.buf_mut().commit_edit();
    if !before {
        ed.registers.delete_block(deleted.join("\n"), right - left);
    }
    ed.set_cursor(cursor.0, cursor.1);
}

fn handle_text_object(ed: &mut Editor, inner: bool, key: Key) {
    if let Some(c) = key.as_char() {
        // Tree-sitter objects: function (`f`) / class (`c`).
        if matches!(c, 'f' | 'c') {
            if let Some((sl, sc, el, ec)) = ed.tree_object_range(c, inner) {
                if (sl, sc) <= (el, ec) {
                    ed.visual_anchor = Some((sl, sc));
                    ed.set_cursor(el, ec);
                }
            }
            ed.pending.reset();
            return;
        }
        if let Some(kind) = normal::object_kind(c) {
            let (line, col) = ed.cursor();
            if let Some((sl, sc, el, ec)) = textobject::resolve(ed.buf(), line, col, kind, inner) {
                // An empty inner object (e.g. `vi(` on `()`) resolves to a
                // reversed range; don't set an inverted visual selection.
                if (sl, sc) <= (el, ec) {
                    // A paragraph object is linewise: select whole lines.
                    if matches!(kind, textobject::ObjectKind::Paragraph) {
                        ed.mode = Mode::Visual(VisualKind::Line);
                    }
                    ed.visual_anchor = Some((sl, sc));
                    ed.set_cursor(el, ec);
                }
            }
        }
    }
    ed.pending.reset();
}

pub(crate) fn apply_block(
    ed: &mut Editor,
    op: OperatorKind,
    anchor: (usize, usize),
    cursor: (usize, usize),
) {
    let (first, last, left, right) = block_cells(ed, anchor, cursor);
    apply_block_cells(ed, op, first, last, left, right);
}

fn block_cells(
    ed: &Editor,
    anchor: (usize, usize),
    cursor: (usize, usize),
) -> (usize, usize, usize, usize) {
    let (first, last) = (anchor.0.min(cursor.0), anchor.0.max(cursor.0));
    let a = crate::grapheme::cell(&ed.buf().line_text(anchor.0), anchor.1, ed.buf().tabstop);
    let c = crate::grapheme::cell(&ed.buf().line_text(cursor.0), cursor.1, ed.buf().tabstop);
    let a_end = crate::grapheme::cell(
        &ed.buf().line_text(anchor.0),
        crate::grapheme::step(&ed.buf().line_text(anchor.0), anchor.1, 1, true),
        ed.buf().tabstop,
    )
    .max(a + 1);
    let c_end = crate::grapheme::cell(
        &ed.buf().line_text(cursor.0),
        crate::grapheme::step(&ed.buf().line_text(cursor.0), cursor.1, 1, true),
        ed.buf().tabstop,
    )
    .max(c + 1);
    let left = a.min(c);
    let right = if ed.buf().desired_col == usize::MAX {
        (first..=last)
            .map(|line| {
                crate::grapheme::cell(
                    &ed.buf().line_text(line),
                    ed.buf().line_len(line),
                    ed.buf().tabstop,
                )
            })
            .max()
            .unwrap_or(0)
            .max(left + 1)
    } else {
        a_end.max(c_end)
    };
    (first, last, left, right)
}
pub(crate) fn apply_block_cells(
    ed: &mut Editor,
    op: OperatorKind,
    first: usize,
    last: usize,
    left: usize,
    right: usize,
) {
    let insert_col =
        crate::grapheme::raw_column(&ed.buf().line_text(first), left, ed.buf().tabstop);
    if matches!(op, OperatorKind::IndentLeft | OperatorKind::IndentRight) {
        let sw = ed.buf().shiftwidth;
        crate::operator::indent_lines(
            ed.buf_mut(),
            first,
            last,
            op == OperatorKind::IndentRight,
            sw,
        );
        ed.finish_change_recording();
        return;
    }
    let mut parts = Vec::new();
    if op != OperatorKind::Yank {
        ed.buf_mut().begin_edit();
    }
    for line in first..=last {
        let old = ed.buf().line_text(line);
        let (before, text, after) =
            crate::grapheme::split_cells(&old, left, right, ed.buf().tabstop);
        parts.push(text.clone());
        if op != OperatorKind::Yank {
            let replacement = if crate::operator::is_case_op(op) {
                // Case changes do not remove cells: preserve whole tabs and
                // glyphs even when only part of their display width overlaps.
                let mut cell = 0;
                old.graphemes(true)
                    .map(|g| {
                        let start = cell;
                        cell += if g == "\t" {
                            ed.buf().tabstop.max(1) - cell % ed.buf().tabstop.max(1)
                        } else {
                            unicode_width::UnicodeWidthStr::width(g)
                        };
                        if start < right && cell > left {
                            crate::operator::convert_case(op, g)
                        } else {
                            g.to_owned()
                        }
                    })
                    .collect::<String>()
            } else {
                format!("{before}{after}")
            };
            if replacement != old {
                let start = ed.buf().char_idx(line, 0);
                let end = ed.buf().char_idx(line, old.chars().count());
                ed.buf_mut().delete_char_range(start, end);
                ed.buf_mut().insert_str_at(start, &replacement);
            }
        }
    }
    if !crate::operator::is_case_op(op) && op != OperatorKind::Fold {
        ed.registers
            .set_block(ed.pending.register, parts.join("\n"), right - left);
    }
    if op == OperatorKind::Change {
        let len = ed.buf().line_len(first);
        let width = crate::grapheme::cell(&ed.buf().line_text(first), len, ed.buf().tabstop);
        if width < left {
            ed.buf_mut()
                .insert_str(first, len, &" ".repeat(left - width));
        }
        ed.set_cursor_insert(first, insert_col);
        ed.block_insert = Some(BlockInsert {
            first,
            last,
            column: left,
            pad_short: true,
            at_eol: false,
            short_eol: false,
            return_column: None,
            start: ed.buf().char_idx(first, ed.cursor().1),
            prepared_seq: ed.buf().edit_seq,
        });
        ed.enter_insert();
    } else {
        if op != OperatorKind::Yank {
            ed.buf_mut().commit_edit();
            ed.finish_change_recording();
        }
        ed.set_cursor(
            first,
            crate::grapheme::raw_column(&ed.buf().line_text(first), left, ed.buf().tabstop),
        );
    }
}
