//! Diagnostic lines (`diagnostics_virtual_lines`, `,le`), after
//! lsp_lines.nvim: a line's diagnostics are drawn as virtual rows under it,
//! each pointing at its own column.
//!
//! ```text
//!     let x = foo(bar);
//!             │   └──── Error: cannot find value `bar`
//!             └──── Error: cannot find function `foo`
//! ```
//!
//! The rightmost diagnostic comes first; every diagnostic still waiting to
//! be drawn keeps a `│` running down from its column. Two on the same
//! column fork with `├`. A long or multi-line message wraps and continues
//! under its own first character.
use crate::lsp::Severity;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// One diagnostic to draw: the screen cell (within the text area) its
/// column is drawn at, its severity, its message and the buffer column a
/// click on its rows moves to.
pub struct Item {
    pub cell: usize,
    pub severity: Severity,
    pub message: String,
    pub col: usize,
}

/// One virtual row: runs of text, each in its diagnostic's severity color
/// (`None` for the spaces between them), and the buffer column a click on
/// the row moves the cursor to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VirtRow {
    pub segs: Vec<(String, Option<Severity>)>,
    pub col: usize,
}

const ARROW: &str = "──── ";

fn rank(s: Severity) -> u8 {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
        _ => 3,
    }
}

/// The rows for one line's diagnostics, `width` cells wide.
pub fn rows(mut items: Vec<Item>, width: usize) -> Vec<VirtRow> {
    if width == 0 {
        return Vec::new();
    }
    for it in &mut items {
        it.cell = it.cell.min(width - 1);
    }
    // Left to right; on one column the most severe ends up nearest the code.
    items.sort_by_key(|it| (it.cell, std::cmp::Reverse(rank(it.severity))));
    let mut out = Vec::new();
    for k in (0..items.len()).rev() {
        let it = &items[k];
        let waiting = &items[..k];
        let shares = waiting.iter().any(|w| w.cell == it.cell);
        // `│` under every diagnostic still to come, left of this one.
        let rails = |row: &mut Vec<(usize, char, Severity)>| {
            for w in waiting.iter().filter(|w| w.cell < it.cell) {
                if !row.iter().any(|(c, _, _)| *c == w.cell) {
                    row.push((w.cell, '│', w.severity));
                }
            }
        };
        let start = it.cell + 1 + ARROW.width();
        let lines = wrap(&it.message, width.saturating_sub(start));
        for (i, text) in lines.iter().enumerate() {
            let mut marks = Vec::new();
            rails(&mut marks);
            if i == 0 {
                marks.push((it.cell, if shares { '├' } else { '└' }, it.severity));
            } else if shares {
                marks.push((it.cell, '│', it.severity));
            }
            let lead = if i == 0 { ARROW } else { "" };
            out.push(VirtRow {
                segs: compose(&marks, start - lead.width(), lead, text, it.severity),
                col: it.col,
            });
        }
    }
    out
}

/// Lays `marks` out by cell, then the message `lead`+`text` from cell `at`.
fn compose(
    marks: &[(usize, char, Severity)],
    at: usize,
    lead: &str,
    text: &str,
    severity: Severity,
) -> Vec<(String, Option<Severity>)> {
    let mut marks = marks.to_vec();
    marks.sort_by_key(|m| m.0);
    let mut segs: Vec<(String, Option<Severity>)> = Vec::new();
    let mut push = |s: String, sev: Option<Severity>| {
        if s.is_empty() {
            return;
        }
        match segs.last_mut() {
            Some((last, prev)) if *prev == sev => last.push_str(&s),
            _ => segs.push((s, sev)),
        }
    };
    let mut cell = 0;
    for (c, ch, sev) in marks {
        push(" ".repeat(c - cell), None);
        push(ch.to_string(), Some(sev));
        cell = c + 1;
    }
    push(" ".repeat(at.saturating_sub(cell)), None);
    push(format!("{lead}{text}"), Some(severity));
    segs
}

/// Splits a message into rows of at most `width` cells: at its own line
/// breaks, then at spaces, mid-word only when a word is longer than a row.
/// Tabs become spaces; blank lines are dropped.
fn wrap(message: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = Vec::new();
    for line in message.lines() {
        let line = line.replace('\t', "    ");
        let line = line.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let mut row = String::new();
        let mut used = 0;
        for word in line.split_inclusive(' ') {
            let w = word.width();
            if used + word.trim_end().width() > width && used > 0 {
                out.push(row.trim_end().to_string());
                row.clear();
                used = 0;
            }
            if w > width {
                for ch in word.chars() {
                    let cw = ch.width().unwrap_or(0);
                    if used + cw > width {
                        out.push(std::mem::take(&mut row));
                        used = 0;
                    }
                    row.push(ch);
                    used += cw;
                }
            } else {
                row.push_str(word);
                used += w;
            }
        }
        if !row.trim().is_empty() {
            out.push(row.trim_end().to_string());
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(cell: usize, severity: Severity, message: &str) -> Item {
        Item {
            cell,
            severity,
            message: message.into(),
            col: cell,
        }
    }

    fn text(rows: &[VirtRow]) -> Vec<String> {
        rows.iter()
            .map(|r| r.segs.iter().map(|(s, _)| s.as_str()).collect())
            .collect()
    }

    #[test]
    fn rightmost_first_with_rails_under_the_rest() {
        let rows = rows(
            vec![
                item(8, Severity::Error, "foo"),
                item(12, Severity::Warning, "bar"),
            ],
            80,
        );
        assert_eq!(text(&rows), ["        │   └──── bar", "        └──── foo"]);
        // The rail keeps its own diagnostic's color.
        assert_eq!(rows[0].segs[1], ("│".into(), Some(Severity::Error)));
        assert_eq!(rows[0].col, 12);
    }

    #[test]
    fn one_column_forks_and_long_messages_wrap_under_their_start() {
        let rows = rows(
            vec![
                item(2, Severity::Warning, "unused"),
                item(2, Severity::Error, "one two three four five six"),
            ],
            24,
        );
        assert_eq!(
            text(&rows),
            [
                "  ├──── one two three",
                "  │     four five six",
                "  └──── unused",
            ]
        );
    }

    #[test]
    fn multi_line_messages_keep_the_fork_running() {
        let rows = rows(
            vec![
                item(0, Severity::Error, "first\n\nsecond"),
                item(0, Severity::Warning, "w"),
            ],
            40,
        );
        assert_eq!(text(&rows), ["├──── first", "│     second", "└──── w"]);
    }

    #[test]
    fn a_column_past_the_edge_is_clamped() {
        let rows = rows(vec![item(100, Severity::Info, "x")], 10);
        assert_eq!(text(&rows), ["         └──── x"]);
    }
}
