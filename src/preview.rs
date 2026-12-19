use crate::editor::Editor;
use crate::key::Key;

pub fn handle(ed: &mut Editor, key: Key) {
    let Some(preview) = &mut ed.markdown_preview else {
        return;
    };
    // `gg` (top of file), the same pending-`g` convention `quickfix_pane`,
    // `outline` and `filetree` use: any other key between the two `g`s is
    // handled normally below, since `mem::take` already cleared the flag.
    if std::mem::take(&mut preview.pending_g) && key == Key::Char('g') {
        preview.scroll = 0;
        return;
    }
    let rows = ed.terminal_rows.saturating_sub(2).max(1);
    let last = preview.max_scroll(rows);
    let max_left = preview.max_left(ed.screen_cols.saturating_sub(2).max(1));
    match key {
        Key::Esc | Key::Char('q') => {
            ed.markdown_preview = None;
            ed.enter_normal();
        }
        Key::Char('j') | Key::Down => preview.scroll = (preview.scroll + 1).min(last),
        Key::Char('k') | Key::Up => preview.scroll = preview.scroll.saturating_sub(1),
        Key::Ctrl('d') => preview.scroll = (preview.scroll + rows / 2).min(last),
        Key::Ctrl('u') => preview.scroll = preview.scroll.saturating_sub(rows / 2),
        Key::Ctrl('f') | Key::PageDown => preview.scroll = (preview.scroll + rows).min(last),
        Key::Ctrl('b') | Key::PageUp => preview.scroll = preview.scroll.saturating_sub(rows),
        Key::Char('h') | Key::Left => preview.left = preview.left.saturating_sub(4),
        Key::Char('l') | Key::Right => preview.left = (preview.left + 4).min(max_left),
        Key::Char('+') | Key::Char('=') => preview.zoom = (preview.zoom + 25).min(300),
        Key::Char('-') => preview.zoom = preview.zoom.saturating_sub(25).max(50),
        Key::Char('0') => {
            preview.zoom = 100;
            preview.left = 0;
        }
        Key::Char('g') => preview.pending_g = true,
        Key::Char('G') | Key::End => preview.scroll = last,
        Key::Home => preview.scroll = 0,
        _ => {}
    }
}
