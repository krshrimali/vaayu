//! Vi-style single-line editing for every one-line input field: the
//! project file picker's query, the live-grep query, a Results list's `f`
//! filter, the `:far` fields, the file-tree filter and the `:`/`/`/`?`
//! command line.
//!
//! Each field starts in Insert sub-mode. `Esc` drops to a Normal sub-mode
//! with the Vim grammar a buffer has, limited to one line: counts,
//! registers (`"a`), operators (`d c y g~ gu gU`) over motions
//! (`h l 0 ^ $ | w b e ge W B E gE f F t T ; ,`) and text objects (`iw aw
//! iW aW i" a" i' a' i` a` i( a( i[ a[ i{ a{ i< a<`), the doubled
//! line forms (`dd cc yy g~~ guu gUU`), `x X D C s S r ~ p P`, Visual
//! (`v`, `V`), grouped undo (`u`, `Ctrl-R`) and `.` repeat.
//!
//! The field's text keeps living wherever it already did
//! (`FilePicker::query`, `Results::query`, `Editor::cmdline`, ...); this
//! module only adds a `QueryCursor` alongside it and a `handle` that each
//! field's key handler calls first. Keys that belong to the surrounding
//! widget rather than to the text -- Enter, list motions like `j`/`k`/`G`
//! /`gg`, Ctrl-keys, Esc from an idle Normal sub-mode -- come back as
//! [`Outcome::Pass`] so the caller's own handling still applies.
use crate::{key::Key, registers::Registers};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Blank,
    Word,
    Punct,
}

/// Character class for word motions; `big` (WORD motions) folds word and
/// punctuation together so only blanks separate WORDs.
fn class(c: char, big: bool) -> Class {
    if c.is_whitespace() {
        Class::Blank
    } else if big || c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

/// How many past (text, cursor) snapshots `u` can step back through --
/// bounded so a very long editing session doesn't grow this without limit
/// (mirrors `command.rs`'s own `MAX_HISTORY` reasoning for the same kind
/// of unbounded-Vec concern).
const MAX_UNDO: usize = 100;

/// An active Visual selection: `anchor` is where `v` was pressed (the
/// other end is the cursor); `line` is `V`, which always covers the whole
/// field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Visual {
    pub anchor: usize,
    pub line: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Delete,
    Change,
    Yank,
    Tilde,
    Lower,
    Upper,
}

impl Op {
    /// The key that, typed again, makes the line-wise form (`dd`, `g~~`).
    fn double(self) -> char {
        match self {
            Op::Delete => 'd',
            Op::Change => 'c',
            Op::Yank => 'y',
            Op::Tilde => '~',
            Op::Lower => 'u',
            Op::Upper => 'U',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Find {
    F,
    BigF,
    T,
    BigT,
}

impl Find {
    fn from_char(c: char) -> Option<Find> {
        Some(match c {
            'f' => Find::F,
            'F' => Find::BigF,
            't' => Find::T,
            'T' => Find::BigT,
            _ => return None,
        })
    }
    fn reversed(self) -> Find {
        match self {
            Find::F => Find::BigF,
            Find::BigF => Find::F,
            Find::T => Find::BigT,
            Find::BigT => Find::T,
        }
    }
}

/// What the next key completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Await {
    Find(Find),
    Replace,
    Object { around: bool },
    G,
    Register,
    InsertRegister,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pending {
    count: Option<usize>,
    op_count: Option<usize>,
    reg: Option<char>,
    op: Option<Op>,
    awaiting: Option<Await>,
}

/// What `handle` did with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The key is not for the text: the caller handles it. Usually the key
    /// that came in; `gg` comes back as `Key::Home` ("go to the top of the
    /// list"), so a list widget can treat it the way it treats Home.
    Pass(Key),
    /// The key was used. `changed` is true only when the text changed.
    Done(bool),
}

/// Cursor position (a char index), sub-mode and edit history for a
/// one-line text field. In Insert sub-mode the cursor sits *between*
/// characters (`0..=len`, like every other text cursor in this editor); in
/// Normal and Visual it sits *on* one (`0..=len.saturating_sub(1)`).
///
/// Undo works like a buffer's: one step per Normal-mode change, and one
/// for each whole Insert run (from entering Insert to `Esc`).
#[derive(Clone, Debug, PartialEq)]
pub struct QueryCursor {
    pub pos: usize,
    /// Insert sub-mode. When false the field is in Normal sub-mode, or in
    /// Visual when `visual` is set.
    pub insert: bool,
    pub visual: Option<Visual>,
    pending: Pending,
    undo_stack: Vec<(String, usize)>,
    redo_stack: Vec<(String, usize)>,
    /// An Insert run already has its undo snapshot.
    insert_group: bool,
    last_find: Option<(Find, char)>,
    /// Keys of the change being typed, for `.`; `Some` from the first key
    /// of a Normal-mode command until it finishes.
    recording: Option<Vec<Key>>,
    recording_changed: bool,
    /// The current command must not become `.`'s change (`u`, `.` itself).
    no_record: bool,
    last_change: Vec<Key>,
    replaying: bool,
}

impl Default for QueryCursor {
    /// An empty field in Insert sub-mode, the state every field opens in.
    fn default() -> Self {
        QueryCursor {
            pos: 0,
            insert: true,
            visual: None,
            pending: Pending::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            insert_group: false,
            last_find: None,
            recording: None,
            recording_changed: false,
            no_record: false,
            last_change: Vec::new(),
            replaying: false,
        }
    }
}

impl QueryCursor {
    /// Cursor at the end of `text`, in Insert sub-mode -- the state a
    /// freshly opened or reopened query field has always started in.
    pub fn at_end(text: &str) -> Self {
        QueryCursor {
            pos: text.chars().count(),
            insert: true,
            ..QueryCursor::default()
        }
    }

    /// Normal sub-mode (not Insert, not Visual).
    pub fn is_normal(&self) -> bool {
        !self.insert && self.visual.is_none()
    }

    /// A command is half typed (`d`, `2`, `f`, `"a`, `g`, ...), so the next
    /// key belongs to this field even if a caller would otherwise claim it
    /// (the leader key, `:`).
    pub fn is_pending(&self) -> bool {
        self.pending != Pending::default()
    }

    /// Goes to Normal sub-mode with the cursor on a character, as `Esc`
    /// from Insert does. For a caller that moves the field out of Insert
    /// itself (history recall in Normal sub-mode).
    pub fn set_normal(&mut self, text: &str) {
        self.insert = false;
        self.visual = None;
        self.insert_group = false;
        self.pos = self.pos.min(text.chars().count().saturating_sub(1));
    }

    /// The selected char range `[start, end)` while in Visual.
    pub fn selection(&self, text: &str) -> Option<(usize, usize)> {
        let v = self.visual?;
        let len = text.chars().count();
        if v.line {
            return Some((0, len));
        }
        let (a, b) = (v.anchor.min(self.pos), v.anchor.max(self.pos));
        Some((a.min(len), (b + 1).min(len)))
    }

    /// A short label for the sub-mode, for status lines and footers.
    pub fn label(&self) -> &'static str {
        match self.visual {
            Some(Visual { line: true, .. }) => "V-LINE",
            Some(_) => "VISUAL",
            None if self.insert => "INSERT",
            None => "NORMAL",
        }
    }
}

/// Records `text`/`qc.pos` as an undo point before a mutation is applied.
/// Call this with the *pre-mutation* text, before writing the change back.
fn push_undo(qc: &mut QueryCursor, text: &str) {
    qc.undo_stack.push((text.to_string(), qc.pos));
    if qc.undo_stack.len() > MAX_UNDO {
        qc.undo_stack.remove(0);
    }
    qc.redo_stack.clear();
}

/// `w`: the start of the next word (or end-of-line if there isn't one).
fn word_forward(chars: &[char], pos: usize, big: bool) -> usize {
    let len = chars.len();
    let mut i = pos;
    if i >= len {
        return len;
    }
    let start = class(chars[i], big);
    if start != Class::Blank {
        while i < len && class(chars[i], big) == start {
            i += 1;
        }
    }
    while i < len && class(chars[i], big) == Class::Blank {
        i += 1;
    }
    i
}

/// `b`: the start of the previous word.
fn word_backward(chars: &[char], pos: usize, big: bool) -> usize {
    if pos == 0 || chars.is_empty() {
        return 0;
    }
    let mut i = (pos - 1).min(chars.len() - 1);
    while i > 0 && class(chars[i], big) == Class::Blank {
        i -= 1;
    }
    if class(chars[i], big) != Class::Blank {
        let c = class(chars[i], big);
        while i > 0 && class(chars[i - 1], big) == c {
            i -= 1;
        }
    }
    i
}

/// `e`: the end of the current word, or of the next one if the cursor is
/// already on the last character of this one.
fn word_end(chars: &[char], pos: usize, big: bool) -> usize {
    let len = chars.len();
    if len == 0 {
        return 0;
    }
    let mut i = (pos + 1).min(len);
    while i < len && class(chars[i], big) == Class::Blank {
        i += 1;
    }
    if i < len {
        let c = class(chars[i], big);
        while i + 1 < len && class(chars[i + 1], big) == c {
            i += 1;
        }
    }
    i.min(len - 1)
}

/// `ge`: the end of the previous word.
fn word_end_backward(chars: &[char], pos: usize, big: bool) -> usize {
    if chars.is_empty() {
        return 0;
    }
    let mut i = pos.min(chars.len() - 1) as isize;
    let start = class(chars[i as usize], big);
    if start != Class::Blank {
        while i >= 0 && class(chars[i as usize], big) == start {
            i -= 1;
        }
    }
    while i >= 0 && class(chars[i as usize], big) == Class::Blank {
        i -= 1;
    }
    i.max(0) as usize
}

/// `^`: the first non-blank character.
fn first_non_blank(chars: &[char]) -> usize {
    chars
        .iter()
        .position(|c| !c.is_whitespace())
        .unwrap_or(chars.len().saturating_sub(1))
}

/// `f`/`F`/`t`/`T` `count` times from `pos`; `None` when there aren't
/// enough matches (the motion fails, as in Vim).
fn find_char(
    chars: &[char],
    pos: usize,
    kind: Find,
    c: char,
    count: usize,
    repeat: bool,
) -> Option<usize> {
    let mut at = pos;
    for n in 0..count {
        // `;` after `t`/`T` steps over the match right next to the cursor
        // (otherwise it would never move), as Vim's cpo-; does.
        let skip = repeat && n == 0 && matches!(kind, Find::T | Find::BigT);
        at = match kind {
            Find::F | Find::T => {
                let from = at + 1 + usize::from(skip);
                let i = (from..chars.len()).find(|&i| chars[i] == c)?;
                if kind == Find::T && n + 1 == count {
                    return Some(i - 1).filter(|&t| t >= pos);
                }
                i
            }
            Find::BigF | Find::BigT => {
                let to = at.checked_sub(usize::from(skip))?;
                let i = (0..to).rev().find(|&i| chars[i] == c)?;
                if kind == Find::BigT && n + 1 == count {
                    return Some(i + 1).filter(|&t| t <= pos);
                }
                i
            }
        };
    }
    Some(at)
}

/// A text object's char range `[start, end)` around `pos`.
fn text_object(
    chars: &[char],
    pos: usize,
    around: bool,
    obj: char,
    count: usize,
) -> Option<(usize, usize)> {
    let len = chars.len();
    if len == 0 {
        return None;
    }
    let pos = pos.min(len - 1);
    match obj {
        'w' | 'W' => {
            let big = obj == 'W';
            let run = |i: usize| -> (usize, usize) {
                let c = class(chars[i], big);
                let mut s = i;
                while s > 0 && class(chars[s - 1], big) == c {
                    s -= 1;
                }
                let mut e = i + 1;
                while e < len && class(chars[e], big) == c {
                    e += 1;
                }
                (s, e)
            };
            let (mut s, mut e) = run(pos);
            for _ in 1..count {
                if e >= len {
                    break;
                }
                e = run(e).1;
            }
            if around {
                if class(chars[pos], big) == Class::Blank {
                    // On blanks, `aw` is the blanks plus the next word.
                    if e < len {
                        e = run(e).1;
                    }
                } else if e < len && class(chars[e], big) == Class::Blank {
                    e = run(e).1;
                } else {
                    // No trailing blanks: take the leading ones instead.
                    while s > 0 && class(chars[s - 1], big) == Class::Blank {
                        s -= 1;
                    }
                }
            }
            Some((s, e))
        }
        '"' | '\'' | '`' => {
            let quotes: Vec<usize> = (0..len)
                .filter(|&i| chars[i] == obj && (i == 0 || chars[i - 1] != '\\'))
                .collect();
            let pair = quotes
                .as_chunks::<2>()
                .0
                .iter()
                .find(|p| p[0] <= pos && pos <= p[1])
                .or_else(|| quotes.as_chunks::<2>().0.iter().find(|p| p[0] > pos))?;
            let (a, b) = (pair[0], pair[1]);
            if !around {
                return Some((a + 1, b));
            }
            let mut e = b + 1;
            let mut s = a;
            if e < len && chars[e].is_whitespace() {
                while e < len && chars[e].is_whitespace() {
                    e += 1;
                }
            } else {
                while s > 0 && chars[s - 1].is_whitespace() {
                    s -= 1;
                }
            }
            Some((s, e))
        }
        _ => {
            let (open, close) = match obj {
                '(' | ')' | 'b' => ('(', ')'),
                '[' | ']' => ('[', ']'),
                '{' | '}' | 'B' => ('{', '}'),
                '<' | '>' => ('<', '>'),
                _ => return None,
            };
            let mut from = pos;
            let mut found = None;
            for _ in 0..count.max(1) {
                // The unmatched opening bracket at or before `from`.
                let mut depth = 0usize;
                let mut o = None;
                let mut i = from as isize;
                while i >= 0 {
                    let c = chars[i as usize];
                    if c == close && (i as usize) != from {
                        depth += 1;
                    } else if c == open {
                        if depth == 0 {
                            o = Some(i as usize);
                            break;
                        }
                        depth -= 1;
                    }
                    i -= 1;
                }
                let o = o?;
                let mut depth = 0usize;
                let c = (o + 1..len).find(|&j| {
                    if chars[j] == open {
                        depth += 1;
                    } else if chars[j] == close {
                        if depth == 0 {
                            return true;
                        }
                        depth -= 1;
                    }
                    false
                })?;
                found = Some((o, c));
                if o == 0 {
                    break;
                }
                from = o - 1;
            }
            let (o, c) = found?;
            Some(if around { (o, c + 1) } else { (o + 1, c) })
        }
    }
}

/// Strips characters a one-line query field must never contain: a pasted
/// newline could otherwise submit the field (as Enter) or corrupt the
/// single-row display, so it (and a lone CR) is dropped -- the same
/// sanitizing `Editor::insert_paste` already applies to a Command-mode
/// prompt.
pub fn sanitize_paste(text: &str) -> String {
    text.chars().filter(|&c| c != '\n' && c != '\r').collect()
}

/// Inserts already-sanitized `pasted` at the cursor and advances it past
/// the inserted text (clamped to the last character when in Normal
/// sub-mode, same as every other cursor-moving command below). Returns
/// whether anything was actually inserted, so callers only refilter /
/// reschedule when the text really changed.
pub fn paste_at(text: &mut String, qc: &mut QueryCursor, pasted: &str) -> bool {
    if pasted.is_empty() {
        return false;
    }
    push_undo(qc, text);
    let mut chars: Vec<char> = text.chars().collect();
    let pos = qc.pos.min(chars.len());
    let inserted: Vec<char> = pasted.chars().collect();
    let n = inserted.len();
    chars.splice(pos..pos, inserted);
    let len = chars.len();
    *text = chars.into_iter().collect();
    qc.pos = if qc.insert {
        (pos + n).min(len)
    } else {
        (pos + n).min(len.saturating_sub(1))
    };
    true
}

/// Feeds one key to a field. `text` is the field's own string, `qc` its
/// cursor and sub-mode, `regs` the editor's registers (yank, delete and
/// put use them as a buffer does).
pub fn handle(text: &mut String, qc: &mut QueryCursor, key: Key, regs: &mut Registers) -> Outcome {
    let start_idle = qc.is_normal() && !qc.is_pending();
    if !qc.replaying && start_idle && qc.recording.is_none() {
        qc.recording = Some(Vec::new());
        qc.recording_changed = false;
        qc.no_record = false;
    }
    if !qc.replaying {
        if let Some(r) = &mut qc.recording {
            r.push(key);
        }
    }
    let before = text.clone();
    let out = step(text, qc, key, regs);
    if !qc.replaying {
        if *text != before {
            qc.recording_changed = true;
        }
        if qc.visual.is_some() {
            // Visual-mode changes are not repeated by `.` here.
            qc.recording = None;
        } else if qc.is_normal() && !qc.is_pending() {
            if let Some(rec) = qc.recording.take() {
                if qc.recording_changed && !qc.no_record {
                    qc.last_change = rec;
                }
            }
        }
    }
    out
}

fn step(text: &mut String, qc: &mut QueryCursor, key: Key, regs: &mut Registers) -> Outcome {
    let len = text.chars().count();
    if qc.insert {
        qc.pos = qc.pos.min(len);
        return insert_key(text, qc, key, regs);
    }
    let max_normal = len.saturating_sub(1);
    qc.pos = qc.pos.min(max_normal);
    if let Some(v) = &mut qc.visual {
        v.anchor = v.anchor.min(max_normal);
    }
    let key = match key {
        Key::Literal(c) => Key::Char(c),
        k => k,
    };
    let out = normal_key(text, qc, key, regs);
    let len = text.chars().count();
    if !qc.insert {
        qc.pos = qc.pos.min(len.saturating_sub(1));
    }
    out
}

/// Starts (or continues) the undo step of an Insert run.
fn insert_snapshot(qc: &mut QueryCursor, text: &str) {
    if !qc.insert_group {
        push_undo(qc, text);
        qc.insert_group = true;
    }
}

fn insert_key(text: &mut String, qc: &mut QueryCursor, key: Key, regs: &mut Registers) -> Outcome {
    let mut chars: Vec<char> = text.chars().collect();
    if qc.pending.awaiting == Some(Await::InsertRegister) {
        qc.pending = Pending::default();
        let Key::Char(r) = key else {
            return Outcome::Done(false);
        };
        let pasted = regs
            .get(Some(r))
            .map(|e| sanitize_paste(&e.text))
            .unwrap_or_default();
        if pasted.is_empty() {
            return Outcome::Done(false);
        }
        insert_snapshot(qc, text);
        let n = pasted.chars().count();
        chars.splice(qc.pos..qc.pos, pasted.chars());
        qc.pos += n;
        *text = chars.into_iter().collect();
        return Outcome::Done(true);
    }
    match key {
        Key::Char(c) | Key::Literal(c) => {
            insert_snapshot(qc, text);
            chars.insert(qc.pos, c);
            qc.pos += 1;
        }
        Key::Backspace | Key::Ctrl('h') => {
            if qc.pos == 0 {
                return Outcome::Done(false);
            }
            insert_snapshot(qc, text);
            qc.pos -= 1;
            chars.remove(qc.pos);
        }
        Key::Delete => {
            if qc.pos >= chars.len() {
                return Outcome::Done(false);
            }
            insert_snapshot(qc, text);
            chars.remove(qc.pos);
        }
        // Readline/vim-insert-mode word-delete and clear-to-start --
        // available without leaving Insert sub-mode.
        Key::Ctrl('w') => {
            let start = word_backward(&chars, qc.pos, false);
            if start >= qc.pos {
                return Outcome::Done(false);
            }
            insert_snapshot(qc, text);
            chars.drain(start..qc.pos);
            qc.pos = start;
        }
        Key::Ctrl('u') => {
            if qc.pos == 0 {
                return Outcome::Done(false);
            }
            insert_snapshot(qc, text);
            chars.drain(0..qc.pos);
            qc.pos = 0;
        }
        Key::Ctrl('r') => {
            qc.pending.awaiting = Some(Await::InsertRegister);
            return Outcome::Done(false);
        }
        Key::Left => {
            qc.pos = qc.pos.saturating_sub(1);
            return Outcome::Done(false);
        }
        Key::Right => {
            qc.pos = (qc.pos + 1).min(chars.len());
            return Outcome::Done(false);
        }
        Key::Home => {
            qc.pos = 0;
            return Outcome::Done(false);
        }
        Key::End => {
            qc.pos = chars.len();
            return Outcome::Done(false);
        }
        Key::Esc => {
            qc.insert = false;
            qc.insert_group = false;
            qc.pos = qc.pos.saturating_sub(1);
            return Outcome::Done(false);
        }
        k => return Outcome::Pass(k),
    }
    *text = chars.into_iter().collect();
    Outcome::Done(true)
}

/// Where a motion lands, for moving or for an operator's range.
enum Motion {
    To {
        pos: usize,
        inclusive: bool,
    },
    /// The whole field (`dd`, `dgg`, `dG`).
    Line,
}

/// Enters Insert at `pos`; the run's undo snapshot is taken by its first
/// edit.
fn enter_insert(qc: &mut QueryCursor, pos: usize) {
    qc.insert = true;
    qc.insert_group = false;
    qc.visual = None;
    qc.pos = pos;
}

fn normal_key(text: &mut String, qc: &mut QueryCursor, key: Key, regs: &mut Registers) -> Outcome {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let pending = qc.pending;

    // Completing an awaited character.
    if let Some(aw) = pending.awaiting {
        qc.pending.awaiting = None;
        if key == Key::Esc {
            qc.pending = Pending::default();
            return Outcome::Done(false);
        }
        match aw {
            Await::Register => {
                if let Key::Char(r) = key {
                    qc.pending.reg = Some(r);
                } else {
                    qc.pending = Pending::default();
                }
                return Outcome::Done(false);
            }
            Await::Find(kind) => {
                let Key::Char(c) = key else {
                    qc.pending = Pending::default();
                    return Outcome::Done(false);
                };
                qc.last_find = Some((kind, c));
                let count = total_count(&pending);
                let m = find_char(&chars, qc.pos, kind, c, count, false).map(|t| Motion::To {
                    pos: t,
                    inclusive: matches!(kind, Find::F | Find::T),
                });
                return finish_motion(text, qc, m, regs);
            }
            Await::Replace => {
                qc.pending = Pending::default();
                let Key::Char(c) = key else {
                    return Outcome::Done(false);
                };
                if let Some((s, e)) = qc.selection(text) {
                    qc.visual = None;
                    qc.pos = s;
                    return replace_chars(text, qc, c, e - s);
                }
                return replace_chars(text, qc, c, total_count(&pending));
            }
            Await::Object { around } => {
                let Key::Char(c) = key else {
                    qc.pending = Pending::default();
                    return Outcome::Done(false);
                };
                let count = total_count(&pending);
                let range = text_object(&chars, qc.pos, around, c, count);
                qc.pending.count = None;
                qc.pending.op_count = None;
                let Some((s, e)) = range else {
                    qc.pending = Pending::default();
                    return Outcome::Done(false);
                };
                if qc.visual.is_some() {
                    qc.visual = Some(Visual {
                        anchor: s,
                        line: false,
                    });
                    qc.pos = e.saturating_sub(1).max(s);
                    qc.pending = Pending::default();
                    return Outcome::Done(false);
                }
                return apply_pending_op(text, qc, s, e, false, regs);
            }
            Await::G => {
                let Key::Char(c) = key else {
                    qc.pending = Pending::default();
                    return Outcome::Done(false);
                };
                match c {
                    'e' | 'E' => {
                        let count = total_count(&pending);
                        let mut t = qc.pos;
                        for _ in 0..count {
                            t = word_end_backward(&chars, t, c == 'E');
                        }
                        return finish_motion(
                            text,
                            qc,
                            Some(Motion::To {
                                pos: t,
                                inclusive: true,
                            }),
                            regs,
                        );
                    }
                    'g' => {
                        if pending.op.is_some() {
                            return finish_motion(text, qc, Some(Motion::Line), regs);
                        }
                        qc.pending = Pending::default();
                        if qc.visual.is_some() {
                            qc.pos = 0;
                            return Outcome::Done(false);
                        }
                        return Outcome::Pass(Key::Home);
                    }
                    '~' | 'u' | 'U' => {
                        let op = match c {
                            '~' => Op::Tilde,
                            'u' => Op::Lower,
                            _ => Op::Upper,
                        };
                        if qc.visual.is_some() {
                            qc.pending = Pending::default();
                            return visual_op(text, qc, op, false, regs);
                        }
                        return start_operator(text, qc, op, regs);
                    }
                    'I' => {
                        qc.pending = Pending::default();
                        enter_insert(qc, 0);
                        return Outcome::Done(false);
                    }
                    _ => {
                        qc.pending = Pending::default();
                        return Outcome::Done(false);
                    }
                }
            }
            Await::InsertRegister => {}
        }
    }

    // Counts. `0` with no count so far is the motion.
    if let Key::Char(c @ '0'..='9') = key {
        if c != '0' || pending.count.is_some() {
            let d = c as usize - '0' as usize;
            qc.pending.count = Some(
                pending
                    .count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(d)
                    .min(9999),
            );
            return Outcome::Done(false);
        }
    }

    // A motion?
    if let Some(m) = motion_for(&chars, qc, key) {
        return finish_motion(text, qc, Some(m), regs);
    }

    if qc.visual.is_some() {
        return visual_key(text, qc, key, regs);
    }

    // Operator-pending: the doubled form, a text object, or cancel.
    if let Some(op) = pending.op {
        return match key {
            Key::Char(c) if c == op.double() => finish_motion(text, qc, Some(Motion::Line), regs),
            Key::Char(c @ ('i' | 'a')) => {
                qc.pending.awaiting = Some(Await::Object { around: c == 'a' });
                Outcome::Done(false)
            }
            Key::Char(c) if Find::from_char(c).is_some() => {
                qc.pending.awaiting = Some(Await::Find(Find::from_char(c).unwrap()));
                Outcome::Done(false)
            }
            Key::Char('g') => {
                qc.pending.awaiting = Some(Await::G);
                Outcome::Done(false)
            }
            Key::Char('G') => finish_motion(text, qc, Some(Motion::Line), regs),
            Key::Char('"') => {
                qc.pending.awaiting = Some(Await::Register);
                Outcome::Done(false)
            }
            _ => {
                qc.pending = Pending::default();
                Outcome::Done(false)
            }
        };
    }

    let count = total_count(&pending);
    let reg = pending.reg;
    let mut reset = true;
    let out = match key {
        Key::Esc => {
            if qc.is_pending() {
                Outcome::Done(false)
            } else {
                Outcome::Pass(Key::Esc)
            }
        }
        Key::Char('"') => {
            qc.pending.awaiting = Some(Await::Register);
            reset = false;
            Outcome::Done(false)
        }
        Key::Char(c) if Find::from_char(c).is_some() => {
            qc.pending.awaiting = Some(Await::Find(Find::from_char(c).unwrap()));
            reset = false;
            Outcome::Done(false)
        }
        Key::Char('g') => {
            qc.pending.awaiting = Some(Await::G);
            reset = false;
            Outcome::Done(false)
        }
        Key::Char('r') => {
            qc.pending.awaiting = Some(Await::Replace);
            reset = false;
            Outcome::Done(false)
        }
        Key::Char('d') => return start_operator(text, qc, Op::Delete, regs),
        Key::Char('c') => return start_operator(text, qc, Op::Change, regs),
        Key::Char('y') => return start_operator(text, qc, Op::Yank, regs),
        Key::Char('i') => {
            enter_insert(qc, qc.pos);
            Outcome::Done(false)
        }
        Key::Char('a') => {
            enter_insert(qc, (qc.pos + 1).min(len));
            Outcome::Done(false)
        }
        Key::Char('I') => {
            enter_insert(qc, if len == 0 { 0 } else { first_non_blank(&chars) });
            Outcome::Done(false)
        }
        Key::Char('A') => {
            enter_insert(qc, len);
            Outcome::Done(false)
        }
        Key::Char('x') | Key::Delete => {
            let e = (qc.pos + count).min(len);
            qc.pending.op = Some(Op::Delete);
            return apply_pending_op(text, qc, qc.pos, e, false, regs);
        }
        Key::Char('X') => {
            let s = qc.pos.saturating_sub(count);
            qc.pending.op = Some(Op::Delete);
            return apply_pending_op(text, qc, s, qc.pos, false, regs);
        }
        Key::Char('D') => {
            qc.pending.op = Some(Op::Delete);
            return apply_pending_op(text, qc, qc.pos, len, false, regs);
        }
        Key::Char('C') => {
            qc.pending.op = Some(Op::Change);
            return apply_pending_op(text, qc, qc.pos, len, false, regs);
        }
        Key::Char('s') => {
            let e = (qc.pos + count).min(len);
            qc.pending.op = Some(Op::Change);
            return apply_pending_op(text, qc, qc.pos, e, false, regs);
        }
        Key::Char('S') => {
            qc.pending.op = Some(Op::Change);
            return apply_pending_op(text, qc, 0, len, true, regs);
        }
        Key::Char('Y') => {
            qc.pending.op = Some(Op::Yank);
            return apply_pending_op(text, qc, 0, len, true, regs);
        }
        Key::Char('~') => {
            if len == 0 {
                Outcome::Done(false)
            } else {
                let e = (qc.pos + count).min(len);
                push_undo(qc, text);
                let mut chars = chars;
                for c in &mut chars[qc.pos..e] {
                    *c = toggle_case(*c);
                }
                *text = chars.into_iter().collect();
                qc.pos = e.min(len - 1);
                Outcome::Done(true)
            }
        }
        Key::Char(c @ ('p' | 'P')) => put(text, qc, reg, count, c == 'p', regs),
        Key::Char('u') => {
            qc.no_record = true;
            undo(text, qc, count)
        }
        Key::Ctrl('r') => {
            qc.no_record = true;
            redo(text, qc, count)
        }
        Key::Char('.') => {
            qc.no_record = true;
            qc.pending = Pending::default();
            return repeat_last(text, qc, pending.count, regs);
        }
        Key::Char('v') => {
            qc.visual = Some(Visual {
                anchor: qc.pos,
                line: false,
            });
            Outcome::Done(false)
        }
        Key::Char('V') => {
            qc.visual = Some(Visual {
                anchor: qc.pos,
                line: true,
            });
            Outcome::Done(false)
        }
        // List motions and the like belong to the surrounding widget.
        Key::Char(c @ ('j' | 'k' | 'G' | ':')) => Outcome::Pass(Key::Char(c)),
        // Any other letter is a no-op, swallowed the way a buffer's Normal
        // mode swallows an unmapped key.
        Key::Char(_) => Outcome::Done(false),
        k => Outcome::Pass(k),
    };
    if reset {
        qc.pending = Pending::default();
    }
    out
}

fn total_count(p: &Pending) -> usize {
    p.op_count
        .unwrap_or(1)
        .saturating_mul(p.count.unwrap_or(1))
        .max(1)
}

fn toggle_case(c: char) -> char {
    if c.is_uppercase() {
        c.to_lowercase().next().unwrap_or(c)
    } else {
        c.to_uppercase().next().unwrap_or(c)
    }
}

/// The plain motions (no awaited character).
fn motion_for(chars: &[char], qc: &mut QueryCursor, key: Key) -> Option<Motion> {
    let len = chars.len();
    let count = total_count(&qc.pending);
    let pos = qc.pos;
    let op = qc.pending.op;
    let to = |pos: usize, inclusive: bool| Some(Motion::To { pos, inclusive });
    match key {
        Key::Char('h') | Key::Left | Key::Backspace => to(pos.saturating_sub(count), false),
        Key::Char('l') | Key::Right | Key::Char(' ') => to((pos + count).min(len), false),
        Key::Char('0') | Key::Home => to(0, false),
        Key::Char('^') => to(if len == 0 { 0 } else { first_non_blank(chars) }, false),
        Key::Char('$') | Key::End => to(len.saturating_sub(1), true),
        Key::Char('|') => to((count - 1).min(len.saturating_sub(1)), false),
        Key::Char(c @ ('w' | 'W')) => {
            let big = c == 'W';
            // `cw` on a word is `ce`, as in Vim.
            if op == Some(Op::Change) && pos < len && class(chars[pos], big) != Class::Blank {
                let mut t = pos;
                for n in 0..count {
                    // The first `e` from inside a word stays in it.
                    t = if n == 0
                        && pos + 1 < len
                        && class(chars[pos + 1], big) == class(chars[pos], big)
                    {
                        word_end(chars, t, big)
                    } else if n == 0 {
                        t
                    } else {
                        word_end(chars, t, big)
                    };
                }
                return to(t, true);
            }
            let mut t = pos;
            for _ in 0..count {
                t = word_forward(chars, t, big);
            }
            to(t, false)
        }
        Key::Char(c @ ('b' | 'B')) => {
            let mut t = pos;
            for _ in 0..count {
                t = word_backward(chars, t, c == 'B');
            }
            to(t, false)
        }
        Key::Char(c @ ('e' | 'E')) => {
            let mut t = pos;
            for _ in 0..count {
                t = word_end(chars, t, c == 'E');
            }
            to(t, true)
        }
        Key::Char(c @ (';' | ',')) => {
            let (kind, ch) = qc.last_find?;
            let kind = if c == ',' { kind.reversed() } else { kind };
            let t = find_char(chars, pos, kind, ch, count, true);
            Some(match t {
                Some(t) => Motion::To {
                    pos: t,
                    inclusive: matches!(kind, Find::F | Find::T),
                },
                // A failed repeat is a no-op motion.
                None => Motion::To {
                    pos,
                    inclusive: false,
                },
            })
        }
        _ => None,
    }
}

/// Moves the cursor (Normal, Visual) or applies the pending operator.
fn finish_motion(
    text: &mut String,
    qc: &mut QueryCursor,
    m: Option<Motion>,
    regs: &mut Registers,
) -> Outcome {
    let len = text.chars().count();
    let Some(m) = m else {
        qc.pending = Pending::default();
        return Outcome::Done(false);
    };
    if qc.pending.op.is_none() {
        qc.pending = Pending::default();
        qc.pos = match m {
            Motion::To { pos, .. } => pos.min(len.saturating_sub(1)),
            Motion::Line => 0,
        };
        return Outcome::Done(false);
    }
    match m {
        Motion::Line => apply_pending_op(text, qc, 0, len, true, regs),
        Motion::To { pos: t, inclusive } => {
            let pos = qc.pos;
            let (s, e) = if t >= pos {
                (pos, if inclusive { t + 1 } else { t })
            } else {
                (t, if inclusive { pos + 1 } else { pos })
            };
            apply_pending_op(text, qc, s.min(len), e.min(len), false, regs)
        }
    }
}

fn start_operator(
    text: &mut String,
    qc: &mut QueryCursor,
    op: Op,
    regs: &mut Registers,
) -> Outcome {
    if let Some(cur) = qc.pending.op {
        // `gugu`, `g~g~`: the doubled form through the `g` prefix.
        if cur == op {
            let len = text.chars().count();
            return apply_pending_op(text, qc, 0, len, true, regs);
        }
        qc.pending = Pending::default();
        return Outcome::Done(false);
    }
    qc.pending.op = Some(op);
    qc.pending.op_count = qc.pending.count.take();
    Outcome::Done(false)
}

/// Applies the pending operator to `[s, e)` and clears the pending state.
fn apply_pending_op(
    text: &mut String,
    qc: &mut QueryCursor,
    s: usize,
    e: usize,
    linewise: bool,
    regs: &mut Registers,
) -> Outcome {
    let p = std::mem::take(&mut qc.pending);
    let Some(op) = p.op else {
        return Outcome::Done(false);
    };
    apply_op(text, qc, op, s, e, linewise, p.reg, regs)
}

#[allow(clippy::too_many_arguments)]
fn apply_op(
    text: &mut String,
    qc: &mut QueryCursor,
    op: Op,
    s: usize,
    e: usize,
    linewise: bool,
    reg: Option<char>,
    regs: &mut Registers,
) -> Outcome {
    let mut chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let (s, e) = (s.min(len), e.min(len).max(s.min(len)));
    let slice: String = chars[s..e].iter().collect();
    let reg_text = if linewise {
        format!("{slice}\n")
    } else {
        slice.clone()
    };
    qc.visual = None;
    match op {
        Op::Yank => {
            if !slice.is_empty() || linewise {
                regs.yank(reg, reg_text, linewise);
            }
            if !linewise {
                qc.pos = s;
            }
            Outcome::Done(false)
        }
        Op::Delete | Op::Change => {
            let changed = s < e;
            if changed {
                push_undo(qc, text);
                regs.delete(reg, reg_text, linewise);
                chars.drain(s..e);
                *text = chars.into_iter().collect();
            }
            qc.pos = s;
            if op == Op::Change {
                enter_insert(qc, s);
                // The deletion and the typing that follows undo together.
                qc.insert_group = changed;
            }
            Outcome::Done(changed)
        }
        Op::Tilde | Op::Lower | Op::Upper => {
            let mapped: Vec<char> = chars[s..e]
                .iter()
                .map(|&c| match op {
                    Op::Tilde => toggle_case(c),
                    Op::Lower => c.to_lowercase().next().unwrap_or(c),
                    _ => c.to_uppercase().next().unwrap_or(c),
                })
                .collect();
            qc.pos = s;
            if mapped[..] == chars[s..e] {
                return Outcome::Done(false);
            }
            push_undo(qc, text);
            chars.splice(s..e, mapped);
            *text = chars.into_iter().collect();
            Outcome::Done(true)
        }
    }
}

/// `r{c}`: replaces `count` characters from the cursor.
fn replace_chars(text: &mut String, qc: &mut QueryCursor, c: char, count: usize) -> Outcome {
    let mut chars: Vec<char> = text.chars().collect();
    if count == 0 || qc.pos + count > chars.len() {
        return Outcome::Done(false);
    }
    push_undo(qc, text);
    for ch in &mut chars[qc.pos..qc.pos + count] {
        *ch = c;
    }
    qc.pos += count - 1;
    *text = chars.into_iter().collect();
    Outcome::Done(true)
}

/// `p`/`P`: puts register `reg` after/before the cursor `count` times.
fn put(
    text: &mut String,
    qc: &mut QueryCursor,
    reg: Option<char>,
    count: usize,
    after: bool,
    regs: &mut Registers,
) -> Outcome {
    let Some(entry) = regs.get(reg) else {
        return Outcome::Done(false);
    };
    let one = sanitize_paste(&entry.text);
    if one.is_empty() {
        return Outcome::Done(false);
    }
    let pasted = one.repeat(count);
    let mut chars: Vec<char> = text.chars().collect();
    let at = if after && !chars.is_empty() {
        (qc.pos + 1).min(chars.len())
    } else {
        qc.pos.min(chars.len())
    };
    push_undo(qc, text);
    let n = pasted.chars().count();
    chars.splice(at..at, pasted.chars());
    *text = chars.into_iter().collect();
    qc.pos = at + n - 1;
    Outcome::Done(true)
}

fn undo(text: &mut String, qc: &mut QueryCursor, count: usize) -> Outcome {
    let mut changed = false;
    for _ in 0..count {
        let Some((old, pos)) = qc.undo_stack.pop() else {
            break;
        };
        qc.redo_stack.push((std::mem::replace(text, old), qc.pos));
        qc.pos = pos;
        changed = true;
    }
    Outcome::Done(changed)
}

fn redo(text: &mut String, qc: &mut QueryCursor, count: usize) -> Outcome {
    let mut changed = false;
    for _ in 0..count {
        let Some((new, pos)) = qc.redo_stack.pop() else {
            break;
        };
        qc.undo_stack.push((std::mem::replace(text, new), qc.pos));
        qc.pos = pos;
        changed = true;
    }
    Outcome::Done(changed)
}

/// `.`: replays the last change, with `count` replacing its own count.
fn repeat_last(
    text: &mut String,
    qc: &mut QueryCursor,
    count: Option<usize>,
    regs: &mut Registers,
) -> Outcome {
    let mut keys = qc.last_change.clone();
    if keys.is_empty() {
        return Outcome::Done(false);
    }
    if let Some(n) = count {
        let digits = keys
            .iter()
            .take_while(|k| matches!(k, Key::Char('1'..='9')) || matches!(k, Key::Char('0')))
            .count();
        keys.drain(..digits);
        let prefix: Vec<Key> = n.to_string().chars().map(Key::Char).collect();
        keys.splice(0..0, prefix);
    }
    let before = text.clone();
    qc.replaying = true;
    for k in keys {
        step(text, qc, k, regs);
    }
    qc.replaying = false;
    if qc.insert {
        // A replayed change always ends back in Normal.
        step(text, qc, Key::Esc, regs);
    }
    Outcome::Done(*text != before)
}

/// Keys in Visual sub-mode (motions were handled already).
fn visual_key(text: &mut String, qc: &mut QueryCursor, key: Key, regs: &mut Registers) -> Outcome {
    let pending = std::mem::take(&mut qc.pending);
    let v = qc.visual.expect("visual");
    let len = text.chars().count();
    let line_op = |op| (op, true);
    let char_op = |op| (op, false);
    let (op, line) = match key {
        Key::Esc => {
            qc.visual = None;
            return Outcome::Done(false);
        }
        Key::Char('v') => {
            qc.visual = if v.line {
                Some(Visual { line: false, ..v })
            } else {
                None
            };
            return Outcome::Done(false);
        }
        Key::Char('V') => {
            qc.visual = if v.line {
                None
            } else {
                Some(Visual { line: true, ..v })
            };
            return Outcome::Done(false);
        }
        Key::Char('o') | Key::Char('O') => {
            qc.visual = Some(Visual {
                anchor: qc.pos,
                ..v
            });
            qc.pos = v.anchor;
            return Outcome::Done(false);
        }
        Key::Char(c @ ('i' | 'a')) => {
            qc.pending = Pending {
                awaiting: Some(Await::Object { around: c == 'a' }),
                ..pending
            };
            return Outcome::Done(false);
        }
        Key::Char(c) if Find::from_char(c).is_some() => {
            qc.pending = Pending {
                awaiting: Some(Await::Find(Find::from_char(c).unwrap())),
                ..pending
            };
            return Outcome::Done(false);
        }
        Key::Char('g') => {
            qc.pending = Pending {
                awaiting: Some(Await::G),
                ..pending
            };
            return Outcome::Done(false);
        }
        Key::Char('"') => {
            qc.pending = Pending {
                awaiting: Some(Await::Register),
                ..pending
            };
            return Outcome::Done(false);
        }
        Key::Char('r') => {
            qc.pending = Pending {
                awaiting: Some(Await::Replace),
                ..pending
            };
            return Outcome::Done(false);
        }
        Key::Char('G') => {
            qc.pos = len.saturating_sub(1);
            return Outcome::Done(false);
        }
        Key::Char('I') => {
            let (s, _) = qc.selection(text).unwrap_or((0, 0));
            enter_insert(qc, s);
            return Outcome::Done(false);
        }
        Key::Char('A') => {
            let (_, e) = qc.selection(text).unwrap_or((0, 0));
            enter_insert(qc, e);
            return Outcome::Done(false);
        }
        Key::Char(c @ ('p' | 'P')) => {
            let Some((s, e)) = qc.selection(text) else {
                return Outcome::Done(false);
            };
            let Some(new) = regs.get(pending.reg).map(|e| sanitize_paste(&e.text)) else {
                qc.visual = None;
                return Outcome::Done(false);
            };
            let mut chars: Vec<char> = text.chars().collect();
            let old: String = chars[s..e].iter().collect();
            push_undo(qc, text);
            let n = new.chars().count();
            chars.splice(s..e, new.chars());
            *text = chars.into_iter().collect();
            // `p` puts the replaced text in the unnamed register; `P`
            // leaves the registers alone.
            if c == 'p' && !old.is_empty() {
                regs.delete(None, old, v.line);
            }
            qc.visual = None;
            qc.pos = (s + n).saturating_sub(1);
            return Outcome::Done(true);
        }
        Key::Char('d') | Key::Char('x') | Key::Delete => char_op(Op::Delete),
        Key::Char('X') | Key::Char('D') => line_op(Op::Delete),
        Key::Char('c') | Key::Char('s') => char_op(Op::Change),
        Key::Char('C') | Key::Char('S') | Key::Char('R') => line_op(Op::Change),
        Key::Char('y') => char_op(Op::Yank),
        Key::Char('Y') => line_op(Op::Yank),
        Key::Char('~') => char_op(Op::Tilde),
        Key::Char('u') => char_op(Op::Lower),
        Key::Char('U') => char_op(Op::Upper),
        Key::Char(_) => return Outcome::Done(false),
        k => return Outcome::Pass(k),
    };
    qc.pending.reg = pending.reg;
    visual_op(text, qc, op, line, regs)
}

/// Applies `op` to the Visual selection (the whole field when `line`).
fn visual_op(
    text: &mut String,
    qc: &mut QueryCursor,
    op: Op,
    line: bool,
    regs: &mut Registers,
) -> Outcome {
    let reg = std::mem::take(&mut qc.pending).reg;
    let Some((mut s, mut e)) = qc.selection(text) else {
        return Outcome::Done(false);
    };
    let linewise = line || qc.visual.is_some_and(|v| v.line);
    if linewise {
        s = 0;
        e = text.chars().count();
    }
    apply_op(text, qc, op, s, e, linewise, reg, regs)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `keys` (Vim notation for Esc: `<Esc>`, plus `<C-r>`) to a
    /// field holding `text` with the cursor at `pos` in Normal sub-mode.
    struct Field {
        text: String,
        qc: QueryCursor,
        regs: Registers,
    }

    impl Field {
        fn normal(text: &str, pos: usize) -> Field {
            Field {
                text: text.to_string(),
                qc: QueryCursor {
                    pos,
                    insert: false,
                    ..QueryCursor::default()
                },
                regs: Registers::new(false),
            }
        }
        fn insert(text: &str) -> Field {
            Field {
                text: text.to_string(),
                qc: QueryCursor::at_end(text),
                regs: Registers::new(false),
            }
        }
        fn key(&mut self, k: Key) -> Outcome {
            handle(&mut self.text, &mut self.qc, k, &mut self.regs)
        }
        fn keys(&mut self, s: &str) -> &mut Self {
            let mut rest = s;
            while !rest.is_empty() {
                let (k, n) = if rest.starts_with("<Esc>") {
                    (Key::Esc, 5)
                } else if rest.starts_with("<C-r>") {
                    (Key::Ctrl('r'), 5)
                } else if rest.starts_with("<BS>") {
                    (Key::Backspace, 4)
                } else {
                    let c = rest.chars().next().unwrap();
                    (Key::Char(c), c.len_utf8())
                };
                self.key(k);
                rest = &rest[n..];
            }
            self
        }
        fn reg(&mut self, r: Option<char>) -> String {
            self.regs.get(r).map(|e| e.text.clone()).unwrap_or_default()
        }
    }

    #[test]
    fn typing_inserts_at_cursor_not_just_at_the_end() {
        let mut f = Field::insert("helloworld");
        f.qc.pos = 5;
        assert_eq!(f.key(Key::Char(' ')), Outcome::Done(true));
        assert_eq!(f.text, "hello world");
        assert_eq!(f.qc.pos, 6);
    }

    #[test]
    fn esc_enters_normal_sub_mode_then_passes_through() {
        let mut f = Field::insert("abc");
        assert_eq!(f.key(Key::Esc), Outcome::Done(false));
        assert!(f.qc.is_normal());
        assert_eq!(f.qc.pos, 2);
        // A second Esc is the caller's (it closes the field).
        assert_eq!(f.key(Key::Esc), Outcome::Pass(Key::Esc));
    }

    #[test]
    fn esc_cancels_a_pending_command_before_passing() {
        let mut f = Field::normal("abc", 0);
        f.keys("d");
        assert!(f.qc.is_pending());
        assert_eq!(f.key(Key::Esc), Outcome::Done(false));
        assert!(!f.qc.is_pending());
        assert_eq!(f.key(Key::Esc), Outcome::Pass(Key::Esc));
    }

    #[test]
    fn word_motions_move_between_words() {
        let mut f = Field::normal("foo bar baz", 0);
        f.keys("w");
        assert_eq!(f.qc.pos, 4);
        f.keys("w");
        assert_eq!(f.qc.pos, 8);
        f.keys("b");
        assert_eq!(f.qc.pos, 4);
        f.keys("e");
        assert_eq!(f.qc.pos, 6);
        f.keys("ge");
        assert_eq!(f.qc.pos, 2);
        f.keys("2w");
        assert_eq!(f.qc.pos, 8);
        f.keys("0");
        assert_eq!(f.qc.pos, 0);
        f.keys("$");
        assert_eq!(f.qc.pos, 10);
    }

    #[test]
    fn big_word_motions_skip_punctuation() {
        let mut f = Field::normal("a.b c-d e", 0);
        f.keys("W");
        assert_eq!(f.qc.pos, 4);
        f.keys("E");
        assert_eq!(f.qc.pos, 6);
        f.keys("B");
        assert_eq!(f.qc.pos, 4);
        f.keys("w");
        assert_eq!(f.qc.pos, 5); // `-` is its own word
    }

    #[test]
    fn caret_and_bar_motions() {
        let mut f = Field::normal("   abc", 5);
        f.keys("^");
        assert_eq!(f.qc.pos, 3);
        f.keys("2|");
        assert_eq!(f.qc.pos, 1);
    }

    #[test]
    fn find_motions_and_repeat() {
        let mut f = Field::normal("a,b,c,d", 0);
        f.keys("f,");
        assert_eq!(f.qc.pos, 1);
        f.keys(";");
        assert_eq!(f.qc.pos, 3);
        f.keys(",");
        assert_eq!(f.qc.pos, 1);
        f.keys("2f,");
        assert_eq!(f.qc.pos, 5);
        f.keys("F,");
        assert_eq!(f.qc.pos, 3);
        f.keys("tc");
        assert_eq!(f.qc.pos, 3); // already just before `c`
        f.keys("0tc");
        assert_eq!(f.qc.pos, 3);
        f.keys("$Tb");
        assert_eq!(f.qc.pos, 3);
        f.keys("fz");
        assert_eq!(f.qc.pos, 3); // a failed find does not move
    }

    #[test]
    fn t_repeat_steps_past_the_adjacent_match() {
        let mut f = Field::normal("a,b,c", 0);
        f.keys("t,");
        assert_eq!(f.qc.pos, 0);
        f.keys(";");
        assert_eq!(f.qc.pos, 2);
    }

    #[test]
    fn cw_changes_to_the_end_of_the_word() {
        let mut f = Field::normal("foo bar baz", 4);
        f.keys("cwqux<Esc>");
        assert_eq!(f.text, "foo qux baz");
        assert!(f.qc.is_normal());
        assert_eq!(f.qc.pos, 6);
        assert_eq!(f.reg(None), "bar");
    }

    #[test]
    fn cw_on_a_single_char_word_and_with_a_count() {
        let mut f = Field::normal("a b c d", 0);
        f.keys("cwX<Esc>");
        assert_eq!(f.text, "X b c d");
        let mut f = Field::normal("one two three four", 0);
        f.keys("c2wZ<Esc>");
        assert_eq!(f.text, "Z three four");
    }

    #[test]
    fn dw_de_db_and_counts() {
        let mut f = Field::normal("foo bar baz", 0);
        f.keys("dw");
        assert_eq!(f.text, "bar baz");
        f.keys("de");
        assert_eq!(f.text, " baz");
        let mut f = Field::normal("one two three four", 0);
        f.keys("2dw");
        assert_eq!(f.text, "three four");
        f.keys("d2w");
        assert_eq!(f.text, "");
        let mut f = Field::normal("foo bar", 4);
        f.keys("db");
        assert_eq!(f.text, "bar");
        assert_eq!(f.qc.pos, 0);
    }

    #[test]
    fn dw_on_the_last_word_deletes_to_the_end() {
        let mut f = Field::normal("foo bar", 4);
        f.keys("dw");
        assert_eq!(f.text, "foo ");
        assert_eq!(f.qc.pos, 3);
    }

    #[test]
    fn d_with_find_motions() {
        let mut f = Field::normal("key=value;rest", 0);
        f.keys("df=");
        assert_eq!(f.text, "value;rest");
        f.keys("dt;");
        assert_eq!(f.text, ";rest");
        let mut f = Field::normal("abc=def", 6);
        f.keys("dF=");
        assert_eq!(f.text, "abcf");
        let mut f = Field::normal("abc=def", 6);
        f.keys("dT=");
        assert_eq!(f.text, "abc=f");
    }

    #[test]
    fn d_dollar_and_d0() {
        let mut f = Field::normal("hello world", 5);
        f.keys("d$");
        assert_eq!(f.text, "hello");
        f.keys("d0");
        assert_eq!(f.text, "o");
    }

    #[test]
    fn doubled_operators_act_on_the_whole_field() {
        let mut f = Field::normal("hello world", 3);
        f.keys("yy");
        assert_eq!(f.reg(None), "hello world\n");
        assert_eq!(f.text, "hello world");
        f.keys("dd");
        assert_eq!(f.text, "");
        let mut f = Field::normal("hello world", 3);
        f.keys("ccnew<Esc>");
        assert_eq!(f.text, "new");
        f.keys("gUU");
        assert_eq!(f.text, "NEW");
        f.keys("guu");
        assert_eq!(f.text, "new");
        f.keys("g~~");
        assert_eq!(f.text, "NEW");
        f.keys("gugu");
        assert_eq!(f.text, "new");
    }

    #[test]
    fn case_operators_with_motions() {
        let mut f = Field::normal("foo bar", 0);
        f.keys("gUiw");
        assert_eq!(f.text, "FOO bar");
        f.keys("wg~e");
        assert_eq!(f.text, "FOO BAR");
        f.keys("0gu$");
        assert_eq!(f.text, "foo bar");
        f.keys("3~");
        assert_eq!(f.text, "FOO bar");
        assert_eq!(f.qc.pos, 3);
    }

    #[test]
    fn word_text_objects() {
        let mut f = Field::normal("foo bar baz", 5);
        f.keys("diw");
        assert_eq!(f.text, "foo  baz");
        let mut f = Field::normal("foo bar baz", 5);
        f.keys("daw");
        assert_eq!(f.text, "foo baz");
        let mut f = Field::normal("foo bar", 5);
        f.keys("daw"); // no trailing blank: takes the leading one
        assert_eq!(f.text, "foo");
        let mut f = Field::normal("a.b c", 0);
        f.keys("diW");
        assert_eq!(f.text, " c");
        let mut f = Field::normal("foo bar baz", 4);
        f.keys("ciwX<Esc>");
        assert_eq!(f.text, "foo X baz");
    }

    #[test]
    fn quote_text_objects() {
        let mut f = Field::normal(r#"say "hello there" now"#, 7);
        f.keys(r#"di""#);
        assert_eq!(f.text, r#"say "" now"#);
        let mut f = Field::normal(r#"say "hello" now"#, 6);
        f.keys(r#"da""#);
        assert_eq!(f.text, "say now");
        // Before the first quote, the next pair is used.
        let mut f = Field::normal("x 'a b' y", 0);
        f.keys("ci'Z<Esc>");
        assert_eq!(f.text, "x 'Z' y");
        let mut f = Field::normal("run `cmd` ok", 6);
        f.keys("yi`");
        assert_eq!(f.reg(None), "cmd");
    }

    #[test]
    fn bracket_text_objects() {
        let mut f = Field::normal("fn(a, (b), c)", 4);
        f.keys("di(");
        assert_eq!(f.text, "fn()");
        let mut f = Field::normal("fn(a, (b), c)", 7);
        f.keys("dib");
        assert_eq!(f.text, "fn(a, (), c)");
        let mut f = Field::normal("fn(a, (b), c)", 7);
        f.keys("d2i(");
        assert_eq!(f.text, "fn()");
        let mut f = Field::normal("x[1] y", 2);
        f.keys("da[");
        assert_eq!(f.text, "x y");
        let mut f = Field::normal("{ a }", 2);
        f.keys("ciB z <Esc>");
        assert_eq!(f.text, "{ z }");
        let mut f = Field::normal("Vec<u8>", 5);
        f.keys("di<");
        assert_eq!(f.text, "Vec<>");
        // On the opening bracket itself.
        let mut f = Field::normal("(abc)", 0);
        f.keys("di)");
        assert_eq!(f.text, "()");
        // No enclosing pair: nothing happens.
        let mut f = Field::normal("abc", 1);
        f.keys("di(");
        assert_eq!(f.text, "abc");
        assert!(!f.qc.is_pending());
    }

    #[test]
    fn x_x_d_c_s_and_s_upper() {
        let mut f = Field::normal("abcdef", 1);
        f.keys("x");
        assert_eq!(f.text, "acdef");
        f.keys("2x");
        assert_eq!(f.text, "aef");
        f.keys("X");
        assert_eq!(f.text, "ef");
        f.keys("D");
        assert_eq!(f.text, "");
        let mut f = Field::normal("abcdef", 2);
        f.keys("Cxy<Esc>");
        assert_eq!(f.text, "abxy");
        let mut f = Field::normal("abcdef", 2);
        f.keys("2sZ<Esc>");
        assert_eq!(f.text, "abZef");
        f.keys("Snew<Esc>");
        assert_eq!(f.text, "new");
    }

    #[test]
    fn r_replaces_characters() {
        let mut f = Field::normal("abcd", 1);
        f.keys("rX");
        assert_eq!(f.text, "aXcd");
        f.keys("3rY");
        assert_eq!(f.text, "aYYY");
        assert_eq!(f.qc.pos, 3);
        f.keys("0").keys("9rZ"); // too many: nothing changes
        assert_eq!(f.text, "aYYY");
    }

    #[test]
    fn insert_entry_keys() {
        let mut f = Field::normal("  ac", 2);
        f.keys("ab<Esc>");
        assert_eq!(f.text, "  abc");
        f.keys("I>").key(Key::Esc);
        assert_eq!(f.text, "  >abc");
        f.keys("A!<Esc>");
        assert_eq!(f.text, "  >abc!");
        f.keys("gI#<Esc>");
        assert_eq!(f.text, "#  >abc!");
        f.keys("0ix<Esc>");
        assert_eq!(f.text, "x#  >abc!");
    }

    #[test]
    fn yank_and_put_through_registers() {
        let mut f = Field::normal("foo bar", 0);
        f.keys("yw");
        assert_eq!(f.reg(None), "foo ");
        assert_eq!(f.reg(Some('0')), "foo ");
        f.keys("$p");
        assert_eq!(f.text, "foo barfoo ");
        assert_eq!(f.qc.pos, 10);
        f.keys("0\"ayiw");
        assert_eq!(f.reg(Some('a')), "foo");
        f.keys("$\"aP");
        assert_eq!(f.text, "foo barfoofoo ");
        let mut f = Field::normal("ab", 0);
        f.regs.set(None, "x".into(), false);
        f.keys("3p");
        assert_eq!(f.text, "axxxb");
    }

    #[test]
    fn delete_goes_to_the_small_delete_register_and_put_restores_it() {
        let mut f = Field::normal("hello world", 0);
        f.keys("dw$p");
        assert_eq!(f.text, "worldhello ");
        assert_eq!(f.reg(Some('-')), "hello ");
    }

    #[test]
    fn put_into_an_empty_field() {
        let mut f = Field::normal("", 0);
        f.regs.set(None, "abc".into(), false);
        f.keys("p");
        assert_eq!(f.text, "abc");
        assert_eq!(f.qc.pos, 2);
    }

    #[test]
    fn put_of_a_linewise_register_stays_on_one_line() {
        let mut f = Field::normal("x", 0);
        f.regs.set(None, "line\n".into(), true);
        f.keys("p");
        assert_eq!(f.text, "xline");
    }

    #[test]
    fn insert_ctrl_r_inserts_a_register() {
        let mut f = Field::insert("ab");
        f.regs.set(Some('q'), "XY".into(), false);
        f.qc.pos = 1;
        f.key(Key::Ctrl('r'));
        f.key(Key::Char('q'));
        assert_eq!(f.text, "aXYb");
        assert_eq!(f.qc.pos, 3);
        assert!(f.qc.insert);
    }

    #[test]
    fn insert_runs_undo_as_one_step_and_redo_restores() {
        let mut f = Field::insert("");
        f.keys("hello<Esc>");
        f.keys("A world<Esc>");
        assert_eq!(f.text, "hello world");
        f.keys("u");
        assert_eq!(f.text, "hello");
        f.keys("u");
        assert_eq!(f.text, "");
        f.keys("<C-r>");
        assert_eq!(f.text, "hello");
        f.keys("<C-r>");
        assert_eq!(f.text, "hello world");
        f.keys("<C-r>");
        assert_eq!(f.text, "hello world");
    }

    #[test]
    fn change_and_its_typing_undo_together() {
        let mut f = Field::normal("foo bar", 0);
        f.keys("cwbaz<Esc>");
        assert_eq!(f.text, "baz bar");
        f.keys("u");
        assert_eq!(f.text, "foo bar");
    }

    #[test]
    fn a_new_change_clears_redo() {
        let mut f = Field::normal("abc", 0);
        f.keys("xu");
        f.keys("$x");
        f.keys("<C-r>");
        assert_eq!(f.text, "ab");
    }

    #[test]
    fn u_with_an_empty_undo_stack_is_a_no_op() {
        let mut f = Field::normal("abc", 0);
        assert_eq!(f.key(Key::Char('u')), Outcome::Done(false));
        assert_eq!(f.text, "abc");
    }

    #[test]
    fn dot_repeats_normal_changes() {
        let mut f = Field::normal("a b c d e", 0);
        f.keys("dw");
        f.keys(".");
        assert_eq!(f.text, "c d e");
        f.keys("2.");
        assert_eq!(f.text, "e");
        let mut f = Field::normal("abcdef", 0);
        f.keys("x..");
        assert_eq!(f.text, "def");
        let mut f = Field::normal("aaaa", 0);
        f.keys("rbl.");
        assert_eq!(f.text, "bbaa");
    }

    #[test]
    fn dot_repeats_a_change_with_its_typed_text() {
        let mut f = Field::normal("one two three", 0);
        f.keys("cwX<Esc>w.");
        assert_eq!(f.text, "X X three");
        f.keys("w.");
        assert_eq!(f.text, "X X X");
        assert!(f.qc.is_normal());
    }

    #[test]
    fn motions_and_undo_are_not_what_dot_repeats() {
        let mut f = Field::normal("abcdef", 0);
        f.keys("x");
        f.keys("wbu");
        assert_eq!(f.text, "abcdef");
        f.keys(".");
        assert_eq!(f.text, "bcdef");
    }

    #[test]
    fn visual_selection_and_operators() {
        let mut f = Field::normal("foo bar baz", 4);
        f.keys("v");
        assert_eq!(f.qc.selection(&f.text), Some((4, 5)));
        f.keys("e");
        assert_eq!(f.qc.selection(&f.text), Some((4, 7)));
        f.keys("d");
        assert_eq!(f.text, "foo  baz");
        assert!(f.qc.is_normal());
        let mut f = Field::normal("foo bar baz", 4);
        f.keys("veyP");
        assert_eq!(f.text, "foo barbar baz");
        let mut f = Field::normal("foo bar baz", 4);
        f.keys("vecqux<Esc>");
        assert_eq!(f.text, "foo qux baz");
        let mut f = Field::normal("foo bar", 0);
        f.keys("veU");
        assert_eq!(f.text, "FOO bar");
        f.keys("v$u");
        assert_eq!(f.text, "foo bar");
        f.keys("0v2l~");
        assert_eq!(f.text, "FOO bar");
    }

    #[test]
    fn visual_o_swaps_ends_and_text_objects_extend() {
        let mut f = Field::normal("foo bar baz", 5);
        f.keys("viw");
        assert_eq!(f.qc.selection(&f.text), Some((4, 7)));
        assert_eq!(f.qc.pos, 6);
        f.keys("o");
        assert_eq!(f.qc.pos, 4);
        f.keys("h");
        assert_eq!(f.qc.selection(&f.text), Some((3, 7)));
        let mut f = Field::normal("f(a, b)", 3);
        f.keys("va(");
        assert_eq!(f.qc.selection(&f.text), Some((1, 7)));
    }

    #[test]
    fn visual_line_and_switching_kinds() {
        let mut f = Field::normal("hello world", 3);
        f.keys("V");
        assert_eq!(f.qc.selection(&f.text), Some((0, 11)));
        assert_eq!(f.qc.label(), "V-LINE");
        f.keys("v");
        assert_eq!(f.qc.label(), "VISUAL");
        f.keys("V");
        f.keys("y");
        assert_eq!(f.reg(None), "hello world\n");
        f.keys("Vd");
        assert_eq!(f.text, "");
        let mut f = Field::normal("ab", 0);
        f.keys("v");
        f.keys("<Esc>");
        assert!(f.qc.is_normal());
        f.keys("v").keys("v");
        assert!(f.qc.is_normal());
    }

    #[test]
    fn visual_put_replaces_the_selection() {
        let mut f = Field::normal("foo bar", 4);
        f.regs.set(None, "XYZ".into(), false);
        f.keys("viwp");
        assert_eq!(f.text, "foo XYZ");
        assert_eq!(f.reg(None), "bar");
        let mut f = Field::normal("foo bar", 0);
        f.regs.set(None, "Q".into(), false);
        f.keys("viwP");
        assert_eq!(f.text, "Q bar");
        assert_eq!(f.reg(None), "Q");
    }

    #[test]
    fn visual_r_replaces_every_selected_char_and_i_a_insert() {
        let mut f = Field::normal("abcd", 1);
        f.keys("vlrx");
        assert_eq!(f.text, "axxd");
        let mut f = Field::normal("abcd", 1);
        f.keys("vlA!<Esc>");
        assert_eq!(f.text, "abc!d");
        let mut f = Field::normal("abcd", 2);
        f.keys("vhI[<Esc>");
        assert_eq!(f.text, "a[bcd");
    }

    #[test]
    fn list_keys_pass_through_and_gg_becomes_home() {
        let mut f = Field::normal("abc", 1);
        assert_eq!(f.key(Key::Char('j')), Outcome::Pass(Key::Char('j')));
        assert_eq!(f.key(Key::Char('k')), Outcome::Pass(Key::Char('k')));
        assert_eq!(f.key(Key::Char('G')), Outcome::Pass(Key::Char('G')));
        assert_eq!(f.key(Key::Char('g')), Outcome::Done(false));
        assert_eq!(f.key(Key::Char('g')), Outcome::Pass(Key::Home));
        assert_eq!(f.key(Key::Enter), Outcome::Pass(Key::Enter));
        assert_eq!(f.key(Key::Ctrl('d')), Outcome::Pass(Key::Ctrl('d')));
        assert_eq!(f.qc.pos, 1);
        // An operator makes `j` an invalid motion, not a list move.
        f.keys("d");
        assert_eq!(f.key(Key::Char('j')), Outcome::Done(false));
        assert_eq!(f.text, "abc");
    }

    #[test]
    fn insert_passes_enter_and_list_keys() {
        let mut f = Field::insert("abc");
        assert_eq!(f.key(Key::Enter), Outcome::Pass(Key::Enter));
        assert_eq!(f.key(Key::Down), Outcome::Pass(Key::Down));
        assert_eq!(f.key(Key::Tab), Outcome::Pass(Key::Tab));
    }

    #[test]
    fn unrecognized_normal_key_is_consumed_not_typed() {
        let mut f = Field::normal("abc", 0);
        assert_eq!(f.key(Key::Char('z')), Outcome::Done(false));
        assert_eq!(f.text, "abc");
    }

    #[test]
    fn ctrl_w_and_ctrl_u_in_insert() {
        let mut f = Field::insert("foo bar");
        assert_eq!(f.key(Key::Ctrl('w')), Outcome::Done(true));
        assert_eq!(f.text, "foo ");
        assert_eq!(f.key(Key::Ctrl('u')), Outcome::Done(true));
        assert_eq!(f.text, "");
    }

    #[test]
    fn paste_at_inserts_mid_string_and_advances_cursor() {
        let mut text = "foobaz".to_string();
        let mut qc = QueryCursor::at_end("foo");
        assert!(paste_at(&mut text, &mut qc, "bar"));
        assert_eq!(text, "foobarbaz");
        assert_eq!(qc.pos, 6);
    }

    #[test]
    fn sanitize_paste_strips_newlines_and_carriage_returns() {
        assert_eq!(sanitize_paste("foo\r\nbar\n"), "foobar");
    }

    #[test]
    fn empty_field_commands_do_not_panic() {
        let mut f = Field::normal("", 0);
        f.keys("xXDdwdiwdi(di\"vdVyrx~gUUuu<C-r>.pP$0wbe;,");
        assert_eq!(f.text, "");
    }

    #[test]
    fn unicode_text_uses_char_positions() {
        let mut f = Field::normal("héllo wörld", 0);
        f.keys("wdiw");
        assert_eq!(f.text, "héllo ");
        f.keys("0fl").keys("x");
        assert_eq!(f.text, "hélo ");
    }

    #[test]
    fn pending_state_is_reported() {
        let mut f = Field::normal("abc", 0);
        assert!(!f.qc.is_pending());
        for k in ["2", "\"", "g", "f", "r"] {
            f.keys(k);
            assert!(f.qc.is_pending(), "{k}");
            f.key(Key::Esc);
        }
    }
}
