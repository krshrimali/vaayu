use ropey::Rope;
use std::path::PathBuf;

#[derive(Clone)]
struct UndoState {
    rope: Rope,
    cursor: (usize, usize),
    /// Fold ranges at this point in history. Edits shift folds
    /// (`adjust_folds_for_edit`), so undo/redo must restore them too or a fold
    /// drifts off its region every time a line-count-changing edit is undone.
    folds: Vec<Fold>,
}

/// One row of the undo-history timeline: `(line_count, cursor, preview)` for a
/// single buffer state. See [`Buffer::undo_timeline`].
pub type UndoTimelineEntry = (usize, (usize, usize), String);

/// The line-ending convention of a file on disk. The in-memory rope always
/// holds `\n`-only text; the format is recorded on load and re-applied on
/// save so a DOS/old-Mac file round-trips without its endings being flipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FileFormat {
    #[default]
    Unix, // \n
    Dos, // \r\n
    Mac, // \r
}

impl FileFormat {
    pub fn name(self) -> &'static str {
        match self {
            FileFormat::Unix => "unix",
            FileFormat::Dos => "dos",
            FileFormat::Mac => "mac",
        }
    }
    pub fn parse(s: &str) -> Option<FileFormat> {
        match s {
            "unix" => Some(FileFormat::Unix),
            "dos" => Some(FileFormat::Dos),
            "mac" => Some(FileFormat::Mac),
            _ => None,
        }
    }
    fn eol(self) -> &'static str {
        match self {
            FileFormat::Unix => "\n",
            FileFormat::Dos => "\r\n",
            FileFormat::Mac => "\r",
        }
    }
}

/// Strips a leading UTF-8 BOM and detects the dominant line ending, returning
/// the `\n`-normalized text alongside the detected format and whether a BOM
/// was present. DOS wins if any `\r\n` occurs; a lone `\r` implies old-Mac.
fn normalize_content(raw: &str) -> (String, FileFormat, bool) {
    let (bom, s) = match raw.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let ff = if s.contains("\r\n") {
        FileFormat::Dos
    } else if s.contains('\r') {
        FileFormat::Mac
    } else {
        FileFormat::Unix
    };
    let content = match ff {
        FileFormat::Unix => s.to_string(),
        FileFormat::Dos => s.replace("\r\n", "\n"),
        FileFormat::Mac => s.replace('\r', "\n"),
    };
    (content, ff, bom)
}

/// Normalizes `\r\n` and lone `\r` to `\n` in text arriving from outside the
/// buffer (a paste, from the terminal or the system clipboard): the rope
/// always holds `\n`-only text (see `FileFormat` above), so foreign line
/// endings must be converted before insertion or they linger as stray `\r`
/// bytes that `line_len`/`line_text` quietly hide on screen but that still
/// round-trip into the saved file as mixed line endings.
pub fn normalize_pasted_eol(raw: &str) -> String {
    if !raw.contains('\r') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

/// The byte encoding of a file on disk. The rope always holds Rust `String`
/// (UTF-8 internally); this records how to decode on load and re-encode on
/// save so a latin1/UTF-16 file round-trips without corruption.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    Latin1,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Latin1 => "latin1",
            Encoding::Utf16Le => "utf-16le",
            Encoding::Utf16Be => "utf-16be",
        }
    }
}

/// Decodes file bytes to a `String`, detecting the encoding: a UTF-16 BOM
/// (`FF FE`/`FE FF`) → UTF-16; otherwise valid UTF-8 → UTF-8; otherwise
/// latin1 (every byte is a code point). The returned string keeps its original
/// line endings and any leading BOM char (both handled by `normalize_content`).
fn decode_bytes(bytes: &[u8]) -> (String, Encoding) {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return (String::from_utf16_lossy(&u16s), Encoding::Utf16Le);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        return (String::from_utf16_lossy(&u16s), Encoding::Utf16Be);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), Encoding::Utf8),
        Err(_) => (bytes.iter().map(|&b| b as char).collect(), Encoding::Latin1),
    }
}

/// Encodes UTF-8 `text` to bytes in `encoding` (inverse of `decode_bytes`).
/// A UTF-16 BOM is prepended; latin1 replaces non-representable chars with `?`.
fn encode_bytes(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Latin1 => text
            .chars()
            .map(|c| if (c as u32) <= 0xFF { c as u8 } else { b'?' })
            .collect(),
        Encoding::Utf16Le => {
            let mut out = vec![0xFF, 0xFE];
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        }
        Encoding::Utf16Be => {
            let mut out = vec![0xFE, 0xFF];
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_be_bytes());
            }
            out
        }
    }
}

#[derive(Clone)]
pub struct Buffer {
    pub id: u64,
    /// Set on a review comment composer: what saving it writes.
    pub note: Option<crate::notes::NoteRef>,
    disk_text: Option<String>,
    /// The file changed on disk while this buffer had unsaved edits (or
    /// autoread was off), so it wasn't reloaded: the status line shows
    /// `[changed on disk]` until a reload or save. Set by the watcher and
    /// on focus-gained.
    pub disk_changed: bool,
    dirty_cache: std::cell::Cell<Option<(u64, bool)>>,
    pub rope: Rope,
    pub path: Option<PathBuf>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub top_line: usize,
    pub top_wrap: usize,
    pub left_col: usize,
    /// Display-cell column for vertical motion; usize::MAX follows line ends.
    pub desired_col: usize,
    /// Bumped on every content-changing operation, *including* undo/redo --
    /// this is a content revision, not just an "edited since load" flag, so
    /// syntax/git/LSP staleness checks (which key off it) see undo/redo too.
    pub edit_seq: u64,
    /// A snapshot of the rope as of the last load/save. `is_modified()`
    /// compares *content*, not a revision number, against this -- Rope
    /// clones are O(1) (structural sharing), so this costs nothing extra,
    /// and it means undoing back to exactly the saved text is correctly
    /// clean again, not just "fewer edits than before."
    saved_snapshot: Rope,
    undo_stack: Vec<UndoState>,
    redo_stack: Vec<UndoState>,
    pending_undo: Option<UndoState>,
    /// Line-count changes `(edit_line, delta)` since the editor last drained
    /// them, so the editor can shift marks, the jumplist, and other windows'
    /// cached cursors that index this buffer by line (they live on `Editor`,
    /// out of reach of the buffer's edit primitives). Drained by
    /// `Editor::apply_pending_line_shifts`.
    pending_line_shifts: Vec<(usize, i64)>,
    /// Char-index edits `(start, removed, inserted)` since the editor last
    /// drained them -- recorded only while multiple cursors are active (see
    /// `crate::multicursor`), so the other cursors can be mapped through
    /// whatever one cursor's command changed. `None` (the common case)
    /// records nothing.
    edit_log: Option<Vec<(usize, usize, usize)>>,
    /// Resolved once when the buffer is opened (see `crate::indent`), not
    /// read from the global `Config` on every use -- a project can freely
    /// mix a tab-indented file with a space-indented one open at once.
    /// `Buffer::empty`/`from_path` set neutral placeholders; callers with
    /// a `Config` in scope refine them with `apply_indent`.
    pub tabstop: usize,
    pub shiftwidth: usize,
    pub expandtab: bool,
    pub indent_source: crate::indent::IndentSource,
    /// Line-ending convention detected on load, re-applied on save.
    pub fileformat: FileFormat,
    /// Whether the file began with a UTF-8 BOM (preserved on save).
    pub bom: bool,
    /// Byte encoding detected on load, re-applied on save.
    pub encoding: Encoding,
    /// Manual folds over inclusive line ranges. A closed fold hides its inner
    /// lines (all but its first) in the display. Not yet adjusted on edits --
    /// ranges are clamped to the buffer at use time (see `render`/motions).
    pub folds: Vec<Fold>,
    /// Per-file `.editorconfig` overrides (resolved on load), each falling back
    /// to the global config when `None`.
    pub ec_trim_trailing: Option<bool>,
    pub ec_final_newline: Option<bool>,
    pub ec_max_line_length: Option<usize>,
    /// A transient view (`:Log`, task and tour drafts) shown in place of
    /// the buffer it was opened over. `:q` on it in the last window closes
    /// just the view and returns there, instead of quitting the editor.
    pub view: bool,
    /// Change list (`g;`/`g,`): where each committed edit happened, oldest
    /// first, capped at 100.
    pub changelist: Vec<(usize, usize)>,
    /// Position in `changelist` while stepping with `g;`/`g,`.
    pub change_idx: Option<usize>,
    /// `U`: the last changed line and its text before the changes to it.
    pub uline: Option<(usize, String)>,
    /// Vim's `nomodifiable`: the edit primitives refuse to change the text
    /// and set `refused_edit`, which the editor reports as E21. Set on a
    /// list opened as a buffer (`crate::listbuf`).
    pub readonly: bool,
    /// An edit was refused since the editor last looked (`take_refused_edit`).
    refused_edit: std::cell::Cell<bool>,
    /// The name of a pathless buffer (`[Git log]`), instead of `[No Name]`.
    pub title: Option<String>,
}

/// A manual fold over an inclusive line range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub start: usize,
    pub end: usize,
    pub closed: bool,
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Buffer {
    pub(crate) fn replace_scratch_text(&mut self, text: &str) {
        self.rope = Rope::from_str(text);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.pending_undo = None;
        self.pending_line_shifts.clear();
        self.edit_seq = self.edit_seq.wrapping_add(1);
        self.cursor_line = 0;
        self.cursor_col = 0;
        self.top_line = 0;
        self.top_wrap = 0;
        self.left_col = 0;
        self.mark_saved();
    }

    pub fn resource_baseline(&mut self, text: String) {
        self.saved_snapshot = Rope::from_str(&text);
        self.disk_text = Some(text);
        self.dirty_cache.set(None);
    }

    pub fn empty() -> Buffer {
        let rope = Rope::from_str("\n");
        Buffer {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            note: None,
            disk_text: None,
            disk_changed: false,
            dirty_cache: std::cell::Cell::new(None),
            saved_snapshot: rope.clone(),
            rope,
            path: None,
            cursor_line: 0,
            cursor_col: 0,
            top_line: 0,
            top_wrap: 0,
            left_col: 0,
            desired_col: 0,
            edit_seq: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            pending_undo: None,
            pending_line_shifts: Vec::new(),
            edit_log: None,
            tabstop: 4,
            shiftwidth: 4,
            expandtab: true,
            indent_source: crate::indent::IndentSource::Default,
            fileformat: FileFormat::default(),
            bom: false,
            encoding: Encoding::default(),
            folds: Vec::new(),
            ec_trim_trailing: None,
            ec_final_newline: None,
            ec_max_line_length: None,
            view: false,
            changelist: Vec::new(),
            change_idx: None,
            uline: None,
            readonly: false,
            refused_edit: std::cell::Cell::new(false),
            title: None,
        }
    }

    pub fn from_path(path: PathBuf) -> anyhow::Result<Buffer> {
        let path = crate::files::identity(&path);
        let exists = path.exists();
        let (raw, encoding) = if exists {
            decode_bytes(&std::fs::read(&path)?)
        } else {
            // A new file is one empty line, as in Vim (and `:enew`), so
            // text typed into it is saved with a final newline.
            ("\n".to_string(), Encoding::default())
        };
        let (content, fileformat, bom) = normalize_content(&raw);
        // `disk_text` mirrors the in-memory (\n-normalized) content, so the
        // external-change checks compare like-for-like against a re-read that
        // is normalized the same way (see `changed_on_disk`/`save`).
        let disk_text = if exists { Some(content.clone()) } else { None };
        let rope = Rope::from_str(&content);
        Ok(Buffer {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            note: None,
            disk_text,
            disk_changed: false,
            dirty_cache: std::cell::Cell::new(None),
            saved_snapshot: rope.clone(),
            rope,
            path: Some(path),
            cursor_line: 0,
            cursor_col: 0,
            top_line: 0,
            top_wrap: 0,
            left_col: 0,
            desired_col: 0,
            edit_seq: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            pending_undo: None,
            pending_line_shifts: Vec::new(),
            edit_log: None,
            tabstop: 4,
            shiftwidth: 4,
            expandtab: true,
            indent_source: crate::indent::IndentSource::Default,
            fileformat,
            bom,
            encoding,
            folds: Vec::new(),
            ec_trim_trailing: None,
            ec_final_newline: None,
            ec_max_line_length: None,
            view: false,
            changelist: Vec::new(),
            change_idx: None,
            uline: None,
            readonly: false,
            refused_edit: std::cell::Cell::new(false),
            title: None,
        })
    }

    /// The rope's `\n`-only text re-encoded with this buffer's line ending and
    /// BOM — i.e. the exact bytes written to disk on save.
    pub fn encoded(&self) -> String {
        let lf = self.rope.to_string();
        let body = match self.fileformat {
            FileFormat::Unix => lf,
            FileFormat::Dos | FileFormat::Mac => lf.replace('\n', self.fileformat.eol()),
        };
        if self.bom {
            format!("\u{feff}{body}")
        } else {
            body
        }
    }

    /// The exact bytes written to disk on save: `encoded()` re-encoded in the
    /// buffer's byte encoding.
    pub fn encoded_bytes(&self) -> Vec<u8> {
        encode_bytes(&self.encoded(), self.encoding)
    }

    /// Refines the placeholder indent settings set by `empty`/`from_path`
    /// using `crate::indent::resolve` (modeline, then .editorconfig, then
    /// detected, then the given config's default). Callers that have a
    /// `Config` in scope should call this right after construction; it is
    /// a separate step (not baked into the constructors) so `Buffer`
    /// doesn't need to depend on `Config` at every call site that just
    /// wants an empty or loaded buffer (tests, notes, recovery drafts, ...).
    pub fn apply_indent(&mut self, cfg: &crate::config::Config) {
        let text = self.rope.to_string();
        let settings = crate::indent::resolve(self.path.as_deref(), &text, cfg);
        self.tabstop = settings.tabstop;
        self.shiftwidth = settings.shiftwidth;
        self.expandtab = settings.expandtab;
        self.indent_source = settings.source;
        // `.editorconfig` `end_of_line` overrides the ending detected from the
        // file's own content, so saving normalizes to the configured style.
        if let Some(eol) = self
            .path
            .as_deref()
            .and_then(crate::indent::editorconfig_eol)
        {
            self.fileformat = eol;
        }
        if let Some(path) = self.path.as_deref() {
            let extras = crate::indent::editorconfig_extras(path);
            self.ec_trim_trailing = extras.trim_trailing;
            self.ec_final_newline = extras.final_newline;
            self.ec_max_line_length = extras.max_line_length;
            // `.editorconfig` charset overrides the detected byte encoding so
            // the file is re-encoded to the configured charset on save.
            if let Some(enc) = extras.charset {
                self.encoding = enc;
            }
        }
    }

    /// Whether this buffer's file has changed on disk since we last read/wrote
    /// it (for autoread-on-focus). False for a nameless or unreadable file.
    pub fn changed_on_disk(&self) -> bool {
        let Some(path) = &self.path else {
            return false;
        };
        match std::fs::read(path) {
            // Compare the decoded, \n-normalized disk content against our
            // baseline, so a pure line-ending/encoding difference isn't a
            // false change.
            Ok(disk) => {
                let (raw, _) = decode_bytes(&disk);
                self.disk_text.as_deref() != Some(normalize_content(&raw).0.as_str())
            }
            Err(_) => false,
        }
    }

    pub fn is_modified(&self) -> bool {
        if let Some((seq, dirty)) = self.dirty_cache.get() {
            if seq == self.edit_seq {
                return dirty;
            }
        }
        let dirty = self.rope != self.saved_snapshot;
        self.dirty_cache.set(Some((self.edit_seq, dirty)));
        dirty
    }

    pub fn save(&mut self) -> anyhow::Result<()> {
        let path = self
            .path
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no file name"))?;
        anyhow::ensure!(
            !std::fs::metadata(&path).is_ok_and(|m| m.permissions().readonly()),
            "file is read-only; use :w! to overwrite"
        );
        let actual = match std::fs::read(&path) {
            Ok(bytes) => Some(normalize_content(&decode_bytes(&bytes).0).0),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        anyhow::ensure!(
            actual == self.disk_text,
            "file changed on disk; reload or use :w! to overwrite"
        );
        self.save_force()?;
        Ok(())
    }

    /// Only commits the new path once the write actually succeeds -- a
    /// failed save-as (bad directory, permissions) used to leave the
    /// buffer pointing at a path it never wrote, so a later plain `:w`
    /// would silently target the wrong file.
    pub fn save_as(&mut self, path: PathBuf) -> anyhow::Result<()> {
        let path = crate::files::identity(&path);
        if self.path.as_ref() == Some(&path) {
            return self.save();
        }
        anyhow::ensure!(!path.exists(), "target already exists");
        crate::files::atomic_write(&path, &self.encoded_bytes(), false)?;
        self.path = Some(path);
        self.mark_saved();
        Ok(())
    }

    pub fn mark_saved(&mut self) {
        self.saved_snapshot = self.rope.clone();
        self.disk_text = Some(self.rope.to_string());
        self.disk_changed = false;
        self.dirty_cache.set(None);
    }
    pub fn save_force(&mut self) -> anyhow::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no file name"))?;
        crate::files::atomic_write(path, &self.encoded_bytes(), false)?;
        self.mark_saved();
        Ok(())
    }

    /// Re-reads this buffer's content from disk, discarding any in-memory
    /// changes and clearing undo/redo history -- matching real Vim's
    /// `:e!` (a reload isn't itself undoable, unlike a normal edit; there
    /// would be nothing coherent for `u` to reconstruct once the
    /// in-memory rope this undo stack was built against is gone). Used by
    /// `:e!`/`:edit!` directly, and by git hunk reset (discarding a hunk
    /// back to HEAD's content after `git apply --reverse` has already
    /// rewritten the file on disk out from under this buffer).
    pub fn reload(&mut self) -> anyhow::Result<()> {
        let path = self
            .path
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no file name"))?;
        let (raw, encoding) = decode_bytes(&std::fs::read(&path)?);
        let (content, fileformat, bom) = normalize_content(&raw);
        self.fileformat = fileformat;
        self.bom = bom;
        self.encoding = encoding;
        self.rope = Rope::from_str(&content);
        self.saved_snapshot = self.rope.clone();
        self.disk_text = Some(content);
        self.disk_changed = false;
        self.dirty_cache.set(None);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.pending_undo = None;
        // Folds index the old line numbers; a reload replaces the whole buffer,
        // so stale folds would point at unrelated lines.
        self.folds.clear();
        self.edit_seq += 1;
        // `line_count`, not `len_lines`: the empty line after a final
        // newline is not a line the cursor (or the window's top) may sit on,
        // or a file that shrank on disk reloads into a blank window.
        let max_line = self.line_count().saturating_sub(1);
        self.cursor_line = self.cursor_line.min(max_line);
        self.cursor_col = self.cursor_col.min(self.line_len(self.cursor_line));
        self.desired_col = crate::grapheme::cursor_cell(
            &self.line_text(self.cursor_line),
            self.cursor_col,
            self.tabstop,
        );
        self.top_line = self.top_line.min(max_line);
        self.top_wrap = 0;
        Ok(())
    }

    pub fn name(&self) -> String {
        match &self.path {
            Some(p) => p.display().to_string(),
            None => self
                .note
                .as_ref()
                .map(|n| format!("[{}]", n.label))
                .or_else(|| self.title.as_ref().map(|t| format!("[{t}]")))
                .unwrap_or_else(|| "[No Name]".into()),
        }
    }

    /// The saved comment this buffer edits, if any.
    pub fn note_id(&self) -> Option<u64> {
        self.note.as_ref().and_then(|n| match n.kind {
            crate::notes::NoteKind::Comment(id) => Some(id),
            _ => None,
        })
    }

    pub fn line_count(&self) -> usize {
        // ropey counts a trailing empty line after the final '\n' as a line;
        // treat a fully-empty trailing line as not existing for cursor purposes.
        let lc = self.rope.len_lines();
        if lc > 1 && self.rope.line(lc - 1).len_chars() == 0 {
            lc - 1
        } else {
            lc.max(1)
        }
    }

    /// Length of a line in chars, excluding the trailing newline.
    pub fn line_len(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let l = self.rope.line(line);
        let mut n = l.len_chars();
        if n > 0 && l.char(n - 1) == '\n' {
            n -= 1;
            if n > 0 && l.char(n - 1) == '\r' {
                n -= 1;
            }
        }
        n
    }

    pub fn line_text(&self, line: usize) -> String {
        if line >= self.rope.len_lines() {
            return String::new();
        }
        let l = self.rope.line(line);
        let mut s = l.to_string();
        if s.ends_with('\n') {
            s.pop();
            if s.ends_with('\r') {
                s.pop();
            }
        }
        s
    }

    /// The closed fold that hides `line` -- i.e. `line` sits past the fold's
    /// first (still-visible) row. Ranges are clamped to the current buffer.
    pub fn hidden_by_fold(&self, line: usize) -> Option<Fold> {
        let last = self.line_count().saturating_sub(1);
        self.folds
            .iter()
            .copied()
            .find(|f| f.closed && f.start <= last && line > f.start && line <= f.end.min(last))
    }

    /// True when `line` is hidden inside a closed fold (all rows but the first).
    pub fn line_hidden(&self, line: usize) -> bool {
        self.hidden_by_fold(line).is_some()
    }

    /// A closed fold whose first line is exactly `line`, if any.
    pub fn closed_fold_starting_at(&self, line: usize) -> Option<Fold> {
        self.folds
            .iter()
            .copied()
            .find(|f| f.closed && f.start == line)
    }

    /// Step one visible line down, jumping over a closed fold that starts at
    /// `line` and never landing inside one.
    pub fn visible_line_below(&self, line: usize) -> usize {
        let last = self.line_count().saturating_sub(1);
        let mut next = match self.closed_fold_starting_at(line) {
            Some(f) => f.end.min(last).saturating_add(1),
            None => line + 1,
        };
        if let Some(f) = self.hidden_by_fold(next) {
            next = f.start;
        }
        next.min(last)
    }

    /// Step one visible line up, landing on a fold's start rather than inside.
    pub fn visible_line_above(&self, line: usize) -> usize {
        let prev = line.saturating_sub(1);
        match self.hidden_by_fold(prev) {
            Some(f) => f.start,
            None => prev,
        }
    }

    /// A cheap hash of the closed folds, for the layout cache key so toggling a
    /// fold invalidates cached viewports.
    pub fn folds_stamp(&self) -> u64 {
        let mut h: u64 = 0;
        for f in self.folds.iter().filter(|f| f.closed) {
            h = h.wrapping_mul(1_000_003).wrapping_add(f.start as u64 + 1);
            h = h.wrapping_mul(1_000_003).wrapping_add(f.end as u64 + 1);
        }
        h
    }

    pub fn char_idx(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        let base = self.rope.line_to_char(line);
        let len = self.line_len(line);
        base + col.min(len)
    }

    /// Byte range of a line's content, excluding the trailing newline --
    /// matches `line_len`'s char-based exclusion, for tree-sitter spans
    /// (which are byte-indexed) to line up with rendering (char-indexed).
    pub fn line_byte_range(&self, line: usize) -> (usize, usize) {
        if line >= self.rope.len_lines() {
            let n = self.rope.len_bytes();
            return (n, n);
        }
        let start = self.rope.line_to_byte(line);
        let end_char = self.rope.line_to_char(line) + self.line_len(line);
        let end = self.rope.char_to_byte(end_char);
        (start, end)
    }

    pub fn pos_from_char_idx(&self, idx: usize) -> (usize, usize) {
        let idx = idx.min(self.rope.len_chars());
        let line = self.rope.char_to_line(idx);
        let col = idx - self.rope.line_to_char(line);
        (line, col)
    }

    /// Clamp column for normal-mode display (cursor may not sit past the last char).
    pub fn clamp_col_normal(&self, line: usize, col: usize) -> usize {
        let len = self.line_len(line);
        if len == 0 {
            0
        } else {
            crate::grapheme::floor(&self.line_text(line), col.min(len - 1))
        }
    }

    pub fn clamp_col_insert(&self, line: usize, col: usize) -> usize {
        col.min(self.line_len(line))
    }

    pub fn first_non_blank(&self, line: usize) -> usize {
        let text = self.line_text(line);
        text.chars().position(|c| !c.is_whitespace()).unwrap_or(0)
    }

    // ---------------- editing (with undo tracking) ----------------

    pub fn begin_edit(&mut self) {
        if self.pending_undo.is_none() {
            // `U` restores the most recently changed line; a change on a
            // different line starts a new snapshot.
            let line = self.cursor_line;
            if self.uline.as_ref().is_none_or(|(l, _)| *l != line) && line < self.line_count() {
                self.uline = Some((line, self.line_text(line)));
            }
            self.pending_undo = Some(UndoState {
                rope: self.rope.clone(),
                cursor: (self.cursor_line, self.cursor_col),
                folds: self.folds.clone(),
            });
        }
    }

    /// Use the command's change position rather than its eventual cursor for
    /// both directions through history. Backward operators can start before
    /// the live cursor; insert commands can start just past it.
    pub fn begin_edit_at(&mut self, cursor: (usize, usize)) {
        self.begin_edit();
        if let Some(state) = &mut self.pending_undo {
            state.cursor = cursor;
        }
    }

    /// Commits the edit started by `begin_edit`, unless the content is
    /// actually unchanged (e.g. `i<Esc>` with nothing typed, or a `:s` that
    /// matched but produced identical text) -- a no-op edit must not dirty
    /// the buffer, push a no-op undo entry, or discard redo history.
    pub fn commit_edit(&mut self) {
        if let Some(state) = self.pending_undo.take() {
            if state.rope == self.rope {
                return;
            }
            let at = state.cursor;
            self.undo_stack.push(state);
            self.redo_stack.clear();
            // Record the change position; consecutive changes on one line
            // keep a single entry, like Vim's change list.
            match self.changelist.last_mut() {
                Some(last) if last.0 == at.0 => *last = at,
                _ => self.changelist.push(at),
            }
            if self.changelist.len() > 100 {
                self.changelist.remove(0);
            }
            self.change_idx = None;
            // Every mutation method has already advanced edit_seq. Committing
            // only closes the undo transaction; bumping again here would
            // advertise a content change that never happened and make syntax
            // and LSP clients repeat their work when Insert mode ends.
        }
    }

    pub fn undo(&mut self) -> bool {
        if let Some(state) = self.undo_stack.pop() {
            let current = UndoState {
                rope: self.rope.clone(),
                cursor: state.cursor,
                folds: self.folds.clone(),
            };
            self.redo_stack.push(current);
            self.rope = state.rope;
            self.folds = state.folds;
            self.cursor_line = state.cursor.0.min(self.line_count().saturating_sub(1));
            self.cursor_col = self.clamp_col_normal(self.cursor_line, state.cursor.1);
            self.desired_col = crate::grapheme::cursor_cell(
                &self.line_text(self.cursor_line),
                self.cursor_col,
                self.tabstop,
            );
            self.edit_seq += 1;
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(state) = self.redo_stack.pop() {
            let current = UndoState {
                rope: self.rope.clone(),
                cursor: state.cursor,
                folds: self.folds.clone(),
            };
            self.undo_stack.push(current);
            self.rope = state.rope;
            self.folds = state.folds;
            self.cursor_line = state.cursor.0.min(self.line_count().saturating_sub(1));
            self.cursor_col = self.clamp_col_normal(self.cursor_line, state.cursor.1);
            self.desired_col = crate::grapheme::cursor_cell(
                &self.line_text(self.cursor_line),
                self.cursor_col,
                self.tabstop,
            );
            self.edit_seq += 1;
            true
        } else {
            false
        }
    }

    /// Number of committed undo steps, for `squash_undo`.
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Folds every undo step committed since the stack held `len` entries
    /// into one (the oldest, i.e. the state before all of them), so a
    /// command replayed at several cursors undoes as a single step.
    pub fn squash_undo(&mut self, len: usize) {
        self.undo_stack.truncate(self.undo_stack.len().min(len + 1));
    }

    /// Exports the undo stack (oldest first) as plain text snapshots, for
    /// `crate::undofile`. Full-text, not diffs -- Rope clones are already
    /// structural-sharing, so this only materializes strings at the point
    /// they actually leave the process to be serialized.
    pub fn undo_snapshots(&self) -> Vec<(String, (usize, usize))> {
        self.undo_stack
            .iter()
            .map(|s| (s.rope.to_string(), s.cursor))
            .collect()
    }

    /// The linear undo timeline for the undo-history viewer: one
    /// `(line_count, cursor, preview)` per state, oldest first, plus the index
    /// of the *current* state. States after `current` are redo targets (moving
    /// to one is a `:later`); states before it are `:earlier`. This is Vim's
    /// default linear history, not a branching undo *tree* (a follow-up).
    pub fn undo_timeline(&self) -> (Vec<UndoTimelineEntry>, usize) {
        let entry = |rope: &Rope, cursor: (usize, usize)| {
            // First non-blank line, trimmed and length-capped, as a label.
            let preview = rope
                .lines()
                .find_map(|l| {
                    let s = l.to_string();
                    let t = s.trim();
                    (!t.is_empty()).then(|| t.chars().take(40).collect::<String>())
                })
                .unwrap_or_default();
            (rope.len_lines(), cursor, preview)
        };
        let mut states: Vec<_> = self
            .undo_stack
            .iter()
            .map(|s| entry(&s.rope, s.cursor))
            .collect();
        let current = states.len();
        states.push(entry(&self.rope, (self.cursor_line, self.cursor_col)));
        // `redo_stack` is ordered so its last element is the closest redo;
        // reversing yields oldest-to-newest so the timeline reads in order.
        for s in self.redo_stack.iter().rev() {
            states.push(entry(&s.rope, s.cursor));
        }
        (states, current)
    }

    /// Replaces the undo stack with the given snapshots (oldest first) and
    /// clears redo -- used only right after loading a file, before any
    /// real edit has happened.
    pub fn restore_undo_snapshots(&mut self, snapshots: Vec<(String, (usize, usize))>) {
        self.undo_stack = snapshots
            .into_iter()
            .map(|(text, cursor)| UndoState {
                rope: Rope::from_str(&text),
                cursor,
                // Undofile snapshots are text-only history from a prior session;
                // folds are session-local and not persisted there.
                folds: Vec::new(),
            })
            .collect();
        self.redo_stack.clear();
    }

    // These bump `edit_seq` on every call, independent of begin_edit/
    // commit_edit's undo-transaction batching -- Insert mode intentionally
    // batches a whole typing session into one undo step, but syntax/git/LSP
    // staleness checks key off edit_seq and need to see *every* keystroke
    // live, not just the state once the user leaves Insert. Without this,
    // a mid-typing render can pair fresh line text with a stale parse tree
    // (byte offsets computed against the old text), which can slice a new
    // multibyte character at a non-boundary and panic.

    /// Shift/grow fold line ranges through an edit that changed the line count
    /// by `delta` at `edit_line`, so manual/auto folds keep covering the same
    /// logical region after inserts and deletes. Only mutates `self.folds`
    /// (never the rope) and is a no-op with no folds, so the hot edit path is
    /// untouched. Approximate for edits straddling a fold boundary; folds that
    /// collapse to <2 lines are dropped.
    fn adjust_folds_for_edit(&mut self, edit_line: usize, delta: i64) {
        if self.folds.is_empty() || delta == 0 {
            return;
        }
        let last = self.line_count().saturating_sub(1);
        let shift = |v: usize| -> usize { (v as i64 + delta).max(0) as usize };
        let mut kept = Vec::with_capacity(self.folds.len());
        for mut f in std::mem::take(&mut self.folds) {
            if f.start > edit_line {
                f.start = shift(f.start).min(last);
            }
            if f.end >= edit_line {
                f.end = shift(f.end).min(last);
            } else {
                f.end = f.end.min(last);
            }
            if f.end > f.start {
                kept.push(f);
            }
        }
        self.folds = kept;
    }

    /// Record a line-count change so the editor can shift marks/jumps/other
    /// windows (via `take_line_shifts`), and shift folds (a no-op with none).
    fn record_line_shift(&mut self, edit_line: usize, delta: i64) {
        if delta == 0 {
            return;
        }
        self.pending_line_shifts.push((edit_line, delta));
        self.adjust_folds_for_edit(edit_line, delta);
    }

    /// Drains the line-count changes accumulated since the last call, for the
    /// editor to apply to positions it owns (marks, jumplist, window cursors).
    pub fn take_line_shifts(&mut self) -> Vec<(usize, i64)> {
        std::mem::take(&mut self.pending_line_shifts)
    }

    /// Starts (or, with `false`, stops) recording `edit_log`.
    pub fn set_edit_log(&mut self, on: bool) {
        if on != self.edit_log.is_some() {
            self.edit_log = on.then(Vec::new);
        }
    }

    /// Drains the edits recorded since the last call (empty when not
    /// recording).
    pub fn take_edit_log(&mut self) -> Vec<(usize, usize, usize)> {
        self.edit_log
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    fn log_edit(&mut self, start: usize, removed: usize, inserted: usize) {
        if let Some(log) = &mut self.edit_log {
            log.push((start, removed, inserted));
        }
    }

    /// True (and remembered for `take_refused_edit`) when the buffer is
    /// read-only, so an edit primitive must leave the text alone.
    fn refuse_edit(&self) -> bool {
        if self.readonly {
            self.refused_edit.set(true);
        }
        self.readonly
    }

    /// Whether an edit was refused since the last call (then clears it).
    pub fn take_refused_edit(&self) -> bool {
        self.refused_edit.replace(false)
    }

    pub fn insert_char(&mut self, line: usize, col: usize, ch: char) {
        if self.refuse_edit() {
            return;
        }
        let idx = self.char_idx(line, col);
        let edit_line = (ch == '\n').then(|| self.rope.char_to_line(idx));
        self.rope.insert_char(idx, ch);
        self.edit_seq += 1;
        self.log_edit(idx, 0, 1);
        if let Some(l) = edit_line {
            self.record_line_shift(l, 1);
        }
    }

    pub fn insert_str(&mut self, line: usize, col: usize, s: &str) {
        if self.refuse_edit() {
            return;
        }
        let idx = self.char_idx(line, col);
        let nl = s.matches('\n').count();
        let edit_line = (nl > 0).then(|| self.rope.char_to_line(idx));
        self.rope.insert(idx, s);
        self.edit_seq += 1;
        self.log_edit(idx, 0, s.chars().count());
        if let Some(l) = edit_line {
            self.record_line_shift(l, nl as i64);
        }
    }

    /// Char-index-addressed variant of `insert_char`, for call sites that
    /// already have a rope char index rather than (line, col).
    pub fn insert_char_at(&mut self, idx: usize, ch: char) {
        if self.refuse_edit() {
            return;
        }
        let edit_line = (ch == '\n').then(|| self.rope.char_to_line(idx));
        self.rope.insert_char(idx, ch);
        self.edit_seq += 1;
        self.log_edit(idx, 0, 1);
        if let Some(l) = edit_line {
            self.record_line_shift(l, 1);
        }
    }

    /// Char-index-addressed variant of `insert_str`.
    pub fn insert_str_at(&mut self, idx: usize, s: &str) {
        if self.refuse_edit() {
            return;
        }
        let nl = s.matches('\n').count();
        let edit_line = (nl > 0).then(|| self.rope.char_to_line(idx));
        self.rope.insert(idx, s);
        self.edit_seq += 1;
        self.log_edit(idx, 0, s.chars().count());
        if let Some(l) = edit_line {
            self.record_line_shift(l, nl as i64);
        }
    }

    pub fn delete_char_range(&mut self, start: usize, end: usize) -> String {
        if self.refuse_edit() {
            return String::new();
        }
        if end <= start {
            return String::new();
        }
        let end = end.min(self.rope.len_chars());
        if start >= end {
            return String::new();
        }
        let text = self.rope.slice(start..end).to_string();
        let nl = text.matches('\n').count();
        let edit_line = (nl > 0).then(|| self.rope.char_to_line(start));
        self.rope.remove(start..end);
        self.edit_seq += 1;
        self.log_edit(start, end - start, 0);
        if let Some(l) = edit_line {
            self.record_line_shift(l, -(nl as i64));
        }
        text
    }

    pub fn text_range(&self, start: usize, end: usize) -> String {
        let end = end.min(self.rope.len_chars());
        if end <= start {
            return String::new();
        }
        self.rope.slice(start..end).to_string()
    }
}
