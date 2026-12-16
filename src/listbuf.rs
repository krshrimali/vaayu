//! Results lists (`:gitlog`, `:gitfilehistory`, a commit's diff, grep
//! results, `:gitstatus`, ...) opened as read-only buffers in a split, so
//! Vim's own motions, `/` search, Visual mode and yanks work on them.
//!
//! In the full-screen list, `Ctrl-W v` opens it in a vertical split and
//! `Ctrl-W s` in a horizontal one. The buffer has one line per entry and
//! keeps the list behind it (`Editor::list_views`, keyed by buffer id), so
//! Enter on a line does what Enter did in the list: a location opens in
//! the neighbouring window, a commit opens its diff there (as another such
//! buffer). Diffs are colored by line (`+`, `-`, `@@`, headers); other
//! lists color a location's `path:line:col` and a commit's hash.
//!
//! The buffer is read-only (`Buffer::readonly`): edits are refused with
//! Vim's E21. `q` closes its window, like the list it came from.
use crate::buffer::Buffer;
use crate::editor::Editor;
use crate::mode::Mode;
use crate::results::Results;
use crossterm::style::Color;

/// What a stretch of a list buffer's line is, for its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Added,
    Removed,
    Hunk,
    FileHeader,
    Meta,
    Commit,
    Location,
    Muted,
}

impl Role {
    pub fn color(self, theme: &crate::theme::Theme) -> Color {
        match self {
            Role::Added => theme.git_add,
            Role::Removed => theme.git_delete,
            Role::Hunk => theme.info,
            Role::FileHeader => theme.keyword,
            Role::Meta | Role::Muted => theme.muted,
            Role::Commit => theme.warning,
            Role::Location => theme.accent,
        }
    }
}

/// A list shown as a buffer: the list itself, for Enter, and each line's
/// colored spans `(start_col, end_col, role)` in chars.
pub struct ListView {
    pub results: Results,
    pub spans: Vec<Vec<(usize, usize, Role)>>,
}

impl ListView {
    /// The color for char column `col` of `line`, if the list colors it.
    pub fn color_at(&self, line: usize, col: usize) -> Option<Role> {
        self.spans
            .get(line)?
            .iter()
            .find(|(a, z, _)| col >= *a && col < *z)
            .map(|(_, _, r)| *r)
    }
}

/// Where `open_list_buffer` shows the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A new split of the current window.
    Split { vertical: bool },
    /// Window `index`, replacing what it shows, while it still shows
    /// `buffer`. Windows can close or change while a git task runs, so a
    /// window that no longer matches gets a new split instead.
    Window { index: usize, buffer: u64 },
}

/// Whether `lines` read as a diff (`git show`, `git diff`, a stash).
pub fn is_diff(lines: &[String]) -> bool {
    lines.iter().any(|l| {
        l.starts_with("diff --git ") || l.starts_with("diff --cc ") || l.starts_with("@@ ")
    })
}

/// One role per line of a diff. A line's meaning depends on what came
/// before it (`--- a` is a header before a hunk and a removed line inside
/// one), so this walks the lines in order.
pub fn diff_roles(lines: &[String]) -> Vec<Option<Role>> {
    let mut in_hunk = false;
    lines
        .iter()
        .map(|l| {
            if in_hunk {
                match l.chars().next() {
                    Some('+') => return Some(Role::Added),
                    Some('-') => return Some(Role::Removed),
                    Some(' ') | Some('\\') => return None,
                    _ => in_hunk = false,
                }
            }
            if l.starts_with("@@") {
                in_hunk = true;
                Some(Role::Hunk)
            } else if l.starts_with("diff --git ") || l.starts_with("diff --cc ") {
                Some(Role::FileHeader)
            } else if l.starts_with("commit ") || l.starts_with("stash@{") {
                Some(Role::Commit)
            } else if [
                "--- ",
                "+++ ",
                "index ",
                "new file mode",
                "deleted file mode",
                "old mode",
                "new mode",
                "similarity index",
                "dissimilarity index",
                "rename from",
                "rename to",
                "copy from",
                "copy to",
                "Binary files",
                "Author:",
                "AuthorDate:",
                "Commit:",
                "CommitDate:",
                "Date:",
                "Merge:",
            ]
            .iter()
            .any(|p| l.starts_with(p))
            {
                Some(Role::Meta)
            } else {
                None
            }
        })
        .collect()
}

/// The colored spans of each line of `r`'s buffer, `lines` being what the
/// buffer shows for each entry.
fn spans_for(
    r: &Results,
    lines: &[String],
    root: &std::path::Path,
) -> Vec<Vec<(usize, usize, Role)>> {
    if is_diff(lines) {
        return diff_roles(lines)
            .into_iter()
            .map(|role| role.map(|r| vec![(0, usize::MAX, r)]).unwrap_or_default())
            .collect();
    }
    r.entries
        .iter()
        .zip(lines)
        .map(|(e, line)| {
            let mut spans = Vec::new();
            if let Some(p) = e.path.as_ref().filter(|_| !e.no_path_prefix) {
                let loc = format!(
                    "{}:{}:{}",
                    p.strip_prefix(root).unwrap_or(p).display(),
                    e.line + 1,
                    e.col + 1
                );
                spans.push((0, loc.chars().count(), Role::Location));
            } else if e
                .action
                .as_ref()
                .is_some_and(|a| a.get("_vaayu_git_show_commit").is_some())
            {
                // `<hash> <date> <author>: <subject>`
                let mut words = line.split(' ');
                let hash = words.next().unwrap_or("").chars().count();
                spans.push((0, hash, Role::Commit));
                if let Some(date) = words.next() {
                    let start = hash + 1;
                    spans.push((start, start + date.chars().count(), Role::Muted));
                }
            }
            spans
        })
        .collect()
}

impl Editor {
    /// Opens `r` as a read-only buffer at `place`, one line per entry,
    /// with the cursor on the list's current entry. A list buffer with the
    /// same title is reused, so reopening `:gitlog` doesn't pile up copies.
    pub fn open_list_buffer(&mut self, r: Results, place: Place) {
        let root = self.project_root.clone();
        let lines: Vec<String> = r
            .entries
            .iter()
            .map(|e| e.display(&root).replace(['\n', '\r'], " "))
            .collect();
        let spans = spans_for(&r, &lines, &root);
        let text = if lines.is_empty() {
            "\n".to_string()
        } else {
            lines.join("\n") + "\n"
        };
        let title = r.title.clone();
        let cursor = r.cursor.min(lines.len().saturating_sub(1));
        // Forget the lists of buffers that are gone (`:bd`).
        let live: std::collections::HashSet<u64> = self.buffers.iter().map(|b| b.id).collect();
        self.list_views.retain(|id, _| live.contains(id));
        let existing = self.buffers.iter().position(|b| {
            b.readonly
                && b.title.as_deref() == Some(title.as_str())
                && self.list_views.contains_key(&b.id)
        });
        let idx = match existing {
            Some(i) => {
                self.buffers[i].replace_scratch_text(&text);
                i
            }
            None => {
                let mut b = Buffer::empty();
                b.rope = ropey::Rope::from_str(&text);
                b.mark_saved();
                b.view = true;
                b.readonly = true;
                b.title = Some(title.clone());
                self.buffers.push(b);
                self.invalidate_index_caches();
                self.buffers.len() - 1
            }
        };
        let id = self.buffers[idx].id;
        self.list_views.insert(id, ListView { results: r, spans });
        match place {
            Place::Split { vertical } => self.split_window(vertical, false),
            Place::Window { index, buffer } => {
                let shows = |ed: &Self| {
                    if index == ed.active_window {
                        ed.buf().id == buffer
                    } else {
                        ed.windows.get(index).is_some_and(|w| w.buffer == buffer)
                    }
                };
                if !shows(self) {
                    self.split_window(true, false);
                } else if index != self.active_window {
                    self.focus_window(index);
                }
            }
        }
        if idx != self.cur {
            self.note_alternate_buffer();
        }
        self.cur = idx;
        self.touch_buffer_mru(id);
        self.set_cursor(cursor, 0);
        self.enter_normal();
        self.store_window();
        self.set_message(format!(
            "{title} · read-only · Enter opens the line's entry · q closes"
        ));
    }

    /// `Ctrl-W v` / `Ctrl-W s` in a full-screen list: the list as a
    /// buffer in a vertical / horizontal split.
    pub fn results_to_split(&mut self, vertical: bool) {
        let Some(r) = self.results.clone() else {
            return;
        };
        if r.menu {
            self.set_message("A menu can't open in a split");
            return;
        }
        self.remember_results();
        self.open_list_buffer(r, Place::Split { vertical });
    }

    /// The list behind the current buffer, if it is a list buffer.
    pub fn current_list_view(&self) -> Option<&ListView> {
        self.list_views.get(&self.buf().id)
    }

    /// The window an entry of the current list buffer opens in: the one
    /// focused before it, else another editing window. `None` when the
    /// list is the only editing window.
    fn list_target_window(&self) -> Option<usize> {
        let here = self.active_window;
        let usable = |i: usize| {
            i != here
                && self.windows.get(i).is_some_and(|w| {
                    w.terminal.is_none()
                        && !w.file_tree
                        && !w.outline
                        && !w.review_toc
                        && !w.quickfix
                        && !w.preview
                })
        };
        if let Some(p) = self.prev_window.filter(|&p| usable(p)) {
            return Some(p);
        }
        // Rather a window showing a file than another list.
        (0..self.windows.len())
            .filter(|&i| usable(i))
            .min_by_key(|&i| self.list_views.contains_key(&self.windows[i].buffer))
    }

    /// Enter in a list buffer: what Enter on that entry did in the list.
    /// A location opens in the neighbouring window; a commit's diff (or
    /// any other list an entry opens) arrives there as a list buffer.
    pub fn open_list_entry(&mut self) {
        let line = self.cursor().0;
        let Some(mut r) = self.current_list_view().map(|v| v.results.clone()) else {
            return;
        };
        let Some(entry) = r.entries.get(line).cloned() else {
            return;
        };
        if entry.action.is_none() && entry.path.is_none() && entry.buffer_id.is_none() {
            self.set_message("Nothing to open on this line");
            return;
        }
        r.cursor = line;
        // The list buffer remembers where its cursor was.
        let id = self.buf().id;
        if let Some(v) = self.list_views.get_mut(&id) {
            v.results.cursor = line;
        }
        let target = self.list_target_window();
        // A location replaces what the target window shows; an action runs
        // from here and sends any list it opens there.
        if entry.action.is_none() {
            if let Some(t) = target {
                self.focus_window(t);
            }
        }
        let list_window = self.active_window;
        let previous = self.results.replace(r);
        let pending_git = self.git_task.take();
        let place = match target {
            Some(index) => Place::Window {
                index,
                buffer: self.windows[index].buffer,
            },
            None => Place::Split { vertical: true },
        };
        self.open_result();
        if self.git_task.is_none() {
            // Nothing in flight from this entry: the earlier task, if any,
            // still delivers its own way.
            self.git_task = pending_git;
        } else {
            // Set after `open_result`, whose `start_git_task` clears it: the
            // target belongs to this task only.
            self.list_target = Some(place);
        }
        if self.mode == Mode::Results {
            // The entry opened another list right away: show it as a buffer
            // too, beside this one.
            if let Some(next) = self.results.take() {
                if list_window < self.windows.len() && self.active_window != list_window {
                    self.focus_pane_buffer(list_window);
                }
                self.open_list_buffer(next, place);
            }
        } else {
            self.results = previous;
        }
    }

    /// A git task (`show_commit_diff`, ...) finished that an entry of a list
    /// buffer started: open its list as a buffer where that entry said.
    /// Hands the list back when no list buffer is waiting for it.
    /// Starts waiting on a git task. A list buffer waiting for an earlier
    /// task's list (`list_target`) no longer gets one: this task was not
    /// started from it.
    pub fn start_git_task(&mut self, rx: crate::git_tools::GitTask) {
        self.git_task = Some(rx);
        self.list_target = None;
    }

    pub fn deliver_to_list_buffer(&mut self, r: Results) -> Option<Results> {
        let Some(place) = self.list_target.take() else {
            return Some(r);
        };
        self.open_list_buffer(r, place);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn diff_roles_tell_headers_from_changed_lines() {
        let l = lines(
            "commit abc123\nAuthor: A <a@b>\nDate:   today\n\n    subject\n\ndiff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n keep\n--- removed dashes\n+++ added plusses\n-old\n+new\n\\ No newline at end of file\n",
        );
        let roles = diff_roles(&l);
        assert_eq!(roles[0], Some(Role::Commit));
        assert_eq!(roles[1], Some(Role::Meta));
        assert_eq!(roles[2], Some(Role::Meta));
        assert_eq!(roles[4], None, "the indented message is plain");
        assert_eq!(roles[6], Some(Role::FileHeader));
        assert_eq!(roles[7], Some(Role::Meta));
        assert_eq!(
            roles[8],
            Some(Role::Meta),
            "--- before the hunk is a header"
        );
        assert_eq!(roles[9], Some(Role::Meta));
        assert_eq!(roles[10], Some(Role::Hunk));
        assert_eq!(roles[11], None);
        assert_eq!(
            roles[12],
            Some(Role::Removed),
            "--- inside the hunk is a removed line"
        );
        assert_eq!(roles[13], Some(Role::Added));
        assert_eq!(roles[14], Some(Role::Removed));
        assert_eq!(roles[15], Some(Role::Added));
        assert_eq!(roles[16], None);
    }

    #[test]
    fn a_new_commit_ends_the_hunk() {
        let l = lines("@@ -1 +1 @@\n+a\ncommit def\n-not removed? no: header area\n");
        let roles = diff_roles(&l);
        assert_eq!(roles[1], Some(Role::Added));
        assert_eq!(roles[2], Some(Role::Commit));
        assert_eq!(roles[3], None);
    }

    #[test]
    fn is_diff_needs_a_diff_or_hunk_header() {
        assert!(is_diff(&lines("commit 1\n\ndiff --git a/x b/x\n")));
        assert!(!is_diff(&lines("abc123 2026-01-01 me: subject\n")));
    }
}
