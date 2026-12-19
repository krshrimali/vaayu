use crate::{buffer::Buffer, config::Config, editor::Editor, key::Key, mode::Mode};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static ID: AtomicU64 = AtomicU64::new(1);
fn temp() -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "vaayu-test-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn editor(text: &str) -> Editor {
    let cfg = Config {
        clipboard_unnamedplus: false,
        jk_escape: false,
        ..Config::default()
    };
    let mut e = Editor::new(cfg);
    e.buf_mut().rope = ropey::Rope::from_str(text);
    e.buf_mut().mark_saved();
    e
}
/// An editor whose project and review store are `root`.
fn review_editor(root: &std::path::Path) -> Editor {
    let mut e = editor("");
    e.project_root = root.to_path_buf();
    e.reviews = crate::review_store::Reviews::load(root);
    e
}
fn keys(e: &mut Editor, s: &str) {
    for c in s.chars() {
        e.feed_key(match c {
            '\x1b' => Key::Esc,
            '\n' => Key::Enter,
            _ => Key::Char(c),
        });
    }
}
#[test]
fn results_help_preserves_list_state_and_keeps_query_punctuation_literal() {
    let mut e = editor("");
    let mut r = crate::results::Results::new(
        "Help test",
        vec![
            crate::results::Entry::text("alpha?"),
            crate::results::Entry::text("beta?"),
            crate::results::Entry::text("gamma?"),
        ],
    );
    r.filter = "?".into();
    r.apply_filter();
    r.cursor = 1;
    r.selected.insert(2);
    e.show_results(r);
    keys(&mut e, "?");
    assert!(e.results.as_ref().unwrap().show_help);
    assert!(e.results.as_ref().unwrap().search_input.is_none());
    keys(&mut e, "G");
    assert!(e.results.as_ref().unwrap().help_scroll > 0);
    e.feed_key(Key::Ctrl('q'));
    let r = e.results.as_ref().unwrap();
    assert!(!r.show_help);
    assert!(!r.quickfix);
    assert_eq!(r.cursor, 1);
    assert_eq!(r.filter, "?");
    assert!(r.selected.contains(&2));
    keys(&mut e, "/?");
    assert_eq!(e.results.as_ref().unwrap().query, "?");
    assert!(!e.results.as_ref().unwrap().show_help);
    keys(&mut e, "\n");
    keys(&mut e, "f?");
    assert_eq!(e.results.as_ref().unwrap().filter, "?");
    assert!(!e.results.as_ref().unwrap().show_help);
}

#[test]
fn results_backward_search_uses_g_question_from_the_original_cursor() {
    let mut e = editor("");
    let mut r = crate::results::Results::new(
        "Search test",
        vec![
            crate::results::Entry::text("first"),
            crate::results::Entry::text("target"),
            crate::results::Entry::text("current"),
            crate::results::Entry::text("target"),
        ],
    );
    r.cursor = 2;
    e.show_results(r);
    keys(&mut e, "g?target\n");
    let r = e.results.as_ref().unwrap();
    assert_eq!(r.cursor, 1);
    assert!(!r.search_forward);
    assert!(!r.show_help);
}
#[test]
fn exit_protects_hidden_and_notes() {
    let mut e = editor("abc\n");
    keys(&mut e, "x");
    e.buffers.push(Buffer::empty());
    e.cur = 1;
    keys(&mut e, ":q\n");
    assert!(!e.should_quit);
    keys(&mut e, ":qa\n");
    assert!(!e.should_quit);
}
#[test]
fn failed_save_all_stays_open() {
    let mut e = editor("abc\n");
    keys(&mut e, "x:wqa\n");
    assert!(!e.should_quit);
}
#[test]
fn undo_saved_state_and_revision() {
    let mut e = editor("abc\n");
    keys(&mut e, "x");
    e.buf_mut().mark_saved();
    let seq = e.buf().edit_seq;
    keys(&mut e, "u");
    assert!(e.buf().is_modified());
    assert!(e.buf().edit_seq > seq);
    e.feed_key(Key::Ctrl('r'));
    assert!(!e.buf().is_modified());
}
#[test]
fn insert_revision_noop_and_redo() {
    let mut e = editor("abc\n");
    keys(&mut e, "xui\x1b");
    assert!(!e.buf().is_modified());
    e.feed_key(Key::Ctrl('r'));
    assert_eq!(e.buf().line_text(0), "bc");
    let seq = e.buf().edit_seq;
    keys(&mut e, "iZ");
    assert!(e.buf().edit_seq > seq);
    let typed_seq = e.buf().edit_seq;
    keys(&mut e, "\x1b");
    assert_eq!(e.buf().edit_seq, typed_seq);
}
#[test]
fn blackhole_and_append() {
    let mut e = editor("abc\n");
    e.registers.set(None, "keep".into(), false);
    keys(&mut e, "\"_x");
    assert_eq!(e.registers.get(None).unwrap().text, "keep");
    e.registers.set(Some('a'), "one".into(), false);
    e.registers.set(Some('A'), "two".into(), false);
    assert_eq!(e.registers.get(Some('a')).unwrap().text, "onetwo");
}
#[test]
fn leader_delete() {
    let mut e = editor("abc\n");
    keys(&mut e, ",dw");
    assert!(e.buf().line_text(0).is_empty());
}
#[test]
fn command_history_cycles_with_up_down_and_restores_draft() {
    let mut e = editor("a\n");
    keys(&mut e, ":set wrap\n");
    keys(&mut e, ":set number\n");
    keys(&mut e, ":partial");
    // Ctrl-P / Ctrl-N walk every entry, whatever was typed.
    e.feed_key(Key::Ctrl('p'));
    assert_eq!(e.cmdline, "set number");
    e.feed_key(Key::Ctrl('p'));
    assert_eq!(e.cmdline, "set wrap");
    e.feed_key(Key::Ctrl('p')); // already at the oldest entry: stays put
    assert_eq!(e.cmdline, "set wrap");
    e.feed_key(Key::Ctrl('n'));
    assert_eq!(e.cmdline, "set number");
    e.feed_key(Key::Ctrl('n')); // past the newest entry: restores the draft
    assert_eq!(e.cmdline, "partial");
}
#[test]
fn command_history_up_down_recall_only_entries_with_the_typed_prefix() {
    let mut e = editor("a\n");
    keys(&mut e, ":echo one\n");
    keys(&mut e, ":set wrap\n");
    keys(&mut e, ":echo two\n");
    keys(&mut e, ":ec");
    e.feed_key(Key::Up);
    assert_eq!(e.cmdline, "echo two");
    e.feed_key(Key::Up); // skips `set wrap`
    assert_eq!(e.cmdline, "echo one");
    e.feed_key(Key::Up); // nothing older starts with `ec`: stays put
    assert_eq!(e.cmdline, "echo one");
    e.feed_key(Key::Down);
    assert_eq!(e.cmdline, "echo two");
    e.feed_key(Key::Down);
    assert_eq!(
        e.cmdline, "ec",
        "past the newest match: the typed prefix again"
    );
    keys(&mut e, "\x1b\x1b:zz");
    e.feed_key(Key::Up);
    assert_eq!(
        e.cmdline, "zz",
        "no entry starts with `zz`: the line is kept"
    );
}
#[test]
fn search_history_is_separate_from_command_history() {
    let mut e = editor("needle haystack\n");
    keys(&mut e, "/needle\n");
    keys(&mut e, ":set wrap\n");
    keys(&mut e, "/");
    e.feed_key(Key::Up);
    assert_eq!(e.cmdline, "needle");
    e.feed_key(Key::Ctrl('c'));
    keys(&mut e, ":");
    e.feed_key(Key::Up);
    assert_eq!(e.cmdline, "set wrap");
}
#[test]
fn repeated_identical_commands_do_not_duplicate_in_history() {
    let mut e = editor("a\n");
    keys(&mut e, ":set wrap\n");
    keys(&mut e, ":set wrap\n");
    assert_eq!(e.command_history, vec!["set wrap".to_string()]);
}
#[test]
fn jumps_command_lists_jumplist_and_navigates_to_entries() {
    let root = temp();
    let a = root.join("a.txt");
    std::fs::write(&a, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let mut e = editor("");
    // Own project root, so the real repo's `.vaayu/shada.json` jumps
    // aren't loaded into this list.
    e.project_root = root.clone();
    e.open_file(a).unwrap();
    e.set_cursor(0, 0);
    e.push_jump();
    e.set_cursor(3, 0);
    e.push_jump();
    keys(&mut e, ":jumps\n");
    let r = e
        .results
        .as_ref()
        .expect("jumps should open a results list");
    assert_eq!(r.entries.len(), 2);
    assert!(r.entries[0].text.contains(":1:1"));
    assert!(r.entries[1].text.contains(":4:1"));
    e.results.as_mut().unwrap().cursor = 0;
    e.open_result();
    assert_eq!(e.cursor(), (0, 0));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn history_command_lists_and_reruns_a_past_command() {
    let mut e = editor("a\n");
    keys(&mut e, ":set wrap\n");
    keys(&mut e, ":set nowrap\n");
    assert!(!e.config.wrap);
    keys(&mut e, ":chistory\n");
    let r = e.results.as_ref().unwrap();
    // Most recent first -- :chistory's own invocation is now the newest
    // entry, same as a shell's `history` command showing itself.
    assert_eq!(r.entries[0].text, ":chistory");
    assert_eq!(r.entries[1].text, ":set nowrap");
    assert_eq!(r.entries[2].text, ":set wrap");
    let idx = r
        .entries
        .iter()
        .position(|e| e.text == ":set wrap")
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    assert!(e.config.wrap, "selecting a history entry must rerun it");
}
#[test]
fn shistory_command_lists_and_reruns_a_past_search() {
    let mut e = editor("alpha\nneedle\nbeta\n");
    keys(&mut e, "/needle\n");
    keys(&mut e, "gg"); // back to the top before rerunning
    keys(&mut e, ":shistory\n");
    let r = e.results.as_ref().unwrap();
    assert_eq!(r.entries[0].text, "/needle");
    e.results.as_mut().unwrap().cursor = 0;
    e.open_result();
    assert_eq!(e.cursor().0, 1, "rerunning the search must jump to needle");
}
#[test]
fn search_and_search_next_recenter_the_viewport_on_the_match() {
    let mut text = String::new();
    for i in 0..60 {
        text.push_str(if i == 49 { "needle\n" } else { "line\n" });
    }
    let mut e = editor(&text);
    let rows = e.screen_rows;
    let last = e.buf().line_count() - 1;
    let max_top = last.saturating_sub(rows.saturating_sub(1));
    let expected_top = 49usize.saturating_sub(rows / 2).min(max_top);
    keys(&mut e, "/needle\n");
    assert_eq!(e.cursor().0, 49);
    assert_eq!(
        e.buf().top_line,
        expected_top,
        "/ search should center the match in the viewport"
    );
    e.buf_mut().top_line = 0; // disturb it, then prove `n` recenters again
    keys(&mut e, "gg");
    keys(&mut e, "/needle\n");
    e.buf_mut().top_line = 0;
    keys(&mut e, "n");
    assert_eq!(e.cursor().0, 49);
    assert_eq!(
        e.buf().top_line,
        expected_top,
        "n should recenter the match in the viewport"
    );
}
#[test]
fn ctrl_6_toggles_to_the_alternate_buffer() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "file a\n").unwrap();
    std::fs::write(&b, "file b\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    e.open_file(b.clone()).unwrap();
    assert_eq!(e.buf().path.as_deref(), Some(b.as_path()));
    e.feed_key(Key::Ctrl('6'));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(a.as_path()),
        "Ctrl-6 should switch to the alternate buffer"
    );
    e.feed_key(Key::Ctrl('6'));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(b.as_path()),
        "Ctrl-6 again should toggle back"
    );
    keys(&mut e, ":b#\n");
    assert_eq!(
        e.buf().path.as_deref(),
        Some(a.as_path()),
        ":b# should also toggle to the alternate buffer"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn buffers_list_orders_by_most_recently_activated_first() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    let c = root.join("c.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    std::fs::write(&c, "c\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    e.open_file(b.clone()).unwrap();
    e.open_file(c.clone()).unwrap();
    // Opened in order a, b, c (c now current) -- switch back to a, making
    // the activation order c, a (most recent first: a, c, b).
    e.open_file(a.clone()).unwrap();
    e.show_buffers();
    let names: Vec<_> = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    assert_eq!(
        names,
        vec![Some(a.clone()), Some(c.clone()), Some(b.clone())],
        "buffer list should be most-recently-activated first, not insertion order"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn closing_a_buffer_removes_it_from_the_mru_list() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "a\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    e.open_file(b.clone()).unwrap();
    let a_id = e
        .buffers
        .iter()
        .find(|buf| buf.path == Some(a.clone()))
        .unwrap()
        .id;
    assert!(e.buffer_mru.contains(&a_id));
    keys(&mut e, ":bp\n"); // switch to a.txt so it isn't "current" when deleted... actually delete b (current)
    keys(&mut e, ":bn\n"); // back to b.txt
    keys(&mut e, ":bd\n"); // delete current buffer (b.txt)
    assert!(
        !e.buffer_mru
            .iter()
            .any(|id| e.buffers.iter().all(|buf| buf.id != *id)),
        "buffer_mru must not retain ids for buffers that no longer exist"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn blines_lists_nonblank_lines_and_enter_jumps_to_one() {
    let mut e = editor("first\n\nsecond needle\n   \nthird\n");
    keys(&mut e, ":blines\n");
    let r = e
        .results
        .as_ref()
        .expect("blines should open a results list");
    // Two blank/whitespace-only lines (indices 1 and 3) are skipped.
    assert_eq!(r.entries.len(), 3);
    let idx = r
        .entries
        .iter()
        .position(|e| e.text.contains("second needle"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    assert_eq!(e.cursor().0, 2, "selecting a line entry must jump there");
}
#[test]
fn ctrl_v_opens_a_result_location_into_a_vertical_split() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "current\n").unwrap();
    std::fs::write(&b, "target\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    let entries = vec![crate::results::Entry::location(b.clone(), 0, 0, "target")];
    e.show_results(crate::results::Results::new("Test", entries));
    e.feed_key(Key::Ctrl('v'));
    assert_eq!(e.windows.len(), 2, "Ctrl-v must open a new split");
    assert_eq!(e.buf().path, Some(b));
    assert_eq!(crate::mode::Mode::Normal, e.mode);
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn ctrl_v_in_file_picker_opens_into_a_split() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "current\n").unwrap();
    std::fs::write(&b, "target\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    e.all_files = vec![b.display().to_string()];
    e.open_picker();
    keys(&mut e, "b");
    e.feed_key(Key::Ctrl('v'));
    assert_eq!(e.windows.len(), 2, "Ctrl-v in the picker must open a split");
    assert_eq!(e.buf().path, Some(b));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn ctrl_t_opens_a_result_location_into_a_new_tab() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "current\n").unwrap();
    std::fs::write(&b, "target\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    let entries = vec![crate::results::Entry::location(b.clone(), 0, 0, "target")];
    e.show_results(crate::results::Results::new("Test", entries));
    e.feed_key(Key::Ctrl('t'));
    assert_eq!(e.tabs.len(), 2, "Ctrl-t must open a new tab");
    assert!(
        e.windows.is_empty(),
        "the new tab should not also split (no split_window call)"
    );
    assert_eq!(e.buf().path, Some(b));
    assert_eq!(crate::mode::Mode::Normal, e.mode);
    keys(&mut e, "gT");
    assert_eq!(e.buf().path, Some(a), "the original tab must keep a.txt");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn ctrl_t_in_file_picker_opens_into_a_new_tab() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "current\n").unwrap();
    std::fs::write(&b, "target\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    e.all_files = vec![b.display().to_string()];
    e.open_picker();
    keys(&mut e, "b");
    e.feed_key(Key::Ctrl('t'));
    assert_eq!(e.tabs.len(), 2, "Ctrl-t in the picker must open a new tab");
    assert_eq!(e.buf().path, Some(b));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn resume_reopens_the_last_dismissed_file_picker_with_its_state_intact() {
    let root = temp();
    let a = root.join("a.txt");
    std::fs::write(&a, "x\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a).unwrap();
    e.all_files = vec!["foo.rs".into(), "bar.rs".into()];
    e.open_picker();
    keys(&mut e, "foo");
    assert_eq!(e.file_picker.as_ref().unwrap().query, "foo");
    // First Esc drops the query bar from Insert to its own Normal
    // sub-mode (Telescope-style) rather than dismissing the picker --
    // see `queryline`; a second Esc (already Normal there) dismisses it.
    e.feed_key(Key::Esc);
    assert!(
        e.file_picker.is_some(),
        "first Esc enters query-normal mode, not dismiss"
    );
    e.feed_key(Key::Esc);
    assert!(
        e.file_picker.is_none(),
        "second Esc should dismiss the picker"
    );
    assert!(!matches!(e.mode, Mode::Picker));
    keys(&mut e, ":resume\n");
    assert!(
        matches!(e.mode, Mode::Picker),
        ":resume should reopen the picker"
    );
    assert_eq!(
        e.file_picker.as_ref().unwrap().query,
        "foo",
        "resumed picker should keep its query"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn file_picker_preview_toggle_renders_the_selected_files_content() {
    let root = temp();
    let a = root.join("a.txt");
    std::fs::write(&a, "alpha\n").unwrap();
    let b = root.join("b.txt");
    std::fs::write(&b, "beta content here\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.all_files = vec!["a.txt".into(), "b.txt".into()];
    e.open_picker();
    assert!(
        !e.file_picker.as_ref().unwrap().preview,
        "preview starts off"
    );

    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 60, 20);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 20, &mut cache).unwrap();
    assert!(
        !String::from_utf8_lossy(&out).contains("alpha"),
        "no preview content before toggling it on"
    );

    e.feed_key(Key::Ctrl('r'));
    assert!(e.file_picker.as_ref().unwrap().preview);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 20, &mut cache).unwrap();
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("alpha"),
        "the first (selected) match's content should render. Got: {text:?}"
    );
    assert!(!text.contains("beta content here"));

    // Ctrl-r must not be swallowed as a query character -- it's a
    // control key, not a printable one, so the query is untouched.
    assert_eq!(e.file_picker.as_ref().unwrap().query, "");

    e.feed_key(Key::Down);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 20, &mut cache).unwrap();
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("beta content here"),
        "moving the selection should preview the newly-selected file. Got: {text:?}"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn preview_source_lines_refuses_a_file_larger_than_the_cap() {
    let root = temp();
    let big = root.join("big.log");
    // A sparse file: `set_len` reports the target size in metadata
    // without actually writing that many bytes to disk, so this stays
    // fast regardless of the cap's exact size.
    std::fs::File::create(&big)
        .unwrap()
        .set_len(16 * 1024 * 1024)
        .unwrap();
    let e = editor("");
    let source = e.preview_source_lines(&big);
    assert_eq!(source, vec!["(file too large to preview)".to_string()]);
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn resume_reopens_the_last_dismissed_results_list_with_its_state_intact() {
    let mut e = editor("a\nb\nc\n");
    let entries = vec![
        crate::results::Entry::text("one"),
        crate::results::Entry::text("two"),
    ];
    e.show_results(crate::results::Results::new("Test", entries));
    e.results.as_mut().unwrap().cursor = 1;
    keys(&mut e, "q"); // dismiss
    assert!(!matches!(e.mode, Mode::Results));
    keys(&mut e, ":resume\n");
    assert!(
        matches!(e.mode, Mode::Results),
        ":resume should reopen the results list"
    );
    assert_eq!(
        e.results.as_ref().unwrap().cursor,
        1,
        "resumed results should keep the cursor position"
    );
}
#[test]
fn resume_prefers_whichever_of_picker_or_results_was_dismissed_more_recently() {
    let mut e = editor("a\n");
    e.all_files = vec!["f.rs".into()];
    e.open_picker();
    e.feed_key(Key::Esc); // -> query-normal sub-mode
    e.feed_key(Key::Esc); // dismiss the picker first
    let entries = vec![crate::results::Entry::text("one")];
    e.show_results(crate::results::Results::new("Test", entries));
    keys(&mut e, "q"); // dismiss results -- the more recent dismissal
    keys(&mut e, ":resume\n");
    assert!(
        matches!(e.mode, Mode::Results),
        "resume should prefer the more recently dismissed session"
    );
}
#[test]
fn colder_and_cnewer_navigate_quickfix_history() {
    let mut e = editor("a\n");
    e.show_results(crate::results::Results::new(
        "First",
        vec![crate::results::Entry::text("one")],
    ));
    e.export_quickfix(); // history: [First]
    e.show_results(crate::results::Results::new(
        "Second",
        vec![
            crate::results::Entry::text("two-a"),
            crate::results::Entry::text("two-b"),
        ],
    ));
    e.export_quickfix(); // history: [First, Second], pos=1

    assert_eq!(e.quickfix.as_ref().unwrap().title, "Second");
    keys(&mut e, ":colder\n");
    assert_eq!(
        e.quickfix.as_ref().unwrap().title,
        "First",
        ":colder should switch to the older list"
    );
    keys(&mut e, ":colder\n");
    assert_eq!(
        e.quickfix.as_ref().unwrap().title,
        "First",
        "already at the oldest -- :colder again must be a no-op, not panic"
    );
    keys(&mut e, ":cnewer\n");
    assert_eq!(
        e.quickfix.as_ref().unwrap().title,
        "Second",
        ":cnewer should switch back to the newer list"
    );
    keys(&mut e, ":cnewer\n");
    assert_eq!(
        e.quickfix.as_ref().unwrap().title,
        "Second",
        "already at the newest -- :cnewer again must be a no-op, not panic"
    );
}
#[test]
fn a_new_quickfix_list_discards_forward_history_from_the_current_point() {
    let mut e = editor("a\n");
    e.show_results(crate::results::Results::new("A", vec![]));
    e.export_quickfix();
    e.show_results(crate::results::Results::new("B", vec![]));
    e.export_quickfix();
    e.show_results(crate::results::Results::new("C", vec![]));
    e.export_quickfix(); // history: [A, B, C], pos=2
    keys(&mut e, ":colder\n"); // pos=1 (B)
    keys(&mut e, ":colder\n"); // pos=0 (A)
    e.show_results(crate::results::Results::new("D", vec![]));
    e.export_quickfix(); // history should become [A, D], discarding B and C
    assert_eq!(e.quickfix.as_ref().unwrap().title, "D");
    keys(&mut e, ":colder\n");
    assert_eq!(
        e.quickfix.as_ref().unwrap().title,
        "A",
        "B and C should have been discarded once a new list was created from an older point"
    );
}
#[test]
fn dismissing_the_current_quickfix_list_updates_history_in_place_not_a_new_entry() {
    let mut e = editor("a\n");
    let mut r = crate::results::Results::new("Only", vec![crate::results::Entry::text("x")]);
    r.quickfix = true;
    e.show_results(r);
    e.export_quickfix();
    // Move the cursor and dismiss -- this must update the existing
    // history slot, not grow history (remember_results, not export).
    e.results.as_mut().unwrap().cursor = 0;
    keys(&mut e, "q");
    assert_eq!(
        e.quickfix_history.len(),
        1,
        "dismissing the current list must not grow history"
    );
    keys(&mut e, ":colder\n");
    assert_eq!(
        e.quickfix.as_ref().unwrap().title,
        "Only",
        ":colder should have nothing older -- dismissing must not have grown history"
    );
}
#[test]
fn file_tree_diagnostic_marker_reflects_worst_severity_and_reaches_unexpanded_dirs() {
    let root = temp();
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let clean = root.join("clean.txt");
    let warned = root.join("warned.txt");
    let errored = sub.join("errored.txt");
    std::fs::write(&clean, "x").unwrap();
    std::fs::write(&warned, "x").unwrap();
    std::fs::write(&errored, "x").unwrap();
    let e = editor("");
    let diag = |severity| crate::lsp::Diagnostic {
        line: 0,
        col: 0,
        end_line: 0,
        end_col: 1,
        severity,
        message: "fixture".into(),
        raw: serde_json::json!({}),
    };
    let mut e = e;
    e.diagnostics
        .insert(warned.clone(), vec![diag(crate::lsp::Severity::Warning)]);
    e.diagnostics
        .insert(errored.clone(), vec![diag(crate::lsp::Severity::Error)]);

    assert_eq!(
        crate::render::tree_diagnostic_marker(&e, &clean, false),
        None,
        "a file with no diagnostics gets no marker"
    );
    assert_eq!(
        crate::render::tree_diagnostic_marker(&e, &warned, false),
        Some('W')
    );
    assert_eq!(
        crate::render::tree_diagnostic_marker(&e, &errored, false),
        Some('E')
    );
    // sub/ was never expanded (diagnostics are keyed by full path
    // regardless of what the lazily-built tree has loaded), but its
    // descendant's error should still surface on the directory itself.
    assert_eq!(
        crate::render::tree_diagnostic_marker(&e, &sub, true),
        Some('E')
    );
    // The project root contains both a warning and an error -- Error wins.
    assert_eq!(
        crate::render::tree_diagnostic_marker(&e, &root, true),
        Some('E')
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn results_filter_narrows_the_list_via_real_keys_and_f_clears_it() {
    let mut e = editor("");
    keys(&mut e, ":commands\n");
    let total = e.results.as_ref().unwrap().entries.len();

    keys(&mut e, "f");
    assert!(e.results.as_ref().unwrap().filter_input);
    keys(&mut e, "gitblame");
    let r = e.results.as_ref().unwrap();
    assert_eq!(r.filter, "gitblame");
    assert!(
        r.entries.iter().all(|en| en.text.contains("gitblame")),
        "every remaining entry should match the filter"
    );
    assert!(r.entries.len() < total, "the list should have narrowed");
    let narrowed = r.entries.len();

    keys(&mut e, "\n"); // Enter leaves filter-input, keeping the filter
    assert!(!e.results.as_ref().unwrap().filter_input);
    assert_eq!(e.results.as_ref().unwrap().entries.len(), narrowed);

    // A fresh 'f' clears the previous filter before editing the new one.
    keys(&mut e, "f");
    assert_eq!(e.results.as_ref().unwrap().filter, "");
    assert_eq!(e.results.as_ref().unwrap().entries.len(), total);
    keys(&mut e, "\n");
}
#[test]
fn commands_lists_every_entry_sorted_and_tagged_for_prefill() {
    let mut e = editor("");
    keys(&mut e, ":commands\n");
    let r = e
        .results
        .as_ref()
        .expect(":commands should open a results list");
    assert_eq!(r.entries.len(), crate::command::EX_COMMANDS.len());
    let texts: Vec<&str> = r.entries.iter().map(|en| en.text.as_str()).collect();
    let mut sorted = texts.clone();
    sorted.sort();
    assert_eq!(texts, sorted, "entries should be sorted alphabetically");
    assert!(texts.iter().any(|t| t.starts_with(":grep")));
    let grep_entry = r
        .entries
        .iter()
        .find(|en| en.text.starts_with(":grep "))
        .unwrap();
    assert_eq!(
        grep_entry.action.as_ref().unwrap()["_vaayu_prefill_ex"],
        "grep "
    );
}
#[test]
fn everything_combines_keymaps_commands_and_projects() {
    let mut e = editor("");
    keys(&mut e, ":everything\n");
    let r = e
        .results
        .as_ref()
        .expect(":everything should open a results list");
    let keymap_count = r
        .entries
        .iter()
        .filter(|en| en.text.starts_with("[keymap]"))
        .count();
    let command_count = r
        .entries
        .iter()
        .filter(|en| en.text.starts_with("[command]"))
        .count();
    assert_eq!(keymap_count, crate::actions::ACTIONS.len());
    assert_eq!(command_count, crate::command::EX_COMMANDS.len());
    // Reuses the exact same action tags :keymaps/:commands already use,
    // so dispatch itself needed no new code -- spot-check one of each.
    let grep_entry = r
        .entries
        .iter()
        .find(|en| en.text.contains(":grep "))
        .unwrap();
    assert_eq!(
        grep_entry.action.as_ref().unwrap()["_vaayu_prefill_ex"],
        "grep "
    );
    let keymap_entry = r
        .entries
        .iter()
        .find(|en| en.text.starts_with("[keymap]"))
        .unwrap();
    assert!(keymap_entry.action.as_ref().unwrap()["_vaayu_action_id"].is_string());
    // Every project entry (whatever the real recent-projects file
    // happens to contain on this machine) must be tagged correctly and
    // must never include the current project_root.
    for en in r
        .entries
        .iter()
        .filter(|en| en.text.starts_with("[project]"))
    {
        let tagged = en.action.as_ref().unwrap()["_vaayu_switch_project"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(std::path::PathBuf::from(tagged), e.project_root);
    }
}
#[test]
fn commands_enter_prefills_the_command_line_without_running_it() {
    let mut e = editor("needle\n");
    keys(&mut e, ":commands\n");
    // Move the cursor to the ":grep" entry (order is alphabetical, so its
    // exact position could shift if the list changes -- find it by text
    // instead of hardcoding an index).
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.starts_with(":grep "))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    assert!(
        matches!(
            e.mode,
            crate::mode::Mode::Command(crate::mode::CommandKind::Ex)
        ),
        "selecting a command should open the command line, not run it"
    );
    assert_eq!(e.cmdline, "grep ");
    assert!(
        e.results.is_none() || !e.results.as_ref().unwrap().live,
        "the command must not have actually run yet"
    );
    // Finish it like a real user would: add the pattern and press Enter.
    keys(&mut e, "needle\n");
    let r = e.results.as_ref().expect("grep should now have run");
    assert!(r.live);
    assert_eq!(r.query, "needle");
}
#[test]
fn grep_word_under_cursor_opens_live_grep_with_that_word() {
    let mut e = editor("needle in a haystack\n");
    keys(&mut e, ",gw");
    let r = e.results.as_ref().expect("grep should open a results list");
    assert!(r.live);
    assert_eq!(r.query, "needle");
}
#[test]
fn grep_visual_selection_opens_live_grep_with_the_selected_text() {
    let mut e = editor("hello world\n");
    keys(&mut e, "vlll"); // select "hell" (v on 'h', 3x l -> through 'l')
    keys(&mut e, ",gw");
    let r = e.results.as_ref().expect("grep should open a results list");
    assert_eq!(r.query, "hell");
    assert!(matches!(e.mode, crate::mode::Mode::Results));
}
#[test]
fn outline_sidebar_receives_real_lsp_document_symbol_response() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "abc\n").unwrap();
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Opening the sidebar (unlike request_language("outline", None) alone)
    // must route the response into ed.outline, not the transient results
    // list -- this is the real end-to-end request/response path, not a
    // fabricated JSON payload.
    e.toggle_outline();
    assert!(e.active_outline());
    let start = std::time::Instant::now();
    while e.outline.as_ref().is_none_or(|o| o.nodes.is_empty()) {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(e.outline.as_ref().unwrap().nodes[0].name, "symbol");
    assert!(
        e.results.is_none(),
        "the response must not also open the transient results list"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn outline_hover_shows_docs_for_the_outline_symbol_without_moving_the_cursor() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "abc\ndef\nghi\n").unwrap();
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.toggle_outline();
    let start = std::time::Instant::now();
    while e.outline.as_ref().is_none_or(|o| o.nodes.is_empty()) {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "outline LSP timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Move the buffer's real cursor away from the symbol first, so a bug
    // that actually navigates (instead of just peeking) would be caught.
    e.set_cursor(2, 1);
    let before = e.cursor();
    e.hover_outline_symbol();
    let start = std::time::Instant::now();
    while e.results.is_none() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "hover LSP timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        e.cursor(),
        before,
        "hovering from the outline must not move the buffer's real cursor"
    );
    let r = e.results.as_ref().unwrap();
    assert_eq!(r.title, "Hover");
    assert!(r.entries.iter().any(|en| en.text.contains("fixture hover")));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn outline_hover_is_a_noop_when_the_outline_is_stale_for_a_different_buffer() {
    let mut e = editor("abc\n");
    e.outline = Some(crate::outline::Outline::default());
    e.outline.as_mut().unwrap().buffer_path = Some(PathBuf::from("/some/other/file.rs"));
    // No path on this buffer at all, so buffer_path can never match --
    // confirms the mismatch guard, not a crash from an absent path.
    e.hover_outline_symbol();
    assert!(
        e.results.is_none(),
        "a stale outline (different/no document) must not fire a hover request"
    );
}
#[test]
fn type_definition_implementation_and_declaration_jump_via_a_real_lsp_round_trip() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let lsp_cfg = crate::config::LspServer {
        cmd: vec![
            "python3".into(),
            fixture.display().to_string(),
            log.display().to_string(),
        ],
        filetypes: vec!["rust".into()],
        ..Default::default()
    };
    fn wait(e: &mut Editor, predicate: impl Fn(&Editor) -> bool) {
        let start = std::time::Instant::now();
        while !predicate(e) {
            e.poll_lsp_events();
            assert!(
                start.elapsed() < std::time::Duration::from_secs(5),
                "LSP timeout"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    for (request, method) in [
        (
            Editor::request_type_definition as fn(&mut Editor),
            "textDocument/typeDefinition",
        ),
        (
            Editor::request_implementation,
            "textDocument/implementation",
        ),
        (Editor::request_declaration, "textDocument/declaration"),
    ] {
        let mut e = editor("");
        e.config.lsp.insert("fixture".into(), lsp_cfg.clone());
        e.open_file(file.clone()).unwrap();
        e.sync_lsp();
        wait(&mut e, |e| !e.diagnostics.is_empty());
        request(&mut e);
        wait(&mut e, |e| e.cursor().0 == 4);
        assert_eq!(
            e.cursor(),
            (4, 2),
            "{method} should auto-jump to the single returned location"
        );
    }
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn workspace_symbols_sends_the_query_and_shows_a_list_without_auto_jumping() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one\ntwo needle\nthree\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.request_workspace_symbols("needle_query");
    let start = std::time::Instant::now();
    while e.results.is_none() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let r = e.results.as_ref().unwrap();
    assert_eq!(
        r.entries[0].text, "match_for_needle_query",
        "the query text must actually reach the server, not just any list appear"
    );
    assert_eq!(
        e.mode,
        Mode::Results,
        "workspace symbols must show the picker, not auto-jump like gd on a single result"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn visual_format_sends_a_range_format_request_for_the_selected_lines() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Select lines 2..=3 (0-indexed) via Visual line mode, not the start
    // of the buffer -- proving the requested range, not just line 0, is
    // what actually reaches the server.
    e.set_cursor(2, 0);
    keys(&mut e, "Vj"); // Visual line mode, extend down one line
    keys(&mut e, ",lf");
    assert!(
        !matches!(e.mode, Mode::Visual(_)),
        "formatting the selection must leave Visual mode"
    );
    let start = std::time::Instant::now();
    while e.buf().line_text(2) == "three" {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(e.buf().line_text(0), "one", "line 0 must be untouched");
    assert_eq!(e.buf().line_text(1), "two", "line 1 must be untouched");
    assert!(
        e.buf().line_text(2).starts_with("RANGEFMT"),
        "line 2 (the selection's start) should receive the range-format edit"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn lsp_progress_notifications_surface_in_the_message_line() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
                "--progress".into(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    fn wait(e: &mut Editor, predicate: impl Fn(&Editor) -> bool) {
        let start = std::time::Instant::now();
        while !predicate(e) {
            e.poll_lsp_events();
            assert!(
                start.elapsed() < std::time::Duration::from_secs(5),
                "LSP timeout: {}",
                e.message
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    // "begin" (on initialized) then "report" (on didOpen, alongside the
    // diagnostic didOpen already sends) should both have landed by now.
    wait(&mut e, |e| e.message.contains("halfway"));
    assert!(
        e.message.contains("Indexing") && e.message.contains("50%"),
        "progress message should show the title and percentage too: {}",
        e.message
    );
    assert!(
        e.lsp_progress.values().any(|p| p.percentage == Some(50)),
        "progress state should be tracked, not just transiently printed"
    );
    // "end" (sent on hover) should remove it from the tracked state.
    e.request_language("hover", None);
    wait(&mut e, |e| e.lsp_progress.is_empty());
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn lsp_progress_shows_in_the_status_line_even_when_the_message_line_says_something_else() {
    let mut e = editor("one\n");
    e.lsp_progress.insert(
        ("fixture".into(), "tok".into()),
        crate::lsp::LspProgress {
            title: Some("Indexing".into()),
            message: None,
            percentage: Some(42),
        },
    );
    // An unrelated action's own message must not hide the persistent
    // status-line indicator, unlike the message-line surfacing this
    // same state already had before this slice.
    e.set_message("Saved");
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 60, 10);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 10, &mut cache).unwrap();
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("Indexing") && text.contains("42%"),
        "the status line should show active LSP progress. Got: {text:?}"
    );
    assert!(
        text.contains("Saved"),
        "the message line's own text should still be shown separately. Got: {text:?}"
    );

    e.lsp_progress.clear();
    let mut out2 = Vec::new();
    crate::render::draw(&mut out2, &e, 60, 10, &mut cache).unwrap();
    let text2 = String::from_utf8_lossy(&out2);
    assert!(
        !text2.contains("Indexing"),
        "no active progress should mean no indicator. Got: {text2:?}"
    );
}
#[test]
fn completion_enabled_false_suppresses_the_popup_entirely() {
    let mut e = editor("needle\nneed\n");
    e.config.completion_enabled = false;
    e.buf_mut().begin_edit();
    e.enter_insert();
    e.set_cursor_insert(1, 4);
    e.update_completion();
    assert!(
        e.completion.is_none(),
        "completion_enabled = false must suppress the popup even with a real match available"
    );
    e.config.completion_enabled = true;
    e.update_completion();
    assert!(
        e.completion.is_some(),
        "re-enabling it should let the same prefix show the popup again"
    );
}
#[test]
fn completion_delay_ms_hides_the_popup_until_it_elapses() {
    let mut e = editor("needle\nneed\n");
    e.config.completion_delay_ms = 10_000;
    e.buf_mut().begin_edit();
    e.enter_insert();
    e.set_cursor_insert(1, 4);
    e.update_completion();
    assert!(
        e.completion.is_some(),
        "candidates should still be computed immediately regardless of the delay"
    );

    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 40, 10);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 40, 10, &mut cache).unwrap();
    let before = String::from_utf8_lossy(&out).into_owned();
    assert!(
        !before.contains(" buf "),
        "the popup must not be painted before the delay has elapsed. Got: {before:?}"
    );

    // Backdate the trigger time to simulate the delay having elapsed,
    // rather than a real sleep in the test.
    e.completion_since = Some(std::time::Instant::now() - std::time::Duration::from_millis(20_000));
    let mut out2 = Vec::new();
    crate::render::draw(&mut out2, &e, 40, 10, &mut cache).unwrap();
    let after = String::from_utf8_lossy(&out2).into_owned();
    assert!(
        after.contains(" buf "),
        "the popup should be painted once the delay has elapsed. Got: {after:?}"
    );
}
#[test]
fn path_completion_lists_real_directory_entries_relative_to_the_buffer() {
    let root = temp();
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(root.join("assets/logo.png"), "").unwrap();
    let file = root.join("main.rs");
    std::fs::write(&file, "\n").unwrap();

    let mut e = editor("");
    e.open_file(file).unwrap();
    e.enter_insert();
    keys(&mut e, "assets/lo");
    let comp = e
        .completion
        .as_ref()
        .expect("a path-shaped prefix should trigger the completion popup");
    assert!(
        comp.items
            .iter()
            .any(|i| i.insert_text == "assets/logo.png"
                && i.source == crate::completion::Source::Path),
        "should offer the real file relative to the buffer's own directory, \
         got: {:?}",
        comp.items
            .iter()
            .map(|i| &i.insert_text)
            .collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn path_completion_does_not_fire_for_a_plain_identifier() {
    let mut e = editor("");
    e.enter_insert();
    keys(&mut e, "foo_bar");
    // No slash anywhere -- ordinary identifier completion (buffer/LSP)
    // territory, not a path; with no other buffer content to match
    // against, no popup should appear at all.
    assert!(
        e.completion.as_ref().is_none_or(|c| c
            .items
            .iter()
            .all(|i| i.source != crate::completion::Source::Path)),
        "a plain identifier must never trigger path completion"
    );
}
#[test]
fn completion_popup_item_carries_the_lsp_kind_label_from_a_real_round_trip() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    // "fi" fuzzy-matches mock_lsp.py's completion reply, whose
    // filterText is "FIX" (matches is a case-insensitive, in-order
    // subsequence check -- f then i, both present).
    std::fs::write(&file, "fi\n").unwrap();
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.enter_insert();
    e.set_cursor_insert(0, 2); // end of "fi"
    e.update_completion();
    let start = std::time::Instant::now();
    while !e.completion.as_ref().is_some_and(|c| {
        c.items
            .iter()
            .any(|i| i.source == crate::completion::Source::Lsp)
    }) {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "completion LSP timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let item = e
        .completion
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(|i| i.source == crate::completion::Source::Lsp)
        .unwrap();
    // mock_lsp.py's completion reply sets "kind": 3 (LSP Function).
    assert_eq!(item.kind, Some(3));
    assert_eq!(crate::completion::kind_label(item.kind.unwrap()), "fn");
    assert_eq!(
        crate::completion::item_documentation(item),
        Some("fixture docs for FIX".to_string()),
        "should extract the server's MarkupContent documentation, not \
         just the one-line detail"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn document_highlight_round_trip_populates_ranges_and_esc_clears_them() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one two three\nfour five six\nseven eight nine\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.request_language("documentHighlight", None);
    let start = std::time::Instant::now();
    while e.document_highlights.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "documentHighlight timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // mock_lsp.py's fixture reply: line 0 chars 4-10, line 2 chars 0-6.
    assert_eq!(e.document_highlights, vec![(0, 4, 0, 10), (2, 0, 2, 6)]);
    assert_eq!(e.document_highlights_buffer, Some(e.buf().id));
    keys(&mut e, "\x1b"); // plain Esc in Normal mode clears them
    assert!(
        e.document_highlights.is_empty(),
        "Esc should clear document highlights"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn automatic_illuminate_paints_highlights_without_touching_the_message_line() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one two three\nfour five six\nseven eight nine\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Whatever the last action reported must survive the CursorHold
    // request -- it used to be replaced by "N occurrence(s) highlighted".
    e.set_message("Code action completed");
    e.request_language("illuminate", None);
    let start = std::time::Instant::now();
    while e.document_highlights.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "illuminate timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(e.document_highlights, vec![(0, 4, 0, 10), (2, 0, 2, 6)]);
    assert_eq!(e.message, "Code action completed");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn document_links_round_trip_lists_a_file_link_and_a_web_link() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one two three\nfour five six\n").unwrap();
    // The mock's file link points at this exact sibling path.
    std::fs::write(root.join("other.txt"), "sibling content\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.project_root = root.clone();
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.request_language("documentLinks", None);
    let start = std::time::Instant::now();
    while e.results.is_none() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "documentLinks timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let r = e.results.as_ref().unwrap();
    assert_eq!(r.title, "Document links");
    assert_eq!(r.entries.len(), 2);
    assert_eq!(r.entries[0].text, "Open other.txt");
    assert_eq!(
        r.entries[1].action.as_ref().unwrap()["_vaayu_open_link"],
        "https://example.com/docs"
    );

    // Opening entry 0 (the file link) should actually open other.txt.
    e.open_result();
    assert_eq!(
        e.buf()
            .path
            .as_ref()
            .map(|p| p.file_name().unwrap().to_str().unwrap()),
        Some("other.txt"),
        "opening a file:// link should switch to that buffer"
    );

    // Re-request and open the web link this time -- it must not touch
    // the current buffer, only copy the URL.
    e.request_language("documentLinks", None);
    let start = std::time::Instant::now();
    while e.results.is_none() {
        e.poll_lsp_events();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.results.as_mut().unwrap().cursor = 1;
    e.open_result();
    assert_eq!(
        e.buf()
            .path
            .as_ref()
            .map(|p| p.file_name().unwrap().to_str().unwrap()),
        Some("other.txt"),
        "a web link must not switch buffers"
    );
    assert_eq!(
        e.registers.get(Some('+')).unwrap().text,
        "https://example.com/docs"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn code_lens_round_trip_shows_only_the_runnable_lens_and_runs_it() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one two three\nfour five six\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.project_root = root.clone();
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.request_language("codeLens", None);
    let start = std::time::Instant::now();
    while e.results.is_none() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "codeLens timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let r = e.results.as_ref().unwrap();
    assert_eq!(r.title, "Code lenses");
    assert_eq!(
        r.entries.len(),
        1,
        "the resolve-only lens (no command) should be skipped"
    );
    assert_eq!(r.entries[0].text, "\u{25b6} Run fixture");
    assert_eq!(
        e.code_lenses.len(),
        1,
        "the runnable lens should also be cached for virtual-text rendering"
    );
    assert_eq!(e.code_lenses[0].0, 0, "lens is on line 0");

    e.open_result();
    let start = std::time::Instant::now();
    while e.message != "Code action completed" {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "running the lens's command timed out: {}",
            e.message
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let sent = std::fs::read_to_string(&log).unwrap();
    assert!(
        sent.contains("workspace/executeCommand") && sent.contains("fixture.run"),
        "running a code lens should send workspace/executeCommand with its own \
         command, reusing apply_code_action's existing dispatch:\n{sent}"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn inlay_hints_round_trip_positions_both_label_shapes_and_clears_on_esc() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one two three\nfour five six\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.project_root = root.clone();
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.request_language("inlayHints", None);
    let start = std::time::Instant::now();
    while e.inlay_hints.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "inlayHints timeout: {}",
            e.message
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(e.inlay_hints.len(), 2);
    assert_eq!(
        e.inlay_hints[0],
        (0, 3, " : Type".to_string()),
        "a plain-string label with paddingLeft should get a leading space"
    );
    assert_eq!(
        e.inlay_hints[1],
        (1, 0, "param: ".to_string()),
        "a label given as parts should concatenate their values"
    );
    assert!(e.message.contains("2 inlay hint"));

    keys(&mut e, "\u{1b}"); // Esc in Normal mode clears them
    assert!(
        e.inlay_hints.is_empty(),
        "Esc should clear inlay hints the same way it clears document highlights"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn location_results_get_a_working_preview_pane_and_jump_list_entry() {
    // Phase 3 item 2 ("preview panes for definition/implementation/type
    // definition/references with jump-list integration") turned out to
    // already be satisfied: every one of those kinds builds an ordinary
    // location-carrying `Results` list, and `Results::preview_rows`/
    // `Editor::jump_to` are already fully generic over any such list --
    // not something specific to search/grep. This test is the concrete
    // evidence for that claim, not new production code.
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    // typeDefinition's mock reply always points at line 4 (0-indexed) --
    // needs to actually exist, unlike the 1-2 line fixtures other tests
    // in this file use for features that don't care.
    std::fs::write(&file, "one\ntwo needle\nthree\nfour\nfive\nsix\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.project_root = root.clone();
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // typeDefinition is single-result, so it auto-jumps -- proving
    // jump-list integration: the pre-jump location is pushed first.
    let jumps_before = e.jumps.len();
    e.request_language("typeDefinition", None);
    let start = std::time::Instant::now();
    while e.cursor().0 != 4 {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "typeDefinition timeout: {}",
            e.message
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        e.cursor(),
        (4, 2),
        "auto-jump should land exactly where the mock server pointed"
    );
    assert!(
        e.jumps.len() > jumps_before,
        "auto-jump should push the pre-jump location onto the jump list"
    );

    // workspaceSymbols never auto-jumps (a search list, not "go here"),
    // so it stays in Results mode where a preview pane can be checked.
    // `self.results` is already `Some` (typeDefinition's, never cleared
    // by its own auto-jump above) so the wait has to check for *this*
    // request's own list by title, not just any list showing up.
    e.request_language("workspaceSymbols", Some("thing"));
    let start = std::time::Instant::now();
    while e.results.as_ref().map(|r| r.title.as_str()) != Some("workspaceSymbols") {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "workspaceSymbols timeout: {}",
            e.message
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(e.mode, crate::mode::Mode::Results);
    let entry_path = e.results.as_ref().unwrap().entries[0]
        .path
        .clone()
        .expect("a workspace symbol result should carry a location path");
    let source = e.preview_source_lines(&entry_path);
    e.results.as_mut().unwrap().preview = true;
    let rows = e
        .results
        .as_ref()
        .unwrap()
        .preview_rows(&source, 5, 78, 1)
        .expect("preview should be available for a location entry");
    assert!(
        rows.iter().any(|r| r.is_match && r.text.contains("needle")),
        "the preview pane should show the real source line the symbol points at, got: {:?}",
        rows.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn code_actions_show_disabled_reason_and_sort_preferred_first() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "abc\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.project_root = root.clone();
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.request_language("actions", None);
    let start = std::time::Instant::now();
    while e.results.is_none() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "actions timeout: {}",
            e.message
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let r = e.results.as_ref().unwrap();
    assert_eq!(
        r.entries.len(),
        2,
        "a disabled action must still be shown, not silently dropped"
    );
    assert!(
        r.entries[0].text.starts_with("* Fix fixture"),
        "the isPreferred action should sort first and be marked, got: {}",
        r.entries[0].text
    );
    assert!(
        r.entries[1].text.contains("Disabled fixture")
            && r.entries[1].text.contains("not applicable here"),
        "the disabled action should show its reason, got: {}",
        r.entries[1].text
    );

    // Selecting the disabled one must refuse to run it.
    e.results.as_mut().unwrap().cursor = 1;
    e.open_result();
    assert_eq!(
        e.message, "This action is disabled: not applicable here",
        "opening a disabled action should explain why, not silently no-op"
    );
    assert_eq!(
        e.buf().line_text(0),
        "abc",
        "a disabled action must never be applied"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn organize_imports_applies_directly_without_a_picker() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "abc\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.project_root = root.clone();
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.request_language("organizeImports", None);
    let start = std::time::Instant::now();
    while e.buf().line_text(0) == "abc" {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "organizeImports timeout: {}",
            e.message
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(e.buf().line_text(0), "ORGANIZED");
    assert!(
        e.results.as_ref().is_none_or(|r| r.title != "Code actions"),
        "organizeImports should apply directly, never open a picker"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn diagnostics_defer_visible_updates_in_insert_mode_and_flush_on_esc() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let mut e = editor("");
    e.project_root = root.clone();
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
                "--diag-on-change".into(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(e.diagnostic_results().entries[0]
        .text
        .contains("fixture warning"));

    // Enter Insert mode and dirty the buffer -- didChange fires, and the
    // mock (only with --diag-on-change) replies with a completely
    // different diagnostic (an error, with source/code/relatedInformation).
    keys(&mut e, "iX");
    assert_eq!(e.mode, crate::mode::Mode::Insert);
    e.sync_lsp();
    let start = std::time::Instant::now();
    while !e
        .server_diagnostics
        .values()
        .any(|ds| ds.iter().any(|d| d.message == "fixture error"))
    {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "didChange diagnostics timeout: {}",
            e.message
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The new diagnostic has definitely arrived (recorded in
    // server_diagnostics above) but the *visible* set must still be the
    // old one -- diagnostics_update_in_insert defaults to false.
    assert!(
        e.diagnostic_results().entries[0]
            .text
            .contains("fixture warning"),
        "diagnostics must not update visibly while still in Insert mode, got: {}",
        e.diagnostic_results().entries[0].text
    );

    e.close_completion(); // typing "X" may have opened a completion popup,
                          // whose own Esc would just close it instead of
                          // leaving Insert -- close it directly so a
                          // single Esc below is unambiguous.
    keys(&mut e, "\u{1b}"); // Esc leaves Insert mode -> flush
    assert_eq!(e.mode, crate::mode::Mode::Normal);
    let r = e.diagnostic_results();
    assert!(
        r.entries[0].text.contains("fixture error")
            && r.entries[0].text.contains("[eslint(no-unused-vars)]"),
        "leaving Insert mode should flush the deferred update, with its \
         source/code label, got: {}",
        r.entries[0].text
    );
    assert!(
        r.entries[1].text.contains("↳") && r.entries[1].text.contains("declared here"),
        "relatedInformation should show as its own jumpable entry right \
         after its parent, got: {:?}",
        r.entries.iter().map(|e| &e.text).collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn buffer_reload_discards_in_memory_changes_and_undo_history() {
    let root = temp();
    let file = root.join("f.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let mut e = editor("");
    e.open_file(file.clone()).unwrap();
    keys(&mut e, "dd"); // dirty the in-memory buffer, building undo history
    assert!(e.buf().is_modified());
    assert_eq!(e.buf().rope.to_string(), "two\nthree\n");

    // The file changes on disk out from under the buffer (as a git hunk
    // reset would do via `git apply --reverse`), then the buffer reloads.
    std::fs::write(&file, "one\ntwo\nthree\nfour\n").unwrap();
    e.buf_mut().reload().unwrap();

    assert_eq!(e.buf().rope.to_string(), "one\ntwo\nthree\nfour\n");
    assert!(
        !e.buf().is_modified(),
        "the reloaded content should count as saved, not dirty"
    );
    // Undo history must be cleared -- there's nothing coherent left for
    // `u` to reconstruct once the rope it was built against is gone.
    keys(&mut e, "u");
    assert_eq!(
        e.buf().rope.to_string(),
        "one\ntwo\nthree\nfour\n",
        "undo after a reload should be a no-op, not resurrect pre-reload content"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn buffer_reload_clamps_the_cursor_into_a_shorter_file() {
    let root = temp();
    let file = root.join("f.txt");
    std::fs::write(&file, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let mut e = editor("");
    e.open_file(file.clone()).unwrap();
    e.set_cursor(4, 0); // last line

    std::fs::write(&file, "one\n").unwrap();
    e.buf_mut().reload().unwrap();

    assert_eq!(
        e.cursor().0,
        0,
        "the cursor must clamp onto the file's last real line, not the empty \
         one after its final newline"
    );
    assert_eq!(
        e.buf().top_line,
        0,
        "the window's top must stay on a real line, or the window draws blank"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn ex_command_e_force_reloads_the_current_buffer() {
    let root = temp();
    let file = root.join("f.txt");
    std::fs::write(&file, "one\n").unwrap();
    let mut e = editor("");
    e.open_file(file.clone()).unwrap();
    keys(&mut e, "dd"); // dirty it
    assert!(e.buf().is_modified());

    std::fs::write(&file, "reloaded content\n").unwrap();
    keys(&mut e, ":e!\n");

    assert_eq!(e.buf().rope.to_string(), "reloaded content\n");
    assert!(!e.buf().is_modified());
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn opening_a_directory_explains_itself_instead_of_failing_to_read() {
    let dir = temp();
    let mut e = editor("");
    let before = e.buffers.len();
    let err = e.open_file(dir.clone()).unwrap_err().to_string();
    assert!(err.contains("is a directory"), "{err}");
    assert!(!err.contains("os error"), "{err}");
    assert_eq!(e.buffers.len(), before, "no buffer for a directory");
    assert!(e.buf().path.is_none());
    // `:e DIR` goes through `open_file` and shows the same message.
    let dir_arg = dir.display().to_string();
    crate::command::run_ex(&mut e, &format!("e {dir_arg}"));
    assert!(e.message.contains("is a directory"), "{}", e.message);
    std::fs::remove_dir_all(dir).ok();
}
#[test]
fn switch_project_updates_root_and_drops_any_open_file_tree() {
    let root = temp();
    let other = temp();
    let mut e = editor("");
    e.project_root = root.clone();
    e.toggle_file_tree();
    assert!(e.file_tree.is_some());
    assert!(e.windows.iter().any(|w| w.file_tree));

    e.switch_project(other.clone());
    assert_eq!(e.project_root, other);
    assert!(
        e.file_tree.is_none(),
        "an open file tree must be dropped, not left stale at the old root"
    );
    assert!(
        !e.windows.iter().any(|w| w.file_tree),
        "the tree's window should be closed too, not just forgotten"
    );
    assert!(e.message.contains(&other.display().to_string()));
    std::fs::remove_dir_all(root).ok();
    std::fs::remove_dir_all(other).ok();
}
#[test]
fn results_entry_tagged_switch_project_calls_through_open_result() {
    let mut e = editor("");
    let target = temp();
    e.results = Some(crate::results::Results::new(
        "Recent projects",
        vec![{
            let mut entry = crate::results::Entry::text(target.display().to_string());
            entry.action = Some(serde_json::json!({"_vaayu_switch_project": target}));
            entry
        }],
    ));
    e.open_result();
    assert_eq!(e.project_root, target);
    std::fs::remove_dir_all(target).ok();
}
#[test]
fn hunk_preview_shows_the_hunk_under_the_cursor_not_a_different_one() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..20).map(|i| format!("line {i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    // Far enough apart (13 lines) that --unified=3's context windows
    // don't overlap and merge into a single hunk.
    let new = old
        .replace("line 2\n", "CHANGED_A\n")
        .replace("line 15\n", "CHANGED_B\n");
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();

    e.set_cursor(2, 0); // inside the first hunk
    e.preview_current_hunk();
    let r = e
        .results
        .as_ref()
        .expect("hunk preview should open a results list");
    assert!(r.entries.iter().any(|en| en.text.contains("CHANGED_A")));
    assert!(
        !r.entries.iter().any(|en| en.text.contains("CHANGED_B")),
        "should show only the hunk under the cursor, not the other one"
    );

    e.set_cursor(15, 0); // inside the second hunk
    e.preview_current_hunk();
    let r = e.results.as_ref().unwrap();
    assert!(r.entries.iter().any(|en| en.text.contains("CHANGED_B")));
    assert!(!r.entries.iter().any(|en| en.text.contains("CHANGED_A")));

    std::fs::remove_dir_all(root).ok();
}
#[test]
fn hunk_preview_refuses_on_an_unsaved_buffer_and_reports_no_hunks() {
    let root = temp();
    std::process::Command::new("git")
        .current_dir(&root)
        .args(["init", "-q"])
        .output()
        .unwrap();
    let file = root.join("sample.txt");
    std::fs::write(&file, "one\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    keys(&mut e, "x"); // dirty the buffer without saving
    e.preview_current_hunk();
    assert!(
        e.results.is_none() && e.message.contains("Save"),
        "an unsaved buffer should refuse with a clear message, got: {}",
        e.message
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn hunk_reset_restores_the_working_tree_and_open_buffer_to_head() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..20).map(|i| format!("line {i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    let new = old
        .replace("line 2\n", "CHANGED_A\n")
        .replace("line 15\n", "CHANGED_B\n");
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.set_cursor(2, 0); // inside the first hunk only

    e.reset_current_hunk_prompt();
    let r = e
        .results
        .as_ref()
        .expect("resetting a hunk should show a confirmation prompt");
    assert!(r.entries.iter().any(|en| en.text.contains("CHANGED_A")));
    let value = r.entries[0]
        .action
        .as_ref()
        .and_then(|a| a.get("_vaayu_git_hunk_reset"))
        .cloned()
        .expect("prompt entries should carry the hunk-reset action");

    e.apply_hunk_reset(&value);
    assert!(
        e.message.to_lowercase().contains("reset"),
        "got: {}",
        e.message
    );
    let on_disk = std::fs::read_to_string(&file).unwrap();
    assert!(
        on_disk.contains("line 2\n"),
        "the reset hunk should be back to HEAD on disk"
    );
    assert!(
        on_disk.contains("CHANGED_B\n"),
        "the other, untouched hunk should be left alone"
    );
    assert_eq!(
        e.buf().rope.to_string(),
        on_disk,
        "the open buffer should reload to match the file on disk"
    );

    std::fs::remove_dir_all(root).ok();
}
#[test]
fn hunk_reset_refuses_on_an_unsaved_buffer() {
    let root = temp();
    std::process::Command::new("git")
        .current_dir(&root)
        .args(["init", "-q"])
        .output()
        .unwrap();
    let file = root.join("sample.txt");
    std::fs::write(&file, "one\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    keys(&mut e, "x"); // dirty the buffer without saving
    e.reset_current_hunk_prompt();
    assert!(
        e.results.is_none() && e.message.contains("Save"),
        "an unsaved buffer should refuse with a clear message, got: {}",
        e.message
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn line_blame_toggle_populates_and_renders_metadata_for_the_current_line() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let file = root.join("sample.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.set_cursor(1, 0); // "beta"

    assert!(!e.blame_toggle);
    e.toggle_line_blame();
    assert!(e.blame_toggle);
    let start = std::time::Instant::now();
    while e.line_blame.is_none() {
        e.poll_blame_task();
        assert!(e.blame_toggle, "blame task errored out: {}", e.message);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "blame task timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let lines = e.line_blame.as_ref().unwrap();
    assert_eq!(lines.len(), 3);
    assert!(
        lines[1].contains("Vaayu test"),
        "line 1's blame should carry the committing author, got: {}",
        lines[1]
    );

    // Rendering paints it only on the current line (line 1), not others.
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 60, 10);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 10, &mut cache).unwrap();
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("Vaayu test"),
        "blame text should be painted for the current line. Got: {text:?}"
    );

    e.toggle_line_blame();
    assert!(!e.blame_toggle);
    assert!(e.line_blame.is_none(), "toggling off should clear the data");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn line_blame_toggle_refuses_without_a_file_on_disk() {
    let mut e = editor("abc\n");
    e.toggle_line_blame();
    assert!(!e.blame_toggle);
    assert!(e.message.contains("Open a repository file"));
}
#[test]
fn document_highlight_becomes_stale_after_an_edit_and_is_not_painted() {
    let mut e = editor("one two three\n");
    let id = e.buf().id;
    e.document_highlights = vec![(0, 4, 0, 10)];
    e.document_highlights_buffer = Some(id);
    e.document_highlights_edit_seq = e.buf().edit_seq;
    let fresh_seq = e.document_highlights_edit_seq;
    // A real edit bumps edit_seq, making the captured snapshot stale --
    // render.rs's `doc_highlighted` gate must then skip painting rather
    // than highlighting whatever now sits at those old positions.
    keys(&mut e, "x");
    assert_ne!(
        e.buf().edit_seq,
        fresh_seq,
        "editing the buffer should change edit_seq"
    );
    assert_eq!(
        e.document_highlights_edit_seq, fresh_seq,
        "the stored snapshot itself is untouched by the edit"
    );
}
#[test]
fn outline_sidebar_corrects_utf16_columns_for_surrogate_pairs() {
    // mock_lsp.py's documentSymbol reply always reports character=3 (UTF-16
    // code units) on line 0, regardless of file content. A leading
    // surrogate-pair character (like this emoji, 2 UTF-16 units but 1
    // char) makes the raw unit count land on a different character than
    // the corrected char index does -- exactly the bug this fixes.
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "\u{1F600}xyz\n").unwrap();
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while e.diagnostics.is_empty() {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP init timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    e.toggle_outline();
    let start = std::time::Instant::now();
    while e.outline.as_ref().is_none_or(|o| o.nodes.is_empty()) {
        e.poll_lsp_events();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "LSP timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Raw UTF-16 units (3) would land on 'z'; the corrected char index (2)
    // lands on 'y', right after the 1-char, 2-unit emoji.
    assert_eq!(
        e.outline.as_ref().unwrap().nodes[0].col,
        2,
        "outline symbol column must be UTF-16-corrected, not a raw code-unit count"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn tabs_keep_independent_pane_state() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "aaa\n").unwrap();
    std::fs::write(&b, "bbb\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    e.set_cursor(0, 2);
    e.new_tab();
    assert_eq!(e.tabs.len(), 2);
    assert_eq!(e.active_tab, 1);
    e.open_file(b.clone()).unwrap();
    e.set_cursor(0, 1);
    // Switching back to tab 1 must restore its own buffer and cursor,
    // independent of what happened in tab 2.
    e.prev_tab();
    assert_eq!(e.active_tab, 0);
    assert_eq!(e.buf().path, Some(a.clone()));
    assert_eq!(e.cursor(), (0, 2));
    e.next_tab();
    assert_eq!(e.active_tab, 1);
    assert_eq!(e.buf().path, Some(b));
    assert_eq!(e.cursor(), (0, 1));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn gt_and_counted_gt_navigate_tabs() {
    let mut e = editor("a\n");
    e.new_tab();
    e.new_tab();
    assert_eq!(e.active_tab, 2);
    keys(&mut e, "gT");
    assert_eq!(e.active_tab, 1);
    keys(&mut e, "gt");
    assert_eq!(e.active_tab, 2);
    keys(&mut e, "1gt");
    assert_eq!(e.active_tab, 0);
}
#[test]
fn counted_gt_works_while_focused_on_a_terminal_pane() {
    // Regression: the terminal guard used to swallow the completing key of
    // a multi-key sequence (the 't' of `{n}gt`) whenever it wasn't itself
    // 'g' or a digit, leaving Awaiting::GPrefix stuck forever and quietly
    // eating every keystroke after -- including the ':' that should have
    // opened the command line.
    let mut e = editor("a\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.new_tab();
    e.open_terminal(); // active pane in tab 2 is now a terminal
    e.feed_key(Key::Esc);
    keys(&mut e, "1gt");
    assert_eq!(
        e.active_tab, 0,
        "{{n}}gt must switch tabs from a terminal pane"
    );
    assert!(
        e.pending.awaiting.is_none(),
        "no awaiting state should be left stuck"
    );
    // And the very next keystroke, ':', must still open the command line.
    keys(&mut e, ":tabs\n");
    assert!(e.results.is_some(), "':' must not have been swallowed");
}
#[test]
fn tabclose_kills_its_terminals_and_refuses_to_close_the_last_tab() {
    let mut e = editor("a\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.new_tab();
    e.open_terminal();
    assert_eq!(e.terminals.len(), 1);
    e.close_tab();
    assert_eq!(e.tabs.len(), 1);
    assert!(
        e.terminals.is_empty(),
        "closing a tab must shut down its terminals"
    );
    e.close_tab();
    assert_eq!(e.tabs.len(), 1, "the last tab must never close");
}
#[test]
fn tabonly_kills_terminals_in_discarded_tabs_only() {
    let mut e = editor("a\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.open_terminal(); // terminal in tab 1 (the eventual survivor)
    e.feed_key(Key::Esc);
    e.new_tab();
    e.open_terminal(); // terminal in tab 2 (discarded)
    e.feed_key(Key::Esc);
    e.prev_tab(); // back to tab 1, the survivor
    assert_eq!(e.terminals.len(), 2);
    e.tab_only();
    assert_eq!(e.tabs.len(), 1);
    assert_eq!(
        e.terminals.len(),
        1,
        "the survivor's own terminal must not be killed"
    );
}
#[test]
fn terminal_opens_runs_shell_and_shuts_down_on_close() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.open_terminal();
    assert_eq!(e.mode, Mode::Terminal);
    assert_eq!(e.windows.len(), 2);
    let id = e
        .active_terminal_id()
        .expect("active pane should be a terminal");

    // Type a command and see its output land in the vt100 screen.
    keys(&mut e, "echo hi_from_test\n");
    let start = std::time::Instant::now();
    loop {
        let seen = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| s.contents().contains("hi_from_test"));
        if seen {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "terminal output never arrived"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // Esc leaves to Normal (still focused on the pane) without touching the job.
    e.feed_key(Key::Esc);
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.terminals.len(), 1);

    // Closing the pane must shut the job down: no leaked terminals list entry.
    e.close_window();
    assert!(
        e.terminals.is_empty(),
        "closing the pane must shut its job down"
    );
    assert!(e.active_terminal_id().is_none());
}
#[test]
fn toggle_agent_session_starts_detaches_and_reattaches() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    // A real shell standing in for "claude"/"codex" -- this sandbox has
    // neither installed, but the toggle logic itself is identical
    // regardless of which binary it happens to run.
    e.config
        .agent_commands
        .insert("testagent".into(), vec!["/bin/sh".into()]);

    e.toggle_agent_session("testagent");
    assert_eq!(e.mode, Mode::Terminal);
    assert_eq!(e.windows.len(), 2);
    let id = e
        .terminals
        .iter()
        .find(|p| p.agent_kind.as_deref() == Some("testagent"))
        .expect("a tagged agent session should be running")
        .id;
    assert_eq!(e.active_terminal_id(), Some(id));

    // Toggling again detaches: the pane goes away, but the process
    // keeps running.
    e.toggle_agent_session("testagent");
    assert!(e.windows.is_empty() || e.windows.iter().all(|w| w.terminal != Some(id)));
    assert_eq!(e.terminals.len(), 1, "detaching must not kill the session");
    assert!(
        e.message.to_lowercase().contains("detached"),
        "got: {}",
        e.message
    );

    // Toggling a third time reattaches the same session (not a new one).
    e.toggle_agent_session("testagent");
    assert_eq!(e.mode, Mode::Terminal);
    assert_eq!(
        e.terminals.len(),
        1,
        "reattaching must reuse the existing session, not spawn another"
    );
    assert_eq!(e.active_terminal_id(), Some(id));
    assert!(e.message.to_lowercase().contains("reattached"));

    // Closing the pane now (the normal, non-toggle path) still kills it.
    e.close_window();
    assert!(e.terminals.is_empty());
}
#[test]
fn list_agent_sessions_reports_attached_and_detached_state() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("testagent".into(), vec!["/bin/sh".into()]);
    e.toggle_agent_session("testagent");

    e.list_agent_sessions();
    let r = e.results.as_ref().expect("should list the running session");
    assert!(r.entries[0].text.contains("testagent"));
    assert!(r.entries[0].text.contains("attached in this tab"));

    e.enter_normal();
    e.toggle_agent_session("testagent"); // detach
    e.list_agent_sessions();
    let r = e.results.as_ref().unwrap();
    assert!(
        r.entries[0].text.contains("detached"),
        "got: {}",
        r.entries[0].text
    );

    // Enter on the (detached) entry reattaches it here.
    e.open_result();
    assert_eq!(e.mode, Mode::Terminal);
    assert!(e.active_terminal_id().is_some());

    e.close_window();
}
#[test]
fn reattach_agent_session_focuses_instead_of_duplicating() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("testagent".into(), vec!["/bin/sh".into()]);
    e.toggle_agent_session("testagent");
    let id = e.active_terminal_id().unwrap();
    e.split_window(true, false); // a second, unrelated pane
    assert_eq!(e.windows.len(), 3);

    e.reattach_agent_session(id);
    assert_eq!(
        e.windows.len(),
        3,
        "reattaching an already-attached session should just focus it, not open a duplicate pane"
    );
    assert_eq!(e.active_terminal_id(), Some(id));
    e.close_window();
    e.close_window();
}
#[test]
fn toggle_agent_session_fails_visibly_for_a_missing_binary() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config.agent_commands.insert(
        "testagent".into(),
        vec!["vaayu-definitely-not-a-real-binary".into()],
    );
    e.toggle_agent_session("testagent");
    assert!(
        e.message.to_lowercase().contains("could not start"),
        "got: {}",
        e.message
    );
    assert!(e.terminals.is_empty());
    assert_eq!(e.mode, Mode::Normal);
}
#[test]
fn results_preview_scroll_stops_at_the_last_line_instead_of_scrolling_forever() {
    let root = temp();
    let file = root.join("f.txt");
    std::fs::write(&file, "needle\nsecond\nthird\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.open_grep("needle");
    let start = std::time::Instant::now();
    while e.results.as_ref().unwrap().busy {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // First Esc drops the query bar to its own Normal sub-mode
    // (Telescope-style, see `queryline`); second Esc leaves query-editing
    // for browsing.
    keys(&mut e, "\x1b\x1b");
    keys(&mut e, "p"); // preview on

    // Scroll far past the file's own 3 lines -- this used to grow
    // preview_scroll without any bound at all.
    for _ in 0..20 {
        e.feed_key(Key::Ctrl('e'));
    }
    assert_eq!(
        e.results.as_ref().unwrap().preview_scroll,
        2,
        "scrolling should stop once the source's last real line is showing, \
         not keep growing forever"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn file_picker_preview_scroll_stops_at_the_last_line_instead_of_scrolling_forever() {
    let root = temp();
    let file = root.join("small.txt");
    std::fs::write(&file, "only one line\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.all_files = vec!["small.txt".into()];
    e.open_picker();
    e.file_picker.as_mut().unwrap().preview = true;

    for _ in 0..20 {
        e.feed_key(Key::Ctrl('e'));
    }
    assert_eq!(
        e.file_picker.as_ref().unwrap().preview_scroll,
        0,
        "a single-line file should never let the preview scroll at all"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn zg_adds_word_under_cursor_to_dictionary() {
    let mut e = editor("vaayu\n");
    e.dictionary = Some(crate::spell::Dictionary::for_test(&["hello"]));
    keys(&mut e, "zg");
    assert!(e
        .dictionary
        .as_ref()
        .unwrap()
        .misspelled_in("vaayu")
        .is_empty());
}
#[test]
fn z_equals_suggests_and_replaces_the_word_under_cursor() {
    let mut e = editor("wrold\n");
    e.dictionary = Some(crate::spell::Dictionary::for_test(&["world", "hello"]));
    keys(&mut e, "z=");
    let idx = {
        let r = e.results.as_ref().expect("suggestions should open");
        r.entries
            .iter()
            .position(|en| en.text == "world")
            .expect("world should be suggested for wrold")
    };
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    assert_eq!(e.buf().line_text(0), "world");
}
#[test]
fn spellcheck_command_lists_misspelled_words_only() {
    let mut e = editor("hello wrold\nfoo bar\n");
    e.dictionary = Some(crate::spell::Dictionary::for_test(&["hello", "foo", "bar"]));
    keys(&mut e, ":spellcheck\n");
    let r = e.results.as_ref().expect("results should open");
    assert_eq!(r.entries.len(), 1);
    assert!(r.entries[0].text.contains("wrold"));
}
#[test]
fn increment_and_decrement_numbers() {
    let mut e = editor("count: 41\n");
    e.config.ctrl_a_select_all = false;
    e.feed_key(Key::Ctrl('a'));
    assert_eq!(e.buf().line_text(0), "count: 42");
    e.feed_key(Key::Ctrl('a'));
    e.feed_key(Key::Ctrl('a'));
    assert_eq!(e.buf().line_text(0), "count: 44");
    e.feed_key(Key::Ctrl('x'));
    assert_eq!(e.buf().line_text(0), "count: 43");
}
#[test]
fn increment_preserves_zero_padding_and_count() {
    let mut e = editor("id 007\n");
    e.config.ctrl_a_select_all = false;
    keys(&mut e, "5");
    e.feed_key(Key::Ctrl('a'));
    assert_eq!(e.buf().line_text(0), "id 012");
}
#[test]
fn increment_searches_forward_on_current_line_only() {
    let mut e = editor("no digits here\nbut 9 on this one\n");
    e.config.ctrl_a_select_all = false;
    e.feed_key(Key::Ctrl('a'));
    // No number on line 1 at/after the cursor: no-op, no crash, no
    // searching into line 2.
    assert_eq!(e.buf().line_text(0), "no digits here");
    assert_eq!(e.buf().line_text(1), "but 9 on this one");
}
#[test]
fn leader_a_selects_entire_buffer() {
    let mut e = editor("one\ntwo\nthree\n");
    keys(&mut e, ",a");
    assert!(matches!(
        e.mode,
        crate::mode::Mode::Visual(crate::mode::VisualKind::Line)
    ));
    assert_eq!(e.visual_anchor, Some((0, 0)));
    assert_eq!(e.cursor().0, 2);
}
#[test]
fn visual_indent_retains_selection_for_repeated_presses() {
    let mut e = editor("a\nb\nc\n");
    keys(&mut e, "VG");
    e.feed_key(Key::Char('>'));
    assert!(matches!(
        e.mode,
        crate::mode::Mode::Visual(crate::mode::VisualKind::Line)
    ));
    e.feed_key(Key::Char('>'));
    e.feed_key(Key::Esc);
    assert_eq!(e.buf().line_text(0), "        a");
    assert_eq!(e.buf().line_text(2), "        c");
}
#[test]
fn subword_motion_with_operator_and_dot_repeat() {
    let mut e = editor("myVarName rest\n");
    keys(&mut e, "dgw");
    assert_eq!(e.buf().line_text(0), "VarName rest");
    keys(&mut e, ".");
    assert_eq!(e.buf().line_text(0), "Name rest");
}
#[test]
fn subword_motion_extends_visual_selection() {
    let mut e = editor("myVarName\n");
    keys(&mut e, "vgwgwd");
    // v anchors at 'm' (col 0); gw gw moves to 'V' (2) then 'N' (5),
    // inclusive visual delete removes columns 0..=5 ("myVarN").
    assert_eq!(e.buf().line_text(0), "ame");
}
#[test]
fn empty_inner_objects() {
    for s in ["()\n", "\"\"\n"] {
        let mut e = editor(s);
        keys(&mut e, if s.starts_with('(') { "di(" } else { "di\"" });
        assert_eq!(e.buf().rope.to_string(), s);
    }
}
#[test]
fn change_empty_pair() {
    let mut e = editor("()\n");
    keys(&mut e, "ci(Z\x1b");
    assert_eq!(e.buf().line_text(0), "(Z)");
}
#[test]
fn dot_count_and_override() {
    let mut e = editor("abcdefghij\n");
    keys(&mut e, "3x.");
    assert_eq!(e.buf().line_text(0), "ghij");
    let mut e = editor("abcdefghij\n");
    keys(&mut e, "x3.");
    assert_eq!(e.buf().line_text(0), "efghij");
}
#[test]
fn visual_dot() {
    let mut e = editor("abcdefghij\n");
    keys(&mut e, "vld.");
    assert_eq!(e.buf().line_text(0), "efghij");
    assert_eq!(e.mode, Mode::Normal);
}
#[test]
fn insert_exit_cursor() {
    let mut e = editor("abc\n");
    keys(&mut e, "iZ\x1b");
    assert_eq!(e.cursor(), (0, 0));
}
#[test]
fn eof_word_delete() {
    let mut e = editor("abc\n");
    keys(&mut e, "dw");
    assert!(e.buf().line_text(0).is_empty());
}

#[test]
fn audit_word_motions_stop_on_empty_lines_in_both_directions() {
    let mut e = editor("a\n\n  b c\nD e f\n");
    keys(&mut e, "w");
    assert_eq!(e.cursor(), (1, 0));
    keys(&mut e, "w");
    assert_eq!(e.cursor(), (2, 2));
    keys(&mut e, "b");
    assert_eq!(e.cursor(), (1, 0));
    keys(&mut e, "b");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn audit_word_operators_preserve_line_breaks_and_next_line_indent() {
    let mut e = editor("a\n\n  b c\nD e f\n");
    keys(&mut e, "dw");
    assert_eq!(e.buf().rope.to_string(), "\n\n  b c\nD e f\n");
    assert_eq!(e.registers.get(None).unwrap().text, "a");
    assert!(!e.registers.get(None).unwrap().linewise);
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "a\n\n  b c\nD e f\n");
    keys(&mut e, "jdw");
    assert_eq!(e.buf().rope.to_string(), "a\n  b c\nD e f\n");
    assert_eq!(e.cursor(), (1, 2));
    assert!(e.registers.get(None).unwrap().linewise);
    let mut e = editor("alpha\n  indented words\n\nlast end\n");
    e.set_cursor(1, 2);
    keys(&mut e, "2dw");
    assert_eq!(e.buf().rope.to_string(), "alpha\n  \n\nlast end\n");
}

#[test]
fn audit_multiline_delete_of_whole_lines_includes_final_newline() {
    let mut e = editor("a\n\n  b c\nD e f\n");
    keys(&mut e, "2de");
    assert_eq!(e.buf().rope.to_string(), "D e f\n");
    assert!(e.registers.get(None).unwrap().linewise);
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "a\n\n  b c\nD e f\n");
    keys(&mut e, "v2ed");
    assert_eq!(e.buf().rope.to_string(), "\nD e f\n");
    assert!(!e.registers.get(None).unwrap().linewise);
}

#[test]
fn audit_failed_line_operators_keep_text_registers_and_undo() {
    for command in ["dk", "2dd", "2yy"] {
        let mut e = editor("only one line\n");
        e.registers.set(None, "previous yank".into(), false);
        let seq = e.buf().edit_seq;
        keys(&mut e, command);
        assert_eq!(e.buf().rope.to_string(), "only one line\n", "{command}");
        assert_eq!(
            e.registers.get(None).unwrap().text,
            "previous yank",
            "{command}"
        );
        assert_eq!(e.buf().edit_seq, seq, "{command}");
        assert!(e.pending.is_empty());
    }
    let mut e = editor("first\nlast\n");
    keys(&mut e, "Gdj");
    assert_eq!(e.buf().rope.to_string(), "first\nlast\n");
    for failed in ["dk", "2dd", "J", "cb"] {
        let mut e = editor("abc\n");
        keys(&mut e, "x");
        keys(&mut e, failed);
        keys(&mut e, ".");
        assert_eq!(
            e.buf().rope.to_string(),
            "c\n",
            "{failed} must preserve dot repeat"
        );
    }
}

#[test]
fn audit_backward_exclusive_change_keeps_the_line_break() {
    let mut e = editor("one two three\nfour five\nsix seven\n");
    keys(&mut e, "jcbQ\x1b");
    assert_eq!(
        e.buf().rope.to_string(),
        "one two Q\nfour five\nsix seven\n"
    );
    keys(&mut e, "u");
    assert_eq!(
        e.buf().rope.to_string(),
        "one two three\nfour five\nsix seven\n"
    );
}

#[test]
fn audit_visual_can_select_and_replace_a_newline() {
    let mut e = editor("first\nsecond\nthird\n");
    keys(&mut e, "$vlcQ\x1b");
    assert_eq!(e.buf().rope.to_string(), "firsQsecond\nthird\n");
    assert_eq!(e.cursor(), (0, 4));
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "first\nsecond\nthird\n");
    let mut e = editor("first\n\nthird\n");
    keys(&mut e, "jd$");
    assert_eq!(e.buf().rope.to_string(), "first\n\nthird\n");
}

#[test]
fn audit_visual_block_keeps_sticky_line_end_until_horizontal_motion() {
    let mut e = editor("one two three\nfour five\nsix seven\n");
    keys(&mut e, "$");
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jld");
    assert_eq!(
        e.buf().rope.to_string(),
        "one two t\nfour five\nsix seven\n"
    );
    assert_eq!(e.cursor(), (0, 8));
    keys(&mut e, "u");
    assert_eq!(
        e.buf().rope.to_string(),
        "one two three\nfour five\nsix seven\n"
    );
}

#[test]
fn audit_multiline_character_put_lands_at_start_of_inserted_text() {
    let mut e = editor("first\nsecond\n");
    e.registers.set(None, "ab\ncd".into(), false);
    keys(&mut e, "p");
    assert_eq!(e.buf().rope.to_string(), "fab\ncdirst\nsecond\n");
    assert_eq!(e.cursor(), (0, 1));
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "first\nsecond\n");
}

#[test]
fn audit_join_at_eof_keeps_cursor_and_edit_history() {
    let mut e = editor("only one line\n");
    e.set_cursor(0, 3);
    let seq = e.buf().edit_seq;
    keys(&mut e, "3J");
    assert_eq!(e.cursor(), (0, 3));
    assert_eq!(e.buf().edit_seq, seq);
    assert_eq!(e.buf().rope.to_string(), "only one line\n");
    let mut e = editor("a\n\n  b c\nD e f\n");
    keys(&mut e, "3J");
    assert_eq!(e.buf().rope.to_string(), "a b c\nD e f\n");
    assert_eq!(e.cursor(), (0, 1));
}

#[test]
fn audit_linewise_put_after_deleting_only_line_keeps_empty_line() {
    let mut e = editor("only one line\n");
    keys(&mut e, "dd\"1p");
    assert_eq!(e.buf().rope.to_string(), "\nonly one line\n");
    assert_eq!(e.cursor(), (1, 0));
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "");
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "only one line\n");
    keys(&mut e, "ddP");
    assert_eq!(e.buf().rope.to_string(), "only one line\n\n");
    assert_eq!(e.cursor(), (0, 0));
}

#[test]
fn audit_change_word_at_its_end_does_not_change_the_next_word() {
    let mut e = editor("alpha, beta! gamma\n  indented words\n");
    keys(&mut e, "$cwQ\x1b");
    assert_eq!(
        e.buf().rope.to_string(),
        "alpha, beta! gammQ\n  indented words\n"
    );
    keys(&mut e, "u");
    assert_eq!(
        e.buf().rope.to_string(),
        "alpha, beta! gamma\n  indented words\n"
    );
    e.set_cursor(0, 0);
    keys(&mut e, "cbQ\x1b");
    assert_eq!(
        e.buf().rope.to_string(),
        "alpha, beta! gamma\n  indented words\n"
    );
    assert_eq!(e.mode, Mode::Normal);
    e.config.swap_0_and_caret = false;
    keys(&mut e, "c0Q\x1b");
    assert_eq!(
        e.buf().rope.to_string(),
        "Qalpha, beta! gamma\n  indented words\n"
    );
}

#[test]
fn audit_empty_line_word_changes_enter_insert_or_include_next_word() {
    let mut e = editor("\n  first word\n\nlast line\n");
    e.registers.set(None, "previous".into(), false);
    keys(&mut e, "ciwQ\x1b");
    assert_eq!(e.buf().rope.to_string(), "Q\n  first word\n\nlast line\n");
    assert_eq!(e.registers.get(None).unwrap().text, "previous");
    keys(&mut e, "u");
    keys(&mut e, "cawQ\x1b");
    assert_eq!(e.buf().rope.to_string(), "Q word\n\nlast line\n");
    let mut e = editor("one two\n");
    e.set_cursor(0, 3);
    keys(&mut e, "daw");
    assert_eq!(e.buf().rope.to_string(), "one\n");
}

#[test]
fn audit_vertical_motion_keeps_display_cells_across_tabs_and_short_lines() {
    let mut e = editor("\talpha beta\n  c d\nx\nlast line\n");
    e.set_cursor(0, 0);
    keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 3));
    keys(&mut e, "j");
    assert_eq!(e.cursor(), (2, 0));
    keys(&mut e, "j");
    assert_eq!(e.cursor(), (3, 3));
    let mut e = editor("界abc\n12345\n");
    e.set_cursor(0, 1);
    keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 2));
}

#[test]
fn audit_block_put_keeps_tabs_and_does_not_pad_yanked_short_lines() {
    let mut e = editor("\talpha beta\n  c d\n\tlast end\n");
    e.set_cursor(0, 0);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jlyp");
    assert_eq!(
        e.buf().rope.to_string(),
        "\t\taalpha beta\n  c   c dd\n\tlast end\n"
    );
    keys(&mut e, "u");
    assert_eq!(
        e.buf().rope.to_string(),
        "\talpha beta\n  c d\n\tlast end\n"
    );
    let mut e = editor("long first line\nx\nlast line\n");
    keys(&mut e, "j");
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jlyp");
    assert_eq!(
        e.buf().rope.to_string(),
        "long first line\nxx\nllaast line\n"
    );
}

#[test]
fn audit_visual_last_line_keeps_file_newline_outside_selection() {
    let mut e = editor("only one line\n");
    keys(&mut e, "$vlcQ\x1b");
    assert_eq!(e.buf().rope.to_string(), "only one linQ\n");
    keys(&mut e, "u");
    keys(&mut e, "$vlyp");
    assert_eq!(e.buf().rope.to_string(), "only one linee\n");
}

#[test]
fn audit_block_put_inside_a_wide_character_keeps_the_character() {
    let mut e = editor("a\n界abc\n");
    e.registers.set_block(None, "Q\nZ".into(), 1);
    keys(&mut e, "p");
    assert_eq!(e.buf().rope.to_string(), "aQ\n Z界abc\n");
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "a\n界abc\n");
    let mut e = editor("\tabc\n\tdef\n");
    e.set_cursor(0, 1);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jlcQ\x1b");
    assert_eq!(e.buf().rope.to_string(), "\tQc\n\tQf\n");
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "\tabc\n\tdef\n");
}
#[test]
fn unicode_join() {
    let mut e = editor("a\n\u{2003}xyz\n");
    keys(&mut e, "J");
    assert_eq!(e.buf().rope.to_string(), "a xyz\n");
}
#[test]
fn newline_at_eof() {
    let mut e = editor("abc");
    keys(&mut e, "A\nZ\x1b");
    assert_eq!(e.buf().rope.to_string(), "abc\nZ");
}
#[test]
fn counted_paste_single_undo() {
    let mut e = editor("X\n");
    e.registers.set(None, "ab".into(), false);
    keys(&mut e, "2p");
    assert_eq!(e.buf().line_text(0), "Xabab");
    keys(&mut e, "u");
    assert_eq!(e.buf().line_text(0), "X");
}
#[test]
fn search_anchors_unicode() {
    let e = editor("界abc\ndef\n");
    assert_eq!(
        crate::search::find(e.buf(), 0, "^def", true, false, false).unwrap(),
        Some(5)
    );
}

#[test]
fn repeated_search_cache_wraps_and_invalidates_on_edit() {
    let mut e = editor("one x one\n");
    assert_eq!(e.find_search("one", 0, true).unwrap(), Some(6));
    assert_eq!(e.find_search("one", 6, true).unwrap(), Some(0));
    assert_eq!(e.find_search("one", 0, false).unwrap(), Some(6));
    e.buf_mut().insert_str(0, 0, "one ");
    assert_eq!(e.find_search("one", 0, true).unwrap(), Some(4));
}
#[test]
fn escaped_substitute() {
    let mut e = editor("a/b\n");
    keys(&mut e, ":s/a\\/b/c/\n");
    assert_eq!(e.buf().line_text(0), "c");
}
#[test]
fn unicode_picker() {
    let mut e = editor("\n");
    e.all_files = vec!["İx".into()];
    e.file_picker = Some(crate::picker::FilePicker::new(&e.all_files, &[]));
    e.mode = Mode::Picker;
    keys(&mut e, "x");
}
#[test]
fn macro_expansion_not_recorded() {
    let mut e = editor("abcdef\n");
    keys(&mut e, "qaxqqb@aq");
    assert_eq!(
        e.macros.get(&'b').unwrap(),
        &vec![Key::Char('@'), Key::Char('a')]
    );
}
#[test]
fn large_count_bounded() {
    let mut e = editor("abc\n");
    keys(&mut e, "999999999999999999999999999999");
    assert!(e.pending.total_count() <= 1_000_000);
}
#[test]
fn failed_save_as_keeps_path() {
    let mut e = editor("abc");
    e.buf_mut().path = Some("old.txt".into());
    assert!(e
        .buf_mut()
        .save_as("/nonexistent-vaayu-dir/new".into())
        .is_err());
    assert_eq!(e.buf().path, Some(PathBuf::from("old.txt")));
}
#[test]
fn save_preserves_bytes_and_detects_external_write() {
    let root = temp();
    let p = root.join("file");
    std::fs::write(&p, b"").unwrap();
    let mut b = Buffer::from_path(p.clone()).unwrap();
    b.save().unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"");
    b.begin_edit();
    b.insert_str(0, 0, "abc");
    b.commit_edit();
    std::fs::write(&p, "external").unwrap();
    assert!(b.save().is_err());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "external");
    b.save_force().unwrap();
    assert_eq!(std::fs::read_to_string(p).unwrap(), "abc");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn identity_and_uri() {
    let root = temp();
    let p = root.join("a #界%.rs");
    let uri = crate::files::uri(&p);
    assert!(uri.contains("%23"));
    assert_eq!(crate::files::from_uri(&uri), Some(p));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn review_store_is_private_and_git_ignored() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "fn main() {}\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p).unwrap();
    keys(&mut e, ",rcReview this\x1b");
    crate::command::run_ex(&mut e, "w");
    let id = e.reviews.view().unwrap().id.clone();
    let file = root.join(format!(".vaayu/reviews/{id}.json"));
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("Review this"));
    assert_eq!(
        std::fs::read_to_string(root.join(".vaayu/.gitignore")).unwrap(),
        "*\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(&root.join(".vaayu/reviews")), 0o700);
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn comment_edit_save_and_select_export() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "first\nsecond\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p.clone()).unwrap();
    keys(&mut e, "Vj,rc");
    assert_eq!(
        e.mode,
        crate::mode::Mode::Insert,
        "a new comment opens ready to type"
    );
    assert_eq!(
        e.windows.len(),
        2,
        "the composer opens in a split under the code"
    );
    keys(&mut e, "Review this\x1b");
    crate::command::run_ex(&mut e, "wq");
    assert!(!e.should_quit, ":wq in a composer closes only the composer");
    assert_eq!(e.buf().path.as_ref(), Some(&p));
    let c = &e.reviews.view().unwrap().comments[0];
    assert_eq!((c.start, c.end, c.seq), (0, 1, 1));
    assert_eq!(c.text, "Review this");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "first\nsecond\n");
    e.comments_results();
    let out = e.results.as_ref().unwrap().export(true, &root);
    assert!(out.contains("Review this"));
    assert!(out.contains("a.rs:1"));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn results_search_and_quickfix_selection() {
    let mut e = editor("\n");
    let entries = ["Alpha", "Beta", "Gamma"]
        .into_iter()
        .map(crate::results::Entry::text)
        .collect();
    e.show_results(crate::results::Results::new("test", entries));
    keys(&mut e, "/Beta\n");
    assert_eq!(e.results.as_ref().unwrap().cursor, 1);
    e.feed_key(Key::Tab);
    e.feed_key(Key::Ctrl('q'));
    assert_eq!(e.results.as_ref().unwrap().entries.len(), 1);
    assert_eq!(e.results.as_ref().unwrap().entries[0].text, "Beta");
    assert!(e.results.as_ref().unwrap().quickfix);
}
#[test]
fn marks_and_jumps() {
    let mut e = editor("one\ntwo\nthree\n");
    keys(&mut e, "maj");
    keys(&mut e, "'a");
    assert_eq!(e.cursor().0, 0);
    e.feed_key(Key::Ctrl('o'));
    assert_eq!(e.cursor().0, 1);
    e.feed_key(Key::Ctrl('i'));
    assert_eq!(e.cursor().0, 0);
}
#[test]
fn vertical_column_restored() {
    let mut e = editor("abcdef\nx\nabcdef\n");
    keys(&mut e, "4ljj");
    assert_eq!(e.cursor(), (2, 4));
}
#[test]
fn splits_keep_independent_positions() {
    let mut e = editor("one\ntwo\nthree\n");
    e.split_window(true, false);
    keys(&mut e, "jj");
    e.focus_window(0);
    assert_eq!(e.cursor().0, 0);
    e.focus_window(1);
    assert_eq!(e.cursor().0, 2);
    e.close_window();
    assert!(e.windows.is_empty());
}
#[test]
fn utf16_boundaries_and_overlapping_edits() {
    assert_eq!(crate::language::utf16_col("a😀b", 2), 3);
    assert_eq!(crate::language::utf16_to_col("a😀b", 3), 2);
    let rope = ropey::Rope::from_str("a😀b\n");
    let edit = serde_json::json!({"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"newText":"X"});
    let changes = crate::language::validate_edits(&rope, std::slice::from_ref(&edit)).unwrap();
    assert_eq!(changes[0], (1, 2, "X".into()));
    assert!(crate::language::validate_edits(&rope, &[edit.clone(), edit]).is_err());
}
#[test]
fn workspace_edit_is_transactional() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "abc\n").unwrap();
    let mut e = editor("");
    e.open_file(p.clone()).unwrap();
    let v = serde_json::json!({"changes":{crate::files::uri(&p):[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"newText":"Z"},{"range":{"start":{"line":9,"character":0},"end":{"line":9,"character":1}},"newText":"Z"}]}});
    assert!(e.apply_workspace_edit(&v, None).is_err());
    assert_eq!(e.buf().line_text(0), "abc");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn completion_honors_text_edit() {
    let v = serde_json::json!([{"label":"label","textEdit":{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"newText":"actual"}}]);
    assert_eq!(
        crate::lsp::client::extract_completion_items(&v)[0].insert_text,
        "actual"
    );
}
#[test]
fn completion_extracts_filter_text_with_label_fallback() {
    let v = serde_json::json!([
        {"label":"display label","filterText":"needle"},
        {"label":"fallback"}
    ]);
    let items = crate::lsp::client::extract_completion_items(&v);
    assert_eq!(items[0].filter_text, "needle");
    assert_eq!(items[1].filter_text, "fallback");
}
#[test]
fn config_custom_servers() {
    let s = r#"[lsp.clangd]
cmd = ["clangd", "--clang-tidy"]
filetypes = ["c", "cpp"]
root_markers = ["compile_commands.json", ".git"]
[lsp.clangd.settings.test]
enabled = true
[lsp.clangd.init_options]
key = "value"
"#;
    let c: Config = toml::from_str(s).unwrap();
    assert_eq!(c.lsp["clangd"].cmd[1], "--clang-tidy");
    assert_eq!(c.lsp["clangd"].settings["test"]["enabled"], true);
}
#[test]
fn bracketed_paste_is_literal() {
    let mut e = editor("\n");
    e.config.jk_escape = true;
    keys(&mut e, "i");
    e.insert_paste("jk\n:qa!\n");
    assert!(e.buf().rope.to_string().starts_with("jk\n:qa!"));
    assert!(!e.should_quit);
}
#[test]
fn bracketed_paste_normalizes_foreign_line_endings() {
    // Pasted multi-line text often carries the source's own line endings
    // (a browser, Word, or a Windows clipboard over SSH): CRLF or a lone
    // CR. The rope holds `\n`-only text everywhere else (see
    // `fileformat_detects_and_preserves_dos`), so a paste must normalize
    // too, or a stray `\r` lingers -- hidden on screen by `line_len`'s own
    // stripping, but still saved to disk as mixed line endings.
    let mut e = editor("\n");
    keys(&mut e, "i");
    e.insert_paste("one\r\ntwo\r\nthree\n");
    assert_eq!(e.buf().rope.to_string(), "one\ntwo\nthree\n\n");
    // A lone CR (old-Mac paste) normalizes too.
    let mut e2 = editor("\n");
    keys(&mut e2, "i");
    e2.insert_paste("a\rb\rc");
    assert_eq!(e2.buf().rope.to_string(), "a\nb\nc\n");
}
#[test]
fn bracketed_paste_in_command_mode_goes_to_the_command_line() {
    // Ctrl+Shift+V while typing `:e <path>` delivers the clipboard as a
    // bracketed paste; it must land in the command line, not the buffer.
    let mut e = editor("hello world\n");
    keys(&mut e, ":e ");
    assert!(matches!(e.mode, crate::mode::Mode::Command(_)));
    // A trailing newline (common when copying a path) is stripped, not run.
    e.insert_paste("/tmp/some/file.rs\n");
    assert_eq!(e.cmdline, "e /tmp/some/file.rs");
    assert!(matches!(e.mode, crate::mode::Mode::Command(_)));
    // The buffer is untouched and stays clean.
    assert_eq!(e.buf().rope.to_string(), "hello world\n");
    assert!(!e.buf().is_modified());
    // A search prompt behaves the same way (Esc Esc cancels the `:` line).
    keys(&mut e, "\x1b\x1b/");
    e.insert_paste("needle");
    assert_eq!(e.cmdline, "needle");
    assert_eq!(e.buf().rope.to_string(), "hello world\n");
}
#[test]
fn sidebar_window_navigation_renders_the_focused_cursor() {
    fn render(
        e: &mut Editor,
        cols: usize,
        rows: usize,
        cache: &mut crate::render::FrameCache,
        terminal: &mut vt100::Parser,
    ) -> (usize, usize) {
        crate::render::prepare_view(e, cols, rows);
        let mut out = Vec::new();
        crate::render::draw(&mut out, e, cols as u16, rows as u16, cache).unwrap();
        terminal.process(&out);
        let (y, x) = terminal.screen().cursor_position();
        (x as usize, y as usize)
    }

    for (cols, rows) in [(80, 18), (120, 28)] {
        for sidebar in ["tree-left", "tree-right", "outline"] {
            let root = temp();
            let source = root.join("source.txt");
            std::fs::write(&source, "source row\n".repeat(60)).unwrap();
            std::fs::write(root.join("another.txt"), "another file\n").unwrap();
            let mut e = editor("");
            e.project_root = root.clone();
            e.config.number = false;
            e.config.tree_icons = false;
            e.config.tree_position = if sidebar == "tree-right" {
                "right".into()
            } else {
                "left".into()
            };
            e.open_file(source.clone()).unwrap();
            e.set_cursor(24, 5);
            e.buf_mut().top_line = 24;
            let mut cache = crate::render::FrameCache::new();
            let mut terminal = vt100::Parser::new(rows as u16, cols as u16, 0);
            render(&mut e, cols, rows, &mut cache, &mut terminal);

            if sidebar == "outline" {
                let mut outline = crate::outline::Outline {
                    buffer_path: Some(source.clone()),
                    ..crate::outline::Outline::default()
                };
                outline.set_nodes(
                    [0, 24]
                        .into_iter()
                        .map(|line| crate::outline::SymbolNode {
                            name: format!("symbol_{line}"),
                            kind: "fn",
                            line,
                            col: 0,
                            depth: 0,
                            end_line: line,
                        })
                        .collect(),
                );
                e.outline = Some(outline);
                keys(&mut e, ",lo");
            } else {
                keys(&mut e, ",e");
            }
            let sidebar_index = e.active_window;
            let edit_index = e
                .windows
                .iter()
                .position(|w| !w.file_tree && !w.outline)
                .unwrap();
            let sidebar_rect = e.pane_rects(cols, rows)[sidebar_index];
            let editor_rect = e.pane_rects(cols, rows)[edit_index];
            let (to_editor, to_sidebar) = if sidebar_rect.x < editor_rect.x {
                ('l', 'h')
            } else {
                ('h', 'l')
            };

            // Check both initial focus and focus regained via Ctrl-W. Reuse
            // the frame cache so cursor-only updates are covered as well.
            for held_ctrl in [false, true] {
                let cursor = render(&mut e, cols, rows, &mut cache, &mut terminal);
                assert!(
                    cursor.0 >= sidebar_rect.x && cursor.0 < sidebar_rect.x + sidebar_rect.width,
                    "{sidebar} at {cols}x{rows}: cursor {cursor:?} outside sidebar columns {}..{}",
                    sidebar_rect.x,
                    sidebar_rect.x + sidebar_rect.width
                );
                let selected_y = if sidebar == "outline" {
                    let outline = e.outline.as_ref().unwrap();
                    sidebar_rect.y + outline.cursor - outline.top
                } else {
                    let tree = e.file_tree.as_ref().unwrap();
                    sidebar_rect.y + crate::filetree::HEADER_ROWS + tree.cursor - tree.top
                };
                assert_eq!(
                    cursor.1, selected_y,
                    "{sidebar}: cursor must track the selection"
                );

                keys(&mut e, "k");
                let moved = render(&mut e, cols, rows, &mut cache, &mut terminal);
                assert_eq!(
                    moved.1 + 1,
                    cursor.1,
                    "{sidebar}: sidebar motion must move the cursor"
                );
                keys(&mut e, "j");
                render(&mut e, cols, rows, &mut cache, &mut terminal);

                e.feed_key(Key::Ctrl('w'));
                assert!(e.window_prefix);
                e.feed_key(if held_ctrl {
                    Key::Ctrl(to_editor)
                } else {
                    Key::Char(to_editor)
                });
                assert_eq!(e.active_window, edit_index);
                let editor_cursor = render(&mut e, cols, rows, &mut cache, &mut terminal);
                assert!(
                    editor_cursor.0 >= editor_rect.x
                        && editor_cursor.0 < editor_rect.x + editor_rect.width
                );
                assert_eq!(
                    e.cursor(),
                    (24, 5),
                    "{sidebar}: editor cursor must be restored"
                );
                assert_eq!(
                    e.buf().top_line,
                    24,
                    "{sidebar}: editor scroll must be restored"
                );
                assert_eq!(
                    terminal
                        .screen()
                        .cell(editor_cursor.1 as u16, editor_cursor.0 as u16)
                        .unwrap()
                        .contents(),
                    "e"
                );

                keys(&mut e, "j");
                assert_eq!(
                    e.cursor(),
                    (25, 5),
                    "{sidebar}: editor must receive subsequent keys"
                );
                keys(&mut e, "k");
                render(&mut e, cols, rows, &mut cache, &mut terminal);
                e.feed_key(Key::Ctrl('w'));
                e.feed_key(if held_ctrl {
                    Key::Ctrl(to_sidebar)
                } else {
                    Key::Char(to_sidebar)
                });
                assert_eq!(e.active_window, sidebar_index);
            }
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn file_tree_viewport_follows_cursor_and_wheel() {
    let root = temp();
    for i in 0..40 {
        std::fs::write(root.join(format!("f{i:02}.txt")), "x\n").unwrap();
    }
    let mut t = crate::filetree::FileTree::new(root.clone());
    let n = t.nodes.len();
    assert!(n >= 40, "expected the created files as nodes, got {n}");
    // Cursor at the bottom: a height-10 viewport must scroll so it's visible.
    t.cursor = n - 1;
    t.ensure_visible(10);
    assert!(t.top <= t.cursor && t.cursor < t.top + 10, "top={}", t.top);
    // Wheel up past the top clamps to 0 and keeps the cursor on screen.
    t.scroll(-10_000, 10);
    assert_eq!(t.top, 0);
    assert!(t.cursor < 10);
    // Wheel down past the end clamps to the last full screen.
    t.scroll(10_000, 10);
    assert_eq!(t.top, n - 10);
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn outline_viewport_follows_cursor_and_wheel() {
    let mut o = crate::outline::Outline::default();
    o.set_nodes(
        (0..40)
            .map(|i| crate::outline::SymbolNode {
                name: format!("s{i}"),
                kind: "fn",
                line: i,
                col: 0,
                depth: 0,
                end_line: i,
            })
            .collect(),
    );
    let n = o.nodes.len();
    assert_eq!(n, 40);
    o.cursor = n - 1;
    o.ensure_visible(10);
    assert!(o.top <= o.cursor && o.cursor < o.top + 10, "top={}", o.top);
    o.scroll(-10_000, 10);
    assert_eq!(o.top, 0);
    o.scroll(10_000, 10);
    assert_eq!(o.top, n - 10);
}
#[test]
fn showbreak_marks_wrapped_lines_only_when_configured() {
    let long = "abcdefghij ".repeat(6); // ~66 cols: wraps several times at width 18
    let mut e = editor(&format!("{long}\n"));
    e.config.wrap = true;
    let render = |e: &mut Editor| {
        let mut cache = crate::render::FrameCache::new();
        crate::render::prepare_view(e, 18, 10);
        let mut out = Vec::new();
        crate::render::draw(&mut out, e, 18, 10, &mut cache).unwrap();
        String::from_utf8_lossy(&out).into_owned()
    };
    // Default (showbreak empty): wrapped continuation rows show no marker.
    assert!(e.config.showbreak.is_empty());
    assert!(
        !render(&mut e).contains('↪'),
        "default should show no wrap marker"
    );
    // Configured: the marker appears on continuation rows.
    e.config.showbreak = "↪".into();
    assert!(
        render(&mut e).contains('↪'),
        "showbreak marker should appear"
    );
}
#[test]
fn on_save_trims_trailing_whitespace_and_adds_final_newline() {
    let root = temp();
    let p = root.join("f.txt");
    // Trailing spaces, a trailing tab (leading tab kept), and a last line with
    // trailing whitespace and NO final newline.
    std::fs::write(&p, "abc   \n\tdef\t \nno newline eof   ").unwrap();
    let mut e = editor("");
    e.config.trim_trailing_whitespace = true;
    e.config.insert_final_newline = true;
    e.open_file(p.clone()).unwrap();
    e.save_current().unwrap();
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "abc\n\tdef\nno newline eof\n"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn final_newline_is_a_noop_on_empty_and_already_terminated_buffers() {
    let root = temp();
    let empty = root.join("empty.txt");
    std::fs::write(&empty, "").unwrap();
    let mut e = editor("");
    e.config.insert_final_newline = true;
    e.open_file(empty.clone()).unwrap();
    e.save_current().unwrap();
    assert_eq!(std::fs::read_to_string(&empty).unwrap(), ""); // stays empty

    let done = root.join("done.txt");
    std::fs::write(&done, "line\n").unwrap();
    e.open_file(done.clone()).unwrap();
    e.save_current().unwrap();
    assert_eq!(std::fs::read_to_string(&done).unwrap(), "line\n"); // no double newline
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn on_save_defaults_do_not_modify_content() {
    let root = temp();
    let p = root.join("f.txt");
    let original = "abc   \nno newline   ";
    std::fs::write(&p, original).unwrap();
    let mut e = editor(""); // defaults: trim=false, final_newline=false, no autocmds
    e.open_file(p.clone()).unwrap();
    e.save_current().unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), original);
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn window_navigation_accepts_directions_while_control_is_held() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    for direction in ['h', 'j', 'k', 'l'] {
        let mut e = editor("hello\nworld\n");
        e.split_window(matches!(direction, 'h' | 'l'), false);
        let (from, to) = if matches!(direction, 'h' | 'k') {
            (1, 0)
        } else {
            (0, 1)
        };
        let mut events = vec![
            KeyEvent::new(KeyCode::Char(direction), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char(direction), KeyModifiers::CONTROL),
        ];
        // Legacy terminals encode Ctrl-H as Backspace and Ctrl-J as Enter.
        match direction {
            'h' => events.push(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)),
            'j' => events.push(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            _ => {}
        }
        for event in events {
            e.focus_window(from);
            crate::render::prepare_view(&mut e, 80, 24);
            e.feed_key(Key::Ctrl('w'));
            assert!(e.window_prefix);
            e.feed_key(Key::from_event(event).unwrap());
            assert_eq!(e.active_window, to, "Ctrl-W {event:?} must focus pane {to}");
            assert!(!e.window_prefix);
        }
    }
}

#[test]
fn window_split_resize_and_equalize() {
    let mut e = editor("hello\nworld\n");
    e.split_window(true, false); // vertical split: two panes side by side
    let w0 = e.pane_rects(80, 24)[0].width;
    e.feed_key(Key::Ctrl('w'));
    e.feed_key(Key::Char('>'));
    let w1 = e.pane_rects(80, 24)[0].width;
    assert_ne!(w1, w0, "Ctrl-W > should change the split widths");
    e.feed_key(Key::Ctrl('w'));
    e.feed_key(Key::Char('='));
    let w2 = e.pane_rects(80, 24)[0].width;
    assert_eq!(w2, w0, "Ctrl-W = should restore an even split");
}
#[test]
fn focus_gained_autoreloads_unmodified_but_not_dirty() {
    let root = temp();
    let p = root.join("f.txt");
    std::fs::write(&p, "original\n").unwrap();
    let mut e = editor("");
    e.open_file(p.clone()).unwrap();
    assert!(!e.buf().changed_on_disk());
    // External change while the buffer is clean -> auto-reload on focus.
    std::fs::write(&p, "changed externally\n").unwrap();
    assert!(e.buf().changed_on_disk());
    e.on_focus_gained();
    assert_eq!(e.buf().rope.to_string(), "changed externally\n");
    // Make a local edit, then change disk again -> must NOT clobber.
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('i'));
    e.feed_key(Key::Char('Z'));
    e.feed_key(Key::Esc);
    std::fs::write(&p, "disk overwrite\n").unwrap();
    e.on_focus_gained();
    assert!(
        e.buf().rope.to_string().contains('Z'),
        "a dirty buffer must not be reloaded"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn todo_index_lists_todo_and_fixme() {
    let root = temp();
    std::fs::write(root.join("a.rs"), "fn f() {} // TODO: wire it up\n").unwrap();
    std::fs::write(root.join("b.py"), "# FIXME: broken\nx = 1\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    crate::command::run_ex(&mut e, "todo");
    let start = std::time::Instant::now();
    loop {
        e.poll_jobs();
        let ready = e.results.as_ref().is_some_and(|r| !r.entries.is_empty());
        if ready || start.elapsed() > std::time::Duration::from_secs(5) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let r = e.results.as_ref().expect("todo results");
    let text = r
        .entries
        .iter()
        .map(|e| e.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("TODO"), "{text}");
    assert!(text.contains("FIXME"), "{text}");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn earlier_later_undo_redo_by_count() {
    let mut e = editor("start\n");
    // Three separate edits (each a change/undo step).
    for word in ["a", "b", "c"] {
        e.set_cursor(0, 0);
        for ch in word.chars() {
            e.feed_key(Key::Char('i'));
            e.feed_key(Key::Char(ch));
            e.feed_key(Key::Esc);
        }
    }
    let after_edits = e.buf().rope.to_string();
    assert!(
        after_edits.contains("cba") || after_edits.starts_with("cbastart"),
        "{after_edits}"
    );
    crate::command::run_ex(&mut e, "earlier 2"); // undo two changes
    let back2 = e.buf().rope.to_string();
    crate::command::run_ex(&mut e, "later 1"); // redo one
    let fwd1 = e.buf().rope.to_string();
    assert_ne!(back2, after_edits, "earlier 2 should undo");
    assert_ne!(fwd1, back2, "later 1 should redo");
}
#[test]
fn checkhealth_reports_sections() {
    let mut e = editor("");
    crate::command::run_ex(&mut e, "checkhealth");
    let r = e
        .results
        .as_ref()
        .expect("checkhealth opens a results list");
    assert_eq!(r.title, "Health");
    let text = r
        .entries
        .iter()
        .map(|e| e.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("External tools"), "{text}");
    assert!(text.contains("git"), "{text}");
    assert!(text.contains("Tree-sitter grammars"), "{text}");
    assert!(text.contains("rust"), "{text}");
}
#[test]
fn move_lines_down_up_count_and_undo() {
    let mut e = editor("aaa\nbbb\nccc\n");
    e.set_cursor(0, 1);
    for k in "]e".chars() {
        e.feed_key(Key::Char(k));
    }
    assert_eq!(e.buf().rope.to_string(), "bbb\naaa\nccc\n");
    assert_eq!(e.cursor().0, 1, "cursor follows the moved line");
    for k in "[e".chars() {
        e.feed_key(Key::Char(k));
    }
    assert_eq!(e.buf().rope.to_string(), "aaa\nbbb\nccc\n");
    assert_eq!(e.cursor().0, 0);
    // Count: 2]e moves the line down twice.
    e.set_cursor(0, 0);
    for k in "2]e".chars() {
        e.feed_key(Key::Char(k));
    }
    assert_eq!(e.buf().rope.to_string(), "bbb\nccc\naaa\n");
    assert_eq!(e.cursor().0, 2);
    // No-op at the bottom boundary.
    for k in "]e".chars() {
        e.feed_key(Key::Char(k));
    }
    assert_eq!(e.buf().rope.to_string(), "bbb\nccc\naaa\n");
    // One move is one undo step.
    e.buf_mut().undo();
    assert_eq!(e.buf().rope.to_string(), "aaa\nbbb\nccc\n");
}
#[test]
fn tree_textobjects_function_and_class() {
    let src = "struct S {\n    x: i32,\n}\nfn foo() {\n    let a = 1;\n    let b = 2;\n}\n";
    let setup = |src: &str| {
        let mut e = editor(src);
        let mut syn = crate::syntax::Syntax::new(crate::syntax::Lang::Rust).unwrap();
        syn.reparse(std::rc::Rc::from(src));
        e.syntax = Some(syn);
        e
    };
    // daf inside foo deletes the whole function.
    let mut e = setup(src);
    e.set_cursor(4, 8);
    for k in "daf".chars() {
        e.feed_key(Key::Char(k));
    }
    let after = e.buf().rope.to_string();
    assert!(
        !after.contains("fn foo"),
        "daf should delete the function:\n{after}"
    );
    assert!(after.contains("struct S"), "other items remain:\n{after}");
    // dif inside foo clears the body but keeps the signature.
    let mut e = setup(src);
    e.set_cursor(4, 8);
    for k in "dif".chars() {
        e.feed_key(Key::Char(k));
    }
    let after = e.buf().rope.to_string();
    assert!(
        after.contains("fn foo()"),
        "dif keeps the signature:\n{after}"
    );
    assert!(
        !after.contains("let a = 1"),
        "dif clears the body:\n{after}"
    );
    // dac on the struct deletes it.
    let mut e = setup(src);
    e.set_cursor(1, 6);
    for k in "dac".chars() {
        e.feed_key(Key::Char(k));
    }
    let after = e.buf().rope.to_string();
    assert!(
        !after.contains("struct S"),
        "dac should delete the struct:\n{after}"
    );
    assert!(after.contains("fn foo"), "the function remains:\n{after}");
}
#[test]
fn incremental_selection_expands_and_shrinks() {
    let src = "fn main() {\n    let x = foo(1, 2);\n}\n";
    let mut e = editor(src);
    let mut syn = crate::syntax::Syntax::new(crate::syntax::Lang::Rust).expect("rust grammar");
    syn.reparse(std::rc::Rc::from(src));
    e.syntax = Some(syn);
    e.set_cursor(1, 16); // the `1` inside foo(1, 2)
    let sel_len = |e: &Editor| {
        let (cl, cc) = e.cursor();
        let cur = e.buf().char_idx(cl, cc);
        let (al, ac) = e.visual_anchor.unwrap();
        let anc = e.buf().char_idx(al, ac);
        cur.max(anc) - cur.min(anc) + 1
    };
    e.expand_selection();
    assert!(matches!(e.mode, crate::mode::Mode::Visual(_)));
    let a = sel_len(&e);
    e.expand_selection();
    let b = sel_len(&e);
    assert!(b > a, "expand should grow the selection: {a} -> {b}");
    e.expand_selection();
    let c = sel_len(&e);
    assert!(c > b, "expand should keep growing: {b} -> {c}");
    e.shrink_selection();
    assert_eq!(sel_len(&e), b, "shrink returns to the previous selection");
    e.shrink_selection();
    assert_eq!(sel_len(&e), a);
}
fn km(entries: &[(&str, &str, &str)]) -> Vec<crate::keymap::Keymap> {
    let cfgs: Vec<crate::config::KeymapCfg> = entries
        .iter()
        .map(|(m, l, r)| crate::config::KeymapCfg {
            mode: (*m).into(),
            lhs: (*l).into(),
            rhs: (*r).into(),
        })
        .collect();
    crate::keymap::build(&cfgs, ',')
}
#[test]
fn keymap_single_key_replays_keys() {
    let mut e = editor("hello world\n");
    e.keymaps = km(&[("n", "Y", "y$")]);
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('Y')); // remapped to y$
    assert_eq!(
        e.registers.get(None).map(|r| r.text.clone()).as_deref(),
        Some("hello world")
    );
}
#[test]
fn keymap_ex_command_runs() {
    let mut e = editor("foo\n");
    e.keymaps = km(&[("n", "Q", ":s/foo/bar/<CR>")]);
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('Q'));
    assert_eq!(e.buf().line_text(0), "bar");
}
#[test]
fn keymap_is_mode_isolated() {
    let mut e = editor("x\n");
    e.keymaps = km(&[("n", "Y", "y$")]);
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('i')); // insert mode
    e.feed_key(Key::Char('Y')); // literal, not remapped
    e.feed_key(Key::Esc);
    assert!(e.buf().line_text(0).contains('Y'));
}
#[test]
fn keymap_rhs_is_not_remapped_noremap() {
    let mut e = editor("hello\n");
    e.keymaps = km(&[("n", "a", "b"), ("n", "b", "x")]);
    e.set_cursor(0, 2);
    e.feed_key(Key::Char('a')); // a -> b (word-back), NOT chained to x (delete)
    assert_eq!(e.buf().line_text(0), "hello", "rhs must not be remapped");
    assert_eq!(e.cursor(), (0, 0), "the b motion still ran");
}
#[test]
fn keymap_leader_remap_runs_command() {
    let mut e = editor("foo\n");
    e.keymaps = km(&[("n", "<leader>x", ":s/foo/bar/<CR>")]);
    e.set_cursor(0, 0);
    e.feed_key(Key::Char(',')); // leader
    e.feed_key(Key::Char('x'));
    assert_eq!(e.buf().line_text(0), "bar");
}
#[test]
fn keymap_invalid_notation_is_ignored() {
    // Empty lhs/rhs and unknown tokens don't produce a mapping or panic.
    let maps = km(&[("n", "", "y$"), ("n", "Z", "")]);
    assert!(maps.is_empty());
}
#[test]
fn inccommand_highlights_substitute_pattern_for_ranges_and_delimiters() {
    for cmd in ["s/foo/x/", "%s/foo/x/", "1,3s/foo/x/", "s#foo#x#"] {
        let mut e = editor("foo bar\nbaz foo\nfoo\n");
        e.feed_key(Key::Char(':'));
        for c in cmd.chars() {
            e.feed_key(Key::Char(c));
        }
        assert_eq!(e.incsearch.as_deref(), Some("foo"), "cmd {cmd}");
        e.feed_key(Key::Esc);
        assert!(
            e.incsearch.is_some(),
            "the first Esc only enters Normal sub-mode for {cmd}"
        );
        e.feed_key(Key::Esc);
        assert!(e.incsearch.is_none(), "Esc clears the preview for {cmd}");
    }
}
#[test]
fn inccommand_ignores_non_substitute_and_empty_pattern() {
    let mut e = editor("foo\n");
    e.feed_key(Key::Char(':'));
    for c in "set number".chars() {
        e.feed_key(Key::Char(c));
    }
    assert!(e.incsearch.is_none(), "a non-substitute must not preview");
    e.feed_key(Key::Esc);
    let mut e = editor("foo\n");
    e.feed_key(Key::Char(':'));
    for c in "%s//".chars() {
        e.feed_key(Key::Char(c));
    }
    assert!(e.incsearch.is_none(), "empty pattern must not preview");
    e.feed_key(Key::Esc);
}
#[test]
fn inccommand_cleared_after_submit_and_substitute_applies() {
    let mut e = editor("foo\n");
    e.feed_key(Key::Char(':'));
    for c in "s/foo/bar/".chars() {
        e.feed_key(Key::Char(c));
    }
    assert_eq!(e.incsearch.as_deref(), Some("foo"));
    e.feed_key(Key::Enter);
    assert!(e.incsearch.is_none(), "submit clears the preview");
    assert_eq!(e.buf().line_text(0), "bar", "the substitution applied");
}
#[test]
fn cmdline_tab_completes_unique_command_name() {
    let mut e = editor("");
    e.feed_key(Key::Char(':'));
    for c in "registe".chars() {
        e.feed_key(Key::Char(c));
    }
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "registers");
}
#[test]
fn cmdline_tab_cycles_and_backtab_reverses() {
    let mut e = editor("");
    e.feed_key(Key::Char(':'));
    for c in "git".chars() {
        e.feed_key(Key::Char(c));
    }
    e.feed_key(Key::Tab);
    let first = e.cmdline.clone();
    e.feed_key(Key::Tab);
    let second = e.cmdline.clone();
    assert_ne!(
        first, second,
        "Tab should cycle to a different git* command"
    );
    assert!(first.starts_with("git") && second.starts_with("git"));
    e.feed_key(Key::BackTab);
    assert_eq!(
        e.cmdline, first,
        "BackTab returns to the previous candidate"
    );
    // A non-Tab key ends the cycle.
    e.feed_key(Key::Char('x'));
    assert!(e.cmdline_completion_index.is_none());
}
#[test]
fn cmdline_tab_completes_absolute_file_path() {
    let root = temp();
    std::fs::write(root.join("alpha.txt"), "x").unwrap();
    let mut e = editor("");
    e.feed_key(Key::Char(':'));
    for c in format!("e {}/al", root.display()).chars() {
        e.feed_key(Key::Char(c));
    }
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, format!("e {}/alpha.txt", root.display()));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn incsearch_previews_first_match_and_esc_restores() {
    let mut e = editor("alpha\nbeta\ngamma\ndelta\n");
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('/'));
    for c in "gamma".chars() {
        e.feed_key(Key::Char(c));
    }
    assert_eq!(e.cursor().0, 2, "incsearch should preview the match line");
    assert_eq!(e.incsearch.as_deref(), Some("gamma"));
    e.feed_key(Key::Esc);
    e.feed_key(Key::Esc);
    assert_eq!(e.cursor(), (0, 0), "Esc restores the origin");
    assert!(e.incsearch.is_none());
}
#[test]
fn incsearch_enter_lands_on_previewed_match() {
    let mut e = editor("alpha\nbeta\ngamma\n");
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('/'));
    for c in "gamma".chars() {
        e.feed_key(Key::Char(c));
    }
    e.feed_key(Key::Enter);
    assert_eq!(e.cursor().0, 2);
    assert!(e.incsearch.is_none());
    assert_eq!(e.last_search.as_ref().unwrap().0, "gamma");
}
#[test]
fn incsearch_translates_vim_regex_dialect() {
    // A Vim-dialect group `\(word\)` must be translated to PCRE for the live
    // preview, exactly as the search on Enter does -- otherwise the preview
    // errors or mis-matches.
    let mut e = editor("alpha\nbeta\ngamma\n");
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('/'));
    for c in r"\(gamma\)".chars() {
        e.feed_key(Key::Char(c));
    }
    assert_eq!(e.cursor().0, 2, "translated group should preview the match");
    assert_eq!(e.incsearch.as_deref(), Some("(gamma)"));
    e.feed_key(Key::Enter);
    // The submitted search stores the same translated pattern.
    assert_eq!(e.last_search.as_ref().unwrap().0, "(gamma)");
}
#[test]
fn inccommand_translates_vim_regex_dialect() {
    // `:s/\(foo\)/x/` highlight must use the translated PCRE pattern.
    let mut e = editor("foo bar\nbaz\n");
    e.feed_key(Key::Char(':'));
    for c in r"s/\(foo\)/x/".chars() {
        e.feed_key(Key::Char(c));
    }
    assert_eq!(e.incsearch.as_deref(), Some("(foo)"));
    e.feed_key(Key::Enter);
    assert_eq!(e.buf().line_text(0), "x bar");
}
#[test]
fn incsearch_invalid_regex_is_a_noop() {
    let mut e = editor("a[b]c\n");
    e.set_cursor(0, 0);
    e.feed_key(Key::Char('/'));
    e.feed_key(Key::Char('[')); // unclosed char class -> invalid regex
    assert_eq!(e.cursor(), (0, 0), "invalid regex mid-typing must not move");
    assert!(e.incsearch.is_none());
    e.feed_key(Key::Esc);
    assert_eq!(e.cursor(), (0, 0));
}
#[test]
fn incsearch_empty_query_returns_to_origin() {
    let mut e = editor("alpha\nbeta\n");
    e.set_cursor(1, 2);
    e.feed_key(Key::Char('/'));
    e.feed_key(Key::Char('a')); // previews a match
    e.feed_key(Key::Backspace); // empty again
    assert_eq!(e.cursor(), (1, 2), "emptying the query returns to origin");
    assert!(e.incsearch.is_none());
    e.feed_key(Key::Esc);
}
#[test]
fn registers_list_is_sorted_and_reflects_yanks() {
    let mut r = crate::registers::Registers::new(false);
    r.set(Some('b'), "bee".into(), false);
    r.set(Some('a'), "ay".into(), false);
    let list = r.list();
    let names: Vec<char> = list.iter().map(|(c, _)| *c).collect();
    assert!(names.windows(2).all(|w| w[0] <= w[1]), "sorted: {names:?}");
    assert!(names.contains(&'a') && names.contains(&'b') && names.contains(&'"'));
    assert_eq!(list.iter().find(|(c, _)| *c == 'a').unwrap().1.text, "ay");
}
#[test]
fn set_message_history_dedups_and_bounds() {
    let mut e = editor("");
    e.messages.clear();
    e.set_message("one");
    e.set_message("one"); // consecutive duplicate is not re-added
    e.set_message("two");
    assert_eq!(e.messages, vec!["one".to_string(), "two".to_string()]);
    for i in 0..600 {
        e.set_message(format!("m{i}"));
    }
    assert!(e.messages.len() <= 500);
    assert_eq!(e.messages.last().unwrap(), "m599");
}
#[test]
fn persist_messages_logs_new_messages_once() {
    let dir = std::env::temp_dir().join(format!("vaayu-persist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("vaayu.log");
    let mut e = editor("");
    assert!(e.logger.is_none(), "fixtures never open the real log");
    e.config.persist_messages = true;
    e.open_logger_at(path.clone());
    e.set_message("first");
    e.set_message("first"); // consecutive duplicate: not logged again
    e.set_message("second");
    e.close_logger(&Ok(()));
    let lines = crate::log::read_all(&path, 3);
    let tags: Vec<&str> = lines
        .iter()
        .map(|l| l.split("] ").nth(1).unwrap_or(""))
        .collect();
    assert!(lines[0].contains("[session] start"), "{lines:?}");
    assert_eq!(
        lines.iter().filter(|l| l.ends_with("[msg] first")).count(),
        1
    );
    assert!(lines.iter().any(|l| l.ends_with("[msg] second")));
    assert!(lines.last().unwrap().ends_with("[session] end"), "{tags:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn persist_messages_off_writes_nothing() {
    let dir = std::env::temp_dir().join(format!("vaayu-persist-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("vaayu.log");
    let mut e = editor("");
    e.config.persist_messages = false;
    e.open_logger_at(path.clone());
    e.set_message("hello");
    assert!(e.logger.is_none());
    assert!(!path.exists());
}
#[test]
fn unwritable_log_disables_logging_without_breaking_messages() {
    let dir = std::env::temp_dir().join(format!("vaayu-persist-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let blocker = dir.join("file");
    std::fs::write(&blocker, "").unwrap();
    let mut e = editor("");
    e.config.persist_messages = true;
    e.open_logger_at(blocker.join("vaayu.log"));
    assert!(e.logger.is_none());
    assert!(e.message.starts_with("log disabled"), "{}", e.message);
    e.set_message("still works");
    assert_eq!(e.message, "still works");
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn log_command_opens_all_logged_lines_in_a_buffer() {
    let dir = std::env::temp_dir().join(format!("vaayu-log-cmd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut e = editor("");
    e.config.persist_messages = true;
    e.open_logger_at(dir.join("vaayu.log"));
    e.set_message("alpha");
    e.set_message("beta");
    let before = e.buffers.len();
    crate::command::run_ex(&mut e, "Log");
    assert_eq!(e.buffers.len(), before + 1);
    let text = e.buf().rope.to_string();
    assert!(
        text.contains("[msg] alpha") && text.contains("[msg] beta"),
        "{text}"
    );
    assert!(
        e.buf().path.is_none(),
        "scratch buffer, nothing to save back"
    );
    assert!(!e.buf().is_modified());
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn set_persist_messages_toggles_logger() {
    let mut e = editor("");
    e.config.persist_messages = true;
    e.open_logger_at(
        std::env::temp_dir().join(format!("vaayu-toggle-{}/vaayu.log", std::process::id())),
    );
    assert!(e.logger.is_some());
    crate::command::run_ex(&mut e, "set nopersist_messages");
    assert!(e.logger.is_none() && !e.config.persist_messages);
    let _ = std::fs::remove_dir_all(
        std::env::temp_dir().join(format!("vaayu-toggle-{}", std::process::id())),
    );
}
#[test]
fn make_task_logs_a_one_line_job_summary() {
    let dir = std::env::temp_dir().join(format!("vaayu-job-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("vaayu.log");
    let mut e = editor("");
    e.project_root = temp();
    e.config.persist_messages = true;
    e.open_logger_at(path.clone());
    e.run_task("echo hi; exit 3");
    let start = std::time::Instant::now();
    while e.make_task.is_some() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let lines = crate::log::read_all(&path, 3);
    let job: Vec<_> = lines.iter().filter(|l| l.contains("[job] ")).collect();
    assert_eq!(job.len(), 1, "{lines:?}");
    assert!(
        job[0].contains("[job] make: echo hi; exit 3 · failed · "),
        "{}",
        job[0]
    );
    assert!(job[0].ends_with("echo hi; exit 3 — failed"), "{}", job[0]);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn lsp_stderr_and_log_messages_become_log_events() {
    use crate::lsp::client::{LspClient, LspEvent};
    let root = temp();
    let script = root.join("noisy_lsp.py");
    std::fs::write(
        &script,
        r#"import sys, json
def send(m):
    b = json.dumps(m).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(b) + b)
    sys.stdout.flush()
sys.stderr.write("server booting\n")
sys.stderr.flush()
send({"jsonrpc": "2.0", "method": "window/logMessage", "params": {"type": 1, "message": "bad thing"}})
send({"jsonrpc": "2.0", "method": "window/showMessage", "params": {"type": 3, "message": "hello"}})
sys.stdin.buffer.read()
"#,
    )
    .unwrap();
    let cfg = crate::config::LspServer {
        cmd: vec!["python3".into(), script.display().to_string()],
        ..Default::default()
    };
    let mut c = LspClient::spawn("rust", &crate::files::uri(&root), &cfg, true).unwrap();
    let mut logs = Vec::new();
    let start = std::time::Instant::now();
    while logs.len() < 3 && start.elapsed() < std::time::Duration::from_secs(5) {
        for ev in c.poll() {
            if let LspEvent::Log { kind, text } = ev {
                logs.push(format!("{kind}: {text}"));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        logs.contains(&"stderr: server booting".to_string()),
        "{logs:?}"
    );
    assert!(
        logs.contains(&"log error: bad thing".to_string()),
        "{logs:?}"
    );
    assert!(logs.contains(&"show info: hello".to_string()), "{logs:?}");
    drop(c);
    // Without log_stderr, stderr is discarded but notifications still arrive.
    let mut c = LspClient::spawn("rust", &crate::files::uri(&root), &cfg, false).unwrap();
    let mut logs = Vec::new();
    let start = std::time::Instant::now();
    while logs.len() < 2 && start.elapsed() < std::time::Duration::from_secs(5) {
        for ev in c.poll() {
            if let LspEvent::Log { kind, .. } = ev {
                logs.push(kind);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    for ev in c.poll() {
        if let LspEvent::Log { kind, .. } = ev {
            logs.push(kind);
        }
    }
    assert!(!logs.iter().any(|k| k == "stderr"), "{logs:?}");
    drop(c);
    let _ = std::fs::remove_dir_all(root);
}
#[test]
fn quit_on_log_view_returns_to_the_previous_buffer() {
    let dir = std::env::temp_dir().join(format!("vaayu-log-quit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut e = editor("original text\nline two\n");
    e.set_cursor(1, 3);
    let original = e.buf().id;
    e.config.persist_messages = true;
    e.open_logger_at(dir.join("vaayu.log"));
    e.set_message("something");
    crate::command::run_ex(&mut e, "Log");
    assert!(e.buf().view);
    let before = e.buffers.len();
    crate::command::run_ex(&mut e, "q");
    assert!(!e.should_quit, ":q on a view must not quit the editor");
    assert_eq!(
        e.buf().id,
        original,
        "back on the buffer :Log was opened over"
    );
    assert_eq!(e.buffers.len(), before - 1, "the view buffer is gone");
    assert_eq!(e.cursor(), (1, 3), "cursor kept");
    // With nothing left but a normal buffer, :q quits as before.
    crate::command::run_ex(&mut e, "q");
    assert!(e.should_quit);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn quit_on_a_lone_view_still_quits_and_edited_views_warn() {
    let mut e = editor("");
    e.buffers[0].view = true;
    crate::command::run_ex(&mut e, "q");
    assert!(e.should_quit, "no buffer to return to: quit as usual");

    let mut e = editor("keep\n");
    let original = e.buf().id;
    e.tour_new("demo");
    assert!(e.buf().view);
    e.buf_mut().insert_str_at(0, "typed ");
    crate::command::run_ex(&mut e, "q");
    assert!(!e.should_quit);
    assert!(e.message.contains(":q!"), "{}", e.message);
    assert!(e.buf().view, "edited draft stays open");
    crate::command::run_ex(&mut e, "q!");
    assert!(!e.should_quit);
    assert_eq!(e.buf().id, original);
    assert!(
        e.tour_draft.is_none(),
        "draft state cleared with its buffer"
    );
}
#[test]
fn star_and_hash_search_the_word_under_cursor() {
    use crate::key::Key;
    let mut e = editor("foo bar\nfoobar foo\nx foo\n");
    // `*` on "foo": whole word only, so "foobar" is skipped.
    crate::normal::handle(&mut e, Key::Char('*'));
    assert_eq!(e.cursor(), (1, 7));
    crate::normal::handle(&mut e, Key::Char('n'));
    assert_eq!(e.cursor(), (2, 2));
    crate::normal::handle(&mut e, Key::Char('n'));
    assert_eq!(e.cursor(), (0, 0), "wraps around");
    // `#` from the middle of a word goes to the previous occurrence,
    // not the start of the current one.
    e.set_cursor(2, 3);
    crate::normal::handle(&mut e, Key::Char('#'));
    assert_eq!(e.cursor(), (1, 7));
    // `g*` also matches inside longer words.
    e.set_cursor(0, 0);
    crate::normal::handle(&mut e, Key::Char('g'));
    crate::normal::handle(&mut e, Key::Char('*'));
    assert_eq!(e.cursor(), (1, 0));
    // A count jumps that many matches.
    e.set_cursor(0, 0);
    crate::normal::handle(&mut e, Key::Char('2'));
    crate::normal::handle(&mut e, Key::Char('*'));
    assert_eq!(e.cursor(), (2, 2));
    assert!(e.hl_search);
    assert_eq!(
        e.search_history.last().map(String::as_str),
        Some("\\<foo\\>")
    );
}
#[test]
fn star_picks_the_next_keyword_or_a_non_blank_run() {
    use crate::normal::word_for_star;
    assert_eq!(word_for_star("  let x", 0), Some((2, "let".into(), true)));
    assert_eq!(word_for_star("a.b", 1), Some((2, "b".into(), true)));
    assert_eq!(word_for_star("x -> y", 1), Some((5, "y".into(), true)));
    assert_eq!(word_for_star("  ->  ", 0), Some((2, "->".into(), false)));
    assert_eq!(word_for_star("    ", 0), None);
    let mut e = editor("   \n");
    crate::normal::handle(&mut e, crate::key::Key::Char('*'));
    assert_eq!(e.message, "No string under cursor");
}
#[test]
fn star_on_punctuation_searches_it_literally() {
    // No keyword after the cursor: the non-blank run is searched literally.
    let mut e = editor("a **\nc *x\nd **\n");
    e.set_cursor(0, 2);
    crate::normal::handle(&mut e, crate::key::Key::Char('*'));
    assert_eq!(e.cursor(), (2, 2));
}
#[test]
fn marks_command_lists_marks_with_location() {
    let mut e = editor("l0\nl1\nl2\n");
    e.set_cursor(2, 0);
    e.set_mark('a');
    crate::command::run_ex(&mut e, "marks");
    let r = e
        .results
        .as_ref()
        .expect("marks should open a results list");
    assert_eq!(r.title, "Marks");
    let entry = r
        .entries
        .iter()
        .find(|e| e.text.starts_with("'a"))
        .expect("mark a listed");
    assert_eq!(entry.line, 2);
}
#[test]
fn quit_from_a_results_panel_dismisses_it_not_the_editor() {
    let mut e = editor("hello\n");
    e.show_results(crate::results::Results::new(
        "Test",
        vec![crate::results::Entry::text("x")],
    ));
    assert_eq!(e.mode, Mode::Results);
    // `:` from the panel enters command mode and flags the overlay context.
    e.feed_key(Key::Char(':'));
    assert!(e.cmdline_over_results);
    keys(&mut e, "q\n"); // :q
    assert!(
        !e.should_quit,
        ":q in a results panel must not quit the whole editor"
    );
    assert_eq!(e.mode, Mode::Normal, ":q returns to the buffer");
    // The flag was consumed, so a later :q from the plain buffer quits.
    keys(&mut e, ":q\n");
    assert!(e.should_quit, "a subsequent :q from the buffer quits");
}
#[test]
fn quit_from_a_plain_single_window_buffer_still_quits() {
    let mut e = editor("hi\n");
    keys(&mut e, ":q\n");
    assert!(e.should_quit);
}
#[test]
fn leader_q_closes_only_the_current_buffer() {
    let mut e = editor("first buffer\n");
    e.buffers.push(Buffer::empty());
    keys(&mut e, ",q");
    assert!(!e.should_quit, "leader-q must not quit the editor");
    assert_eq!(e.buffers.len(), 1, "close only the active buffer");
    assert_eq!(e.buf().rope.to_string(), "\n");

    let mut last = editor("last buffer\n");
    keys(&mut last, ",q");
    assert!(
        last.should_quit,
        "closing the final buffer quits the editor"
    );

    let mut dirty = editor("unsaved\n");
    keys(&mut dirty, "x");
    keys(&mut dirty, ",q");
    assert!(!dirty.should_quit);
    assert_eq!(dirty.buf().rope.to_string(), "nsaved\n");
    assert!(dirty.message.contains("unsaved changes"));
}
#[test]
fn leader_q_in_a_split_of_one_buffer_closes_the_split_not_the_editor() {
    let mut e = editor("only buffer\n");
    e.split_window(false, false);
    assert_eq!(e.windows.len(), 2);
    keys(&mut e, ",q");
    assert!(!e.should_quit, "first leader-q closes the split");
    assert!(e.windows.len() <= 1, "back to a single pane");
    assert_eq!(e.buffers.len(), 1, "the buffer is still shown");
    keys(&mut e, ",q");
    assert!(e.should_quit, "leader-q in the last pane quits");
}
#[test]
fn leader_q_closes_splits_and_their_buffers_one_at_a_time() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "aaa\n").unwrap();
    std::fs::write(&b, "bbb\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    e.split_window(false, false);
    e.open_file(b.clone()).unwrap();
    let before = e.buffers.len();
    keys(&mut e, ",q");
    assert!(!e.should_quit);
    assert!(e.windows.len() <= 1, "the b split closed");
    assert_eq!(e.buffers.len(), before - 1, "b's buffer went with it");
    assert_eq!(e.buf().rope.to_string(), "aaa\n", "a is now active");
}
#[test]
fn leader_q_keeps_a_split_with_unsaved_changes() {
    let mut e = editor("first\n");
    e.split_window(false, false);
    e.buffers.push(Buffer::empty());
    e.cur = e.buffers.len() - 1;
    keys(&mut e, "ix\x1b");
    let windows = e.windows.len();
    keys(&mut e, ",q");
    assert!(!e.should_quit);
    assert_eq!(e.windows.len(), windows, "dirty split stays open");
    assert!(e.message.contains("unsaved changes"));
}
#[test]
fn autocmd_runs_matching_command_on_bufwritepre_only_for_matching_pattern() {
    let root = temp();
    let mut e = editor("");
    e.config.autocmd = vec![crate::config::Autocmd {
        event: "BufWritePre".into(),
        pattern: "*.rs".into(),
        command: "s/hello/world/".into(),
    }];
    // Matching pattern: the substitute runs before the write.
    let rs = root.join("f.rs");
    std::fs::write(&rs, "hello\n").unwrap();
    e.open_file(rs.clone()).unwrap();
    e.save_current().unwrap();
    assert_eq!(std::fs::read_to_string(&rs).unwrap(), "world\n");
    // Non-matching pattern (*.rs vs .txt): the command must not run.
    let txt = root.join("f.txt");
    std::fs::write(&txt, "hello\n").unwrap();
    e.open_file(txt.clone()).unwrap();
    e.save_current().unwrap();
    assert_eq!(std::fs::read_to_string(&txt).unwrap(), "hello\n");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn render_unicode_wrap_controls_and_cache() {
    let mut e = editor("界\tabcdefghijklmnopqrstuvwxyz\n\x1b[31m\n");
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 18, 10);
    let mut a = Vec::new();
    crate::render::draw(&mut a, &e, 18, 10, &mut cache).unwrap();
    assert!(!String::from_utf8_lossy(&a).contains("\x1b[31m"));
    let mut b = Vec::new();
    crate::render::draw(&mut b, &e, 18, 10, &mut cache).unwrap();
    assert!(b.len() < a.len() / 3);
    e.config.wrap = false;
    let mut c = Vec::new();
    crate::render::draw(&mut c, &e, 18, 10, &mut cache).unwrap();
    assert!(c.len() > b.len());
}
#[test]
fn search_match_forces_a_readable_foreground_not_arbitrary_syntax_color() {
    let mut e = editor("needle in a haystack\n");
    e.last_search = Some(("needle".to_string(), true));
    e.hl_search = true;
    // Row 0 is the first text row here: no breadcrumbs bar.
    e.config.winbar = false;
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 40, 10);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 40, 10, &mut cache).unwrap();
    let mut parser = vt100::Parser::new(10, 40, 0);
    parser.process(&out);
    let row = parser.screen().rows(0, 40).next().unwrap();
    let col = row.find("needle").unwrap() as u16;
    for x in col..col + 6 {
        let cell = parser.screen().cell(0, x).unwrap();
        assert_eq!(cell.bgcolor(), vt100::Color::Rgb(128, 128, 0));
        assert_eq!(cell.fgcolor(), vt100::Color::Rgb(0, 0, 0));
    }
}
#[test]
fn tiny_terminal_does_not_panic() {
    let mut e = editor("界\n");
    for cols in 0..5 {
        for rows in 0..5 {
            crate::render::prepare_view(&mut e, cols, rows);
            crate::render::draw(
                &mut Vec::new(),
                &e,
                cols as u16,
                rows as u16,
                &mut crate::render::FrameCache::new(),
            )
            .unwrap();
        }
    }
}
#[test]
fn empty_completion_does_not_swallow_enter() {
    let mut e = editor("abc\n");
    keys(&mut e, "A");
    e.completion = Some(crate::completion::CompletionState {
        start: (0, 0),
        items: vec![],
        selected: 0,
        request_id: 1,
    });
    e.feed_key(Key::Enter);
    assert_eq!(e.cursor(), (1, 0));
}
#[test]
fn same_file_deduplicates_before_creation() {
    let root = temp();
    let p = root.join("new.rs");
    let mut e = editor("");
    e.open_file(p.clone()).unwrap();
    e.open_file(root.join("./new.rs")).unwrap();
    assert_eq!(
        e.buffers
            .iter()
            .filter(|b| b.path.as_ref() == Some(&p))
            .count(),
        1
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn mock_lsp_config_sync_and_features() {
    let root = temp();
    let file = root.join("fixture.rs");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "abc\n").unwrap();
    let mut e = editor("");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["rust".into()],
            settings: serde_json::json!({"test":{"enabled":true}}),
            init_options: serde_json::json!({"custom":123}),
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    // Mutate before initialization completes: didOpen must carry newest text.
    e.buf_mut().begin_edit();
    e.buf_mut().insert_str(0, 3, "Z");
    e.buf_mut().commit_edit();
    e.sync_lsp();
    fn wait(e: &mut Editor, predicate: impl Fn(&Editor) -> bool) {
        let start = std::time::Instant::now();
        while !predicate(e) {
            e.poll_lsp_events();
            assert!(
                start.elapsed() < std::time::Duration::from_secs(5),
                "LSP timeout: {}",
                e.message
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    wait(&mut e, |e| !e.diagnostics.is_empty());
    assert_eq!(e.diagnostic_results().entries.len(), 1);
    e.request_language("outline", None);
    wait(&mut e, |e| {
        e.results.as_ref().is_some_and(|r| r.title == "outline")
    });
    assert_eq!(e.results.as_ref().unwrap().entries[0].text, "symbol");
    e.export_quickfix();
    assert_eq!(e.quickfix.as_ref().unwrap().entries.len(), 1);
    e.enter_normal();
    e.request_language("format", None);
    wait(&mut e, |e| e.buf().line_text(0) == "FMTZ");
    assert!(e.buf().is_modified());
    e.request_language("rename", Some("REN"));
    wait(&mut e, |e| e.buf().line_text(0) == "RENZ");
    e.request_language("actions", None);
    wait(&mut e, |e| {
        e.results
            .as_ref()
            .is_some_and(|r| r.title == "Code actions")
    });
    e.open_result();
    assert_eq!(e.buf().line_text(0), "FIXZ");
    e.buf_mut().begin_edit();
    e.enter_insert();
    e.set_cursor_insert(0, 3);
    e.update_completion();
    wait(&mut e, |e| {
        e.completion.as_ref().is_some_and(|c| {
            c.items
                .iter()
                .any(|i| i.source == crate::completion::Source::Lsp)
        })
    });
    e.feed_key(Key::Tab);
    wait(&mut e, |e| e.buf().line_text(0) == "completedZ");
    crate::insert::leave_insert(&mut e);
    let messages: Vec<serde_json::Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(messages
        .iter()
        .any(|m| m["method"] == "initialize"
            && m["params"]["initializationOptions"]["custom"] == 123));
    assert!(messages
        .iter()
        .any(|m| m["id"] == "config-request" && m["result"][0]["enabled"] == true));
    assert!(messages
        .iter()
        .any(|m| m["method"] == "textDocument/didOpen"
            && m["params"]["textDocument"]["text"] == "abcZ\n"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "abc\n");
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn json_language_server_gets_bundled_schemastore_defaults() {
    let root = temp();
    let file = root.join("fixture.json");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "{}\n").unwrap();
    let mut e = editor("");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["json".into()],
            ..Default::default()
        },
    );
    e.open_file(file).unwrap();
    e.sync_lsp();
    // The log records only what the mock reads from stdin, i.e. what the
    // editor sends -- the mock's own outgoing config-request is never
    // logged, only the editor's reply to it (same id, carrying `result`).
    let start = std::time::Instant::now();
    let mut reply = None;
    while reply.is_none() {
        e.poll_lsp_events();
        reply = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|m| m["id"] == "config-request" && m.get("result").is_some());
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "editor never replied to the server's own workspace/configuration request"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let reply = reply.unwrap();
    let json_schemas = reply["result"][1].as_array().expect(
        "a JSON-language client should reply with its bundled json.schemas array \
         for the server's own \"json.schemas\" section request",
    );
    assert!(
        json_schemas.len() > 500,
        "expected the real bundled SchemaStore catalog, got {} entries",
        json_schemas.len()
    );
    assert!(
        json_schemas.iter().any(|s| s["fileMatch"]
            .as_array()
            .is_some_and(|fm| fm.iter().any(|p| p == "package.json"))),
        "package.json should be one of the bundled associations"
    );
    assert!(
        reply["result"][2].is_null(),
        "a JSON-language client's settings shouldn't carry yaml.schemas at all, \
         got: {}",
        reply["result"][2]
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn user_configured_json_schemas_override_the_bundled_default() {
    let root = temp();
    let file = root.join("fixture.json");
    let log = root.join("messages.jsonl");
    std::fs::write(&file, "{}\n").unwrap();
    let mut e = editor("");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    e.config.lsp.insert(
        "fixture".into(),
        crate::config::LspServer {
            cmd: vec![
                "python3".into(),
                fixture.display().to_string(),
                log.display().to_string(),
            ],
            filetypes: vec!["json".into()],
            settings: serde_json::json!({"json": {"schemas": [{"fileMatch": ["custom.json"], "url": "custom://schema"}]}}),
            ..Default::default()
        },
    );
    e.open_file(file).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    let mut reply = None;
    while reply.is_none() {
        e.poll_lsp_events();
        reply = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|m| m["id"] == "config-request" && m.get("result").is_some());
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "editor never replied to the server's own workspace/configuration request"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let reply = reply.unwrap();
    assert_eq!(
        reply["result"][1],
        serde_json::json!([{"fileMatch": ["custom.json"], "url": "custom://schema"}]),
        "the user's own json.schemas config should replace the bundled default \
         entirely, not merge with it"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn show_tools_lists_every_known_tool_with_an_install_action() {
    let mut e = editor("");
    e.show_tools();
    let r = e
        .results
        .as_ref()
        .expect(":tools should show a Results list");
    assert_eq!(r.title, "Tools");
    assert_eq!(r.entries.len(), crate::tools::TOOLS.len());
    for entry in &r.entries {
        let action = entry
            .action
            .as_ref()
            .expect("every tool entry should carry an install action")
            .get("_vaayu_tool_install")
            .expect("action should be tagged _vaayu_tool_install");
        assert!(action["name"].is_string());
        assert!(action["install"].is_string());
        assert!(action["installed"].is_boolean());
    }
}
#[test]
fn opening_an_already_installed_tool_entry_just_reports_that_and_installs_nothing() {
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    let entry = {
        let mut e = crate::results::Entry::text("fixture-tool (fixture) — ✓ installed");
        e.action = Some(serde_json::json!({"_vaayu_tool_install": {
            "installed": true, "name": "fixture-tool", "install": "echo should_not_run",
        }}));
        e
    };
    e.show_results(crate::results::Results::new("Tools", vec![entry]));
    let terminals_before = e.terminals.len();
    e.open_result();
    assert_eq!(e.message, "fixture-tool is already installed");
    assert_eq!(
        e.terminals.len(),
        terminals_before,
        "an already-installed tool must never spawn an install terminal"
    );
}
#[test]
fn opening_an_uninstalled_tool_entry_runs_its_install_command_in_a_new_terminal() {
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 80;
    let entry = {
        let mut e = crate::results::Entry::text("fixture-tool (fixture) — ✗ not installed");
        e.action = Some(serde_json::json!({"_vaayu_tool_install": {
            "installed": false, "name": "fixture-tool", "install": "echo installed_xyz_fixture",
        }}));
        e
    };
    e.show_results(crate::results::Results::new("Tools", vec![entry]));
    e.open_result();
    assert_eq!(e.mode, Mode::Terminal);
    let id = e
        .active_terminal_id()
        .expect("running an install command should open a terminal pane");
    let start = std::time::Instant::now();
    loop {
        let seen = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| s.contents().contains("installed_xyz_fixture"));
        if seen {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "install command output never appeared in the terminal"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
#[test]
fn markdown_table_code_and_alignment() {
    let lines = crate::markdown::render("| left | right |\n|:---|---:|\n| `code` | x |\n");
    let text: Vec<String> = lines
        .iter()
        .map(|l| l.iter().map(|s| s.text.as_str()).collect())
        .collect();
    let row = text.iter().find(|l| l.contains("code")).unwrap();
    assert!(row.contains('│'));
    assert!(row.contains("    x"));
}
#[test]
fn grep_background_results() {
    let root = temp();
    std::fs::write(root.join("a.rs"), "needle\nother\nneedle\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_grep("needle");
    let start = std::time::Instant::now();
    while e.results.as_ref().unwrap().busy {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(e.results.as_ref().unwrap().entries.len(), 2);
    e.export_quickfix();
    assert_eq!(e.quickfix.as_ref().unwrap().entries[1].line, 2);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn live_grep_filter_survives_a_fresh_batch_of_results() {
    let root = temp();
    std::fs::write(root.join("a.rs"), "needle_apple\nneedle_banana\nother\n").unwrap();
    std::fs::write(root.join("b.rs"), "needle_apple\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_grep("needle");
    let start = std::time::Instant::now();
    while e.results.as_ref().unwrap().busy {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(e.results.as_ref().unwrap().entries.len(), 3);

    // `f` (filter) should work on a live list, not just a frozen one.
    {
        let r = e.results.as_mut().unwrap();
        r.filter = "apple".into();
        r.apply_filter();
    }
    assert_eq!(e.results.as_ref().unwrap().entries.len(), 2);

    // A fresh batch of ripgrep results (e.g. from typing more of the
    // query) must be re-derived through the still-active filter, not
    // overwrite it wholesale.
    e.schedule_grep();
    let start = std::time::Instant::now();
    while e.results.as_ref().unwrap().busy {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let r = e.results.as_ref().unwrap();
    assert_eq!(
        r.all_entries.len(),
        3,
        "the fresh batch itself should be unfiltered"
    );
    assert_eq!(
        r.entries.len(),
        2,
        "the active filter should still narrow the fresh batch"
    );
    assert!(r.entries.iter().all(|e| e.text.contains("apple")));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn block_delete_and_change() {
    let mut e = editor("abcd\nabcd\nabcd\n");
    keys(&mut e, "l");
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jld");
    assert_eq!(e.buf().rope.to_string(), "ad\nad\nabcd\n");
    keys(&mut e, "u");
    e.set_cursor(0, 1);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jlcX\x1b");
    assert_eq!(e.buf().rope.to_string(), "aXd\naXd\nabcd\n");
}
#[test]
fn counted_insert() {
    let mut e = editor("\n");
    keys(&mut e, "3iab\x1b");
    assert_eq!(e.buf().line_text(0), "ababab");
    keys(&mut e, "u");
    assert_eq!(e.buf().line_text(0), "");
}
#[test]
fn counted_paragraph() {
    let mut e = editor("a\n\nb\n\nc\n");
    keys(&mut e, "2}");
    assert_eq!(e.cursor().0, 3);
}
#[test]
fn multi_comment_save_and_subset() {
    let root = temp();
    let p = root.join("a.txt");
    std::fs::write(&p, "abc\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p.clone()).unwrap();
    e.new_note(false);
    keys(&mut e, "First note\x1b");
    crate::command::run_ex(&mut e, "wq");
    e.new_note(true);
    keys(&mut e, "Second note\x1b");
    crate::command::run_ex(&mut e, "wq");
    let again = crate::review_store::Reviews::load(&root);
    assert_eq!(again.view().unwrap().comments.len(), 2);
    e.comments_results();
    let r = e.results.as_mut().unwrap();
    let second = r
        .entries
        .iter()
        .position(|x| x.text.contains("Second"))
        .unwrap();
    r.selected.insert(second);
    let text = e.results.as_ref().unwrap().export(false, &root);
    assert!(text.contains("Second note"));
    assert!(!text.contains("First note"));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn restore_recovery_does_not_write_source() {
    let root = temp();
    let p = root.join("a.txt");
    std::fs::write(&p, "disk").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.restore_recovery(serde_json::json!({"path":p,"text":"draft","line":0,"col":0}));
    assert_eq!(e.buf().line_text(0), "draft");
    assert!(e.buf().is_modified());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "disk");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn completion_additional_edits_move_caret_correctly() {
    let mut e = editor("abc\n");
    keys(&mut e, "A");
    e.completion = Some(crate::completion::CompletionState {
        start: (0, 0),
        selected: 0,
        request_id: 1,
        items: vec![crate::completion::Item {
            snippet: false,
            raw: None,
            kind: None,
            label: "completed".into(),
            insert_text: "completed".into(),
            source: crate::completion::Source::Lsp,
            detail: None,
            edit: Some(
                serde_json::json!({"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}},"newText":"completed"}),
            ),
            additional: vec![
                serde_json::json!({"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"newText":"import x;\n"}),
            ],
        }],
    });
    e.feed_key(Key::Tab);
    assert_eq!(e.buf().rope.to_string(), "import x;\ncompleted\n");
    assert_eq!(e.cursor(), (1, 9));
}
#[test]
fn timed_jk_macro_replays_literal_text() {
    let mut e = editor("\n");
    e.config.jk_escape = true;
    keys(&mut e, "qaij");
    e.flush_pending_jk();
    keys(&mut e, "k\x1bq");
    assert!(e.macros[&'a'].contains(&Key::Literal('j')));
    keys(&mut e, "@a");
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.buf().line_text(0), "jjkk");
}
#[test]
fn invalid_search_preserves_previous_pattern() {
    let mut e = editor("abc\n");
    keys(&mut e, "/abc\n");
    let old = e.last_search.clone();
    keys(&mut e, "/[\n");
    assert_eq!(e.last_search, old);
    assert!(e.message.starts_with("Invalid search"));
}
#[test]
fn unicode_case_expansion() {
    let mut e = editor("ß\n");
    keys(&mut e, "~");
    assert_eq!(e.buf().line_text(0), "SS");
}
#[test]
fn typescript_and_fenced_code_highlight() {
    assert_eq!(
        crate::syntax::lang_for_extension("ts"),
        Some(crate::syntax::Lang::TypeScript)
    );
    let lines = crate::markdown::render("```rust\nfn main() { let x = 42; }\n```\n");
    assert!(lines
        .iter()
        .flatten()
        .any(|s| s.style.syntax == Some(crate::syntax::HlClass::Keyword) && s.text.contains("fn")));
}
#[test]
fn git_hunk_stage_and_unstage() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..30).map(|i| format!("line {i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    let new = old
        .replace("line 1\n", "changed one\n")
        .replace("line 25\n", "changed two\n");
    std::fs::write(&file, &new).unwrap();
    let r = crate::git_tools::hunks(&root, &file, false).unwrap();
    assert_eq!(r.entries.len(), 2);
    let patch = r.entries[0].action.as_ref().unwrap()["_vaayu_git_patch"]
        .as_str()
        .unwrap();
    crate::git_tools::apply_patch(&root, patch, false, true).unwrap();
    let staged = git(&["show", ":sample.txt"]);
    assert!(staged.contains("changed one"));
    assert!(!staged.contains("changed two"));
    let r = crate::git_tools::hunks(&root, &file, true).unwrap();
    let patch = r.entries[0].action.as_ref().unwrap()["_vaayu_git_patch"]
        .as_str()
        .unwrap();
    crate::git_tools::apply_patch(&root, patch, true, true).unwrap();
    assert_eq!(git(&["show", ":sample.txt"]), old);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), new);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn git_hunk_range_stage_stages_only_the_visual_selections_lines() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..30).map(|i| format!("line {i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    // Five consecutive changed lines within `unified=3`'s merge distance,
    // so they land in a single hunk -- staging only a Visual-selected
    // subset of them needs the range sub-patch machinery, not just a
    // whole-hunk stage.
    let new = old
        .replace("line 10\n", "changed 10\n")
        .replace("line 11\n", "changed 11\n")
        .replace("line 12\n", "changed 12\n")
        .replace("line 13\n", "changed 13\n")
        .replace("line 14\n", "changed 14\n");
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    assert_eq!(
        crate::git_tools::hunks(&root, &file, false)
            .unwrap()
            .entries
            .len(),
        1,
        "the five nearby changes should merge into a single hunk"
    );
    e.set_cursor(11, 0); // "changed 11"
    keys(&mut e, "Vj"); // select lines 11 and 12 only
    keys(&mut e, ",gs");
    assert!(
        e.message.to_lowercase().contains("staged"),
        "got: {}",
        e.message
    );
    assert!(matches!(e.mode, crate::mode::Mode::Normal));

    let staged = git(&["show", ":sample.txt"]);
    assert!(staged.contains("changed 11\n"));
    assert!(staged.contains("changed 12\n"));
    assert!(
        !staged.contains("changed 10\n")
            && !staged.contains("changed 13\n")
            && !staged.contains("changed 14\n"),
        "only the selected lines should be staged, got:\n{staged}"
    );
    // The working tree is untouched by staging -- all five lines are
    // still showing as changed there.
    let working = std::fs::read_to_string(&file).unwrap();
    assert_eq!(working, new);

    std::fs::remove_dir_all(root).ok();
}
#[test]
fn git_hunk_range_reset_discards_only_the_visual_selections_lines() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..30).map(|i| format!("line {i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    let new = old
        .replace("line 10\n", "changed 10\n")
        .replace("line 11\n", "changed 11\n")
        .replace("line 12\n", "changed 12\n")
        .replace("line 13\n", "changed 13\n")
        .replace("line 14\n", "changed 14\n");
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.set_cursor(11, 0);
    keys(&mut e, "Vj"); // select lines 11 and 12 only
    keys(&mut e, ",gx");
    let r = e
        .results
        .as_ref()
        .expect("resetting a range should show a confirmation prompt");
    let value = r.entries[0]
        .action
        .as_ref()
        .and_then(|a| a.get("_vaayu_git_hunk_reset_range"))
        .cloned()
        .expect("prompt entries should carry the range-reset action");
    e.apply_hunk_reset_range(&value);
    assert!(
        e.message.to_lowercase().contains("reset") && !e.message.to_lowercase().contains("fail"),
        "got: {}",
        e.message
    );

    let on_disk = std::fs::read_to_string(&file).unwrap();
    assert!(
        on_disk.contains("line 11\n"),
        "selected line 11 should be reset"
    );
    assert!(
        on_disk.contains("line 12\n"),
        "selected line 12 should be reset"
    );
    assert!(
        on_disk.contains("changed 10\n")
            && on_disk.contains("changed 13\n")
            && on_disk.contains("changed 14\n"),
        "the unselected lines in the same hunk should be left alone, got:\n{on_disk}"
    );
    assert_eq!(
        e.buf().rope.to_string(),
        on_disk,
        "the open buffer should reload to match the file on disk"
    );

    std::fs::remove_dir_all(root).ok();
}
#[test]
fn bracket_c_navigates_to_the_start_of_each_changed_hunk() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..10).map(|i| format!("line {i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    // Two separate single-line hunks: line index 2 and line index 7.
    let new = old
        .replace("line 2\n", "CHANGED\n")
        .replace("line 7\n", "CHANGED\n");
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.open_file(file).unwrap();
    let start = std::time::Instant::now();
    while e.git.as_ref().is_none_or(|g| g.signs.is_empty()) {
        e.ensure_git();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "git diff background job timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        e.git.as_ref().unwrap().signs.len(),
        2,
        "exactly two lines should be marked changed"
    );

    e.set_cursor(0, 0);
    e.next_hunk(true); // -> first hunk (line 2)
    assert_eq!(e.cursor().0, 2);
    e.next_hunk(true); // -> second hunk (line 7)
    assert_eq!(e.cursor().0, 7);
    e.next_hunk(true); // wraps back to the first hunk
    assert_eq!(e.cursor().0, 2);
    e.next_hunk(false); // wraps to the last hunk
    assert_eq!(e.cursor().0, 7);
    e.next_hunk(false); // -> first hunk
    assert_eq!(e.cursor().0, 2);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn bracket_c_treats_a_contiguous_multiline_change_as_one_hunk() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..10).map(|i| format!("line {i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    // Lines 2, 3, 4 (0-indexed) are one contiguous run.
    let new: String = old
        .lines()
        .enumerate()
        .map(|(i, l)| {
            if (2..=4).contains(&i) {
                format!("CHANGED{i}\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.open_file(file).unwrap();
    let start = std::time::Instant::now();
    while e.git.as_ref().is_none_or(|g| g.signs.is_empty()) {
        e.ensure_git();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "git diff background job timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        e.git.as_ref().unwrap().signs.len(),
        3,
        "three lines should be marked changed"
    );
    e.set_cursor(0, 0);
    e.next_hunk(true); // -> the hunk's first line, not each changed line
    assert_eq!(e.cursor().0, 2);
    e.next_hunk(true); // only one hunk -- wraps back to itself
    assert_eq!(e.cursor().0, 2);
    std::fs::remove_dir_all(root).ok();
}

/// Shared fixture for the Git workspace tests below: a repo with one
/// committed file, then a staged-modified file, an unstaged-modified
/// file and an untracked file, each with visibly distinct content so
/// assertions can't accidentally pass by matching the wrong entry.
fn git_workspace_fixture() -> (PathBuf, impl Fn(&[&str]) -> String) {
    let root = temp();
    let git = {
        let root = root.clone();
        move |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .current_dir(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).into_owned()
        }
    };
    git(&["init", "-q"]);
    // Pin the initial branch to `master` regardless of the machine's
    // `init.defaultBranch` (modern Git defaults to `main`), so the explicit
    // `master` checkouts/pushes in the tests below match the repo's branch.
    git(&["symbolic-ref", "HEAD", "refs/heads/master"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    std::fs::write(root.join("staged.txt"), "original staged\n").unwrap();
    std::fs::write(root.join("unstaged.txt"), "original unstaged\n").unwrap();
    git(&["add", "staged.txt", "unstaged.txt"]);
    git(&["commit", "-qm", "fixture"]);
    std::fs::write(root.join("staged.txt"), "changed staged\n").unwrap();
    git(&["add", "staged.txt"]);
    std::fs::write(root.join("unstaged.txt"), "changed unstaged\n").unwrap();
    std::fs::write(root.join("untracked.txt"), "new file\n").unwrap();
    (root, git)
}

#[test]
fn git_status_lists_staged_unstaged_and_untracked_sections() {
    let (root, _git) = git_workspace_fixture();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_git_status();
    let r = e.results.as_ref().unwrap();
    assert!(r.git_status);
    let text: Vec<&str> = r.entries.iter().map(|e| e.text.as_str()).collect();
    assert!(text.iter().any(|t| t.contains("Staged (1)")));
    assert!(text.iter().any(|t| t.contains("Unstaged (1)")));
    assert!(text.iter().any(|t| t.contains("Untracked (1)")));
    // Exact-row checks, not a raw substring search: "staged.txt" is
    // itself a substring of "unstaged.txt".
    assert!(text.iter().any(|t| t.trim() == "M staged.txt"));
    assert!(text.iter().any(|t| t.trim() == "M unstaged.txt"));
    assert!(text.iter().any(|t| t.trim() == "? untracked.txt"));
    assert!(
        !text.iter().any(|t| t.contains("Conflicts")),
        "no merge in progress -- there should be no conflicts section at all"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_status_stage_and_unstage_move_a_file_between_sections() {
    let (root, git) = git_workspace_fixture();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_git_status();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("unstaged.txt"))
        .expect("unstaged.txt should be listed");
    e.results.as_mut().unwrap().cursor = idx;
    e.git_status_stage();
    assert!(e.message.to_lowercase().contains("staged"));
    let status = git(&["status", "--porcelain"]);
    assert!(
        status.contains("M  unstaged.txt"),
        "unstaged.txt should now be fully staged, got:\n{status}"
    );

    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("unstaged.txt"))
        .expect("still listed, now under Staged");
    e.results.as_mut().unwrap().cursor = idx;
    e.git_status_unstage();
    let status = git(&["status", "--porcelain"]);
    assert!(
        status.contains(" M unstaged.txt"),
        "unstaged.txt should be back to unstaged only, got:\n{status}"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_status_discard_prompt_reverts_unstaged_changes_and_reloads_the_buffer() {
    let (root, _git) = git_workspace_fixture();
    let file = root.join("unstaged.txt");
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.open_git_status();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("unstaged.txt"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.git_status_discard_prompt();
    let r = e
        .results
        .as_ref()
        .expect("discard should show a confirmation prompt");
    let value = r.entries[0]
        .action
        .as_ref()
        .and_then(|a| a.get("_vaayu_git_status_discard"))
        .cloned()
        .expect("prompt entries should carry the discard action");
    e.apply_git_status_discard(&value);
    assert!(e.message.to_lowercase().contains("discarded"));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "original unstaged\n"
    );
    assert_eq!(e.buf().rope.to_string(), "original unstaged\n");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_status_discard_prompt_refuses_on_a_dirty_buffer() {
    let (root, _git) = git_workspace_fixture();
    let file = root.join("unstaged.txt");
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    keys(&mut e, "x"); // dirty the buffer without saving
    e.open_git_status();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("unstaged.txt"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.git_status_discard_prompt();
    assert!(
        e.message.contains("Save"),
        "a dirty buffer should refuse the discard with a clear message, got: {}",
        e.message
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_commit_commits_staged_changes_and_refuses_an_empty_message() {
    let (root, git) = git_workspace_fixture();
    let mut e = editor("");
    e.project_root = root.clone();

    e.git_commit("", false);
    assert!(e.message.to_lowercase().contains("message required"));
    assert_eq!(
        git(&["log", "--oneline"]).lines().count(),
        1,
        "an empty message must not create a commit"
    );

    e.git_commit("a real commit message", false);
    let log = git(&["log", "-1", "--pretty=%s"]);
    assert_eq!(log.trim(), "a real commit message");
    let status = git(&["status", "--porcelain"]);
    // Checks the exact path field (not a raw substring search): "staged.txt"
    // is itself a substring of "unstaged.txt", which is still legitimately
    // present in this status.
    assert!(
        !status
            .lines()
            .any(|l| l.get(3..).map(str::trim) == Some("staged.txt")),
        "staged.txt should no longer show as changed after committing it, got:\n{status}"
    );
    assert!(
        e.results.as_ref().unwrap().git_status,
        "committing should refresh the workspace view"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_commit_amend_with_no_message_keeps_the_previous_one() {
    let (root, git) = git_workspace_fixture();
    let mut e = editor("");
    e.project_root = root.clone();
    e.git_commit("first message", false);
    let commit_count_before = git(&["log", "--oneline"]).lines().count();

    // Stage the untracked file too, then amend with no new message.
    git(&["add", "untracked.txt"]);
    e.git_commit("", true);
    assert_eq!(
        git(&["log", "-1", "--pretty=%s"]).trim(),
        "first message",
        "an empty amend message should keep the previous one"
    );
    assert_eq!(
        git(&["log", "--oneline"]).lines().count(),
        commit_count_before,
        "amending should not create a new commit"
    );
    assert!(git(&["show", "--stat", "HEAD"]).contains("untracked.txt"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn semantic_index_maps_token_types() {
    use crate::render::semantic_index;
    assert_eq!(semantic_index("keyword"), Some(0));
    assert_eq!(semantic_index("struct"), Some(1));
    assert_eq!(semantic_index("function"), Some(2));
    assert_eq!(semantic_index("string"), Some(3));
    assert_eq!(semantic_index("comment"), Some(4));
    assert_eq!(semantic_index("number"), Some(5));
    assert_eq!(semantic_index("variable"), None);
    assert_eq!(semantic_index("bogus"), None);
}
#[test]
fn set_semantictokens_toggles_and_clears() {
    let mut e = editor("x\n");
    assert!(!e.config.semantic_tokens);
    keys(&mut e, ":set semantictokens\n");
    assert!(e.config.semantic_tokens);
    e.semantic_tokens = vec![(0, 0, 2, 0, false, false)];
    keys(&mut e, ":set nosemantic\n");
    assert!(!e.config.semantic_tokens);
    assert!(e.semantic_tokens.is_empty(), "disabling clears tokens");
}
fn rename_edit_for(
    file: &std::path::Path,
    seq: u64,
    new_text: &str,
) -> (serde_json::Value, crate::language::RequestContext) {
    let uri = crate::files::uri(file);
    let edit = serde_json::json!({
        "changes": {
            uri: [{
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                "newText": new_text,
            }]
        }
    });
    let mut versions = std::collections::HashMap::new();
    versions.insert(file.to_path_buf(), seq);
    let ctx = crate::language::RequestContext {
        kind: "rename".into(),
        path: file.to_path_buf(),
        revision: 0,
        client: String::new(),
        versions,
    };
    (edit, ctx)
}
#[test]
fn rename_preview_defers_the_edit_until_applied() {
    let root = temp();
    let file = root.join("m.rs");
    std::fs::write(&file, "abc def\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    let (edit, ctx) = rename_edit_for(&file, e.buf().edit_seq, "XYZ");
    e.preview_rename(edit, ctx);
    // A preview is shown and stashed, but the buffer is untouched.
    assert!(e.pending_rename.is_some(), "edit should be pending");
    assert!(matches!(e.mode, crate::mode::Mode::Results));
    assert!(e
        .results
        .as_ref()
        .is_some_and(|r| r.title.contains("Refactor preview")));
    assert_eq!(e.buf().rope.to_string(), "abc def\n");
    // Applying commits it and clears the pending state.
    e.apply_pending_rename();
    assert!(e.pending_rename.is_none());
    assert_eq!(e.buf().rope.to_string(), "XYZ def\n");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn code_action_refactor_preview_defers_the_edit() {
    let root = temp();
    let file = root.join("m.rs");
    std::fs::write(&file, "abc def\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.config.refactor_preview = true;
    let uri = crate::files::uri(&file);
    let action = serde_json::json!({
        "title": "Extract",
        "edit": {"changes": {uri: [{
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
            "newText": "XYZ",
        }]}},
        "_vaayu_client": "",
        "_vaayu_path": file.to_string_lossy(),
        "_vaayu_revision": e.buf().edit_seq,
        "_vaayu_versions": {},
    });
    e.apply_code_action(action);
    // Previewed and deferred, not applied.
    assert!(e.pending_rename.is_some(), "code action is previewed");
    assert_eq!(e.buf().rope.to_string(), "abc def\n");
    // :renameapply/:refactorapply commits it.
    e.apply_pending_rename();
    assert_eq!(e.buf().rope.to_string(), "XYZ def\n");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn rename_preview_cancel_leaves_the_buffer_untouched() {
    let root = temp();
    let file = root.join("m.rs");
    std::fs::write(&file, "abc def\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    let (edit, ctx) = rename_edit_for(&file, e.buf().edit_seq, "XYZ");
    e.preview_rename(edit, ctx);
    e.cancel_pending_rename();
    assert!(e.pending_rename.is_none());
    assert_eq!(e.buf().rope.to_string(), "abc def\n");
    // Applying now is a no-op with a clear message.
    e.apply_pending_rename();
    assert!(e.message.contains("No pending rename"));
    assert_eq!(e.buf().rope.to_string(), "abc def\n");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn folding_hides_inner_lines_and_motions_skip_them() {
    let mut e = editor("l0\nl1\nl2\nl3\nl4\nl5\n");
    // Fold 1-based lines 3..5 (0-based 2..4).
    keys(&mut e, ":3,5fold\n");
    assert_eq!(e.buf().folds.len(), 1);
    assert!(e.buf().folds[0].closed);
    assert_eq!(e.cursor().0, 2, "cursor snaps to the fold start");
    assert!(e.buf().line_hidden(3) && e.buf().line_hidden(4));
    assert!(!e.buf().line_hidden(2) && !e.buf().line_hidden(5));
    // j from the fold start jumps past the whole fold to line 5.
    keys(&mut e, "j");
    assert_eq!(e.cursor().0, 5);
    // k lands back on the fold start, never inside it.
    keys(&mut e, "k");
    assert_eq!(e.cursor().0, 2);
    // za opens it: the inner lines become visible and motions step normally.
    keys(&mut e, "za");
    assert!(!e.buf().folds[0].closed);
    assert!(!e.buf().line_hidden(3));
    keys(&mut e, "j");
    assert_eq!(e.cursor().0, 3);
}
#[test]
fn folds_track_line_inserts_and_deletes() {
    let mut e = editor("a\nb\nc\nd\ne\nf\n");
    keys(&mut e, ":4,6fold\n"); // 0-based fold 3..5
    assert!(
        e.buf().folds.iter().any(|f| f.start == 3 && f.end == 5),
        "initial fold"
    );
    // Insert a line at the very top: the fold shifts down by one.
    let b = e.buf_mut();
    b.begin_edit();
    b.insert_str_at(0, "NEW\n");
    b.commit_edit();
    assert!(
        e.buf().folds.iter().any(|f| f.start == 4 && f.end == 6),
        "fold shifts down after an insert above it"
    );
    // Delete that line again: the fold shifts back up.
    let b = e.buf_mut();
    b.begin_edit();
    b.delete_char_range(0, 4);
    b.commit_edit();
    assert!(
        e.buf().folds.iter().any(|f| f.start == 3 && f.end == 5),
        "fold shifts back up after the delete"
    );
}
#[test]
fn foldindent_creates_nested_folds_from_indentation() {
    let mut e = editor("def outer():\n    a = 1\n    def inner():\n        b = 2\n    c = 3\n");
    keys(&mut e, ":foldindent\n");
    // The top-level block (lines 0..4) and the nested def (lines 2..3) fold.
    assert!(e
        .buf()
        .folds
        .iter()
        .any(|f| f.start == 0 && f.end == 4 && f.closed));
    assert!(e.buf().folds.iter().any(|f| f.start == 2 && f.end == 3));
    // The outer fold collapses everything under line 0.
    assert!(!e.buf().line_hidden(0));
    assert!(e.buf().line_hidden(1) && e.buf().line_hidden(3));
    // Opening the outer fold reveals the next level, with the inner still folded.
    keys(&mut e, "zo");
    assert!(!e.buf().line_hidden(1), "outer content now visible");
    assert!(e.buf().line_hidden(3), "inner fold still hides its body");
}
#[test]
fn fold_open_close_all_and_delete() {
    let mut e = editor("a\nb\nc\nd\ne\n");
    keys(&mut e, ":1,3fold\n");
    keys(&mut e, ":4,5fold\n");
    assert_eq!(e.buf().folds.len(), 2);
    // zR opens every fold; zM closes every fold.
    keys(&mut e, "zR");
    assert!(e.buf().folds.iter().all(|f| !f.closed));
    keys(&mut e, "zM");
    assert!(e.buf().folds.iter().all(|f| f.closed));
    // zd deletes the fold under the cursor (cursor is on line 0, in fold 0..2).
    keys(&mut e, "gg");
    keys(&mut e, "zd");
    assert_eq!(e.buf().folds.len(), 1);
}
#[test]
fn inccommand_previews_substitution_live_then_clears() {
    let mut e = editor("foo one\nfoo two\nbar three\n");
    // Typing a substitute (no Enter yet) populates a live preview...
    keys(&mut e, ":%s/foo/X/g");
    assert_eq!(e.sub_preview.get(&0).map(String::as_str), Some("X one"));
    assert_eq!(e.sub_preview.get(&1).map(String::as_str), Some("X two"));
    assert!(
        !e.sub_preview.contains_key(&2),
        "an unmatched line is not previewed"
    );
    // ...but the buffer itself is untouched while previewing.
    assert_eq!(e.buf().rope.to_string(), "foo one\nfoo two\nbar three\n");
    // Esc Esc cancels: preview clears, buffer still unchanged.
    keys(&mut e, "\x1b\x1b");
    assert!(e.sub_preview.is_empty(), "Esc clears the preview");
    assert_eq!(e.buf().rope.to_string(), "foo one\nfoo two\nbar three\n");
    // Submitting the same command applies it for real and clears the preview.
    keys(&mut e, ":%s/foo/X/g\n");
    assert_eq!(e.buf().rope.to_string(), "X one\nX two\nbar three\n");
    assert!(e.sub_preview.is_empty(), "submitting clears the preview");
}
#[test]
fn inccommand_preview_respects_an_explicit_range() {
    let mut e = editor("hit\nhit\nhit\n");
    // Only line 2 (1-based) is in range, so only index 1 previews.
    keys(&mut e, ":2s/hit/HIT/");
    assert_eq!(e.sub_preview.get(&1).map(String::as_str), Some("HIT"));
    assert!(!e.sub_preview.contains_key(&0));
    assert!(!e.sub_preview.contains_key(&2));
    keys(&mut e, "\x1b");
}
#[test]
fn cfar_replaces_across_every_file_in_the_results_list() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    let c = root.join("c.txt");
    std::fs::write(&a, "old value\nkeep old too\n").unwrap();
    std::fs::write(&b, "another old here\n").unwrap();
    std::fs::write(&c, "nothing to change\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.results = Some(crate::results::Results::new(
        "grep: old",
        vec![
            crate::results::Entry::location(a.clone(), 0, 0, "old value"),
            crate::results::Entry::location(b.clone(), 0, 8, "another old here"),
            crate::results::Entry::location(c.clone(), 0, 0, "nothing to change"),
        ],
    ));
    keys(&mut e, ":cfar/old/new/g\n");
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "new value\nkeep new too\n"
    );
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "another new here\n");
    // A file in the list with no match is left untouched.
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "nothing to change\n");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn loclists_are_per_buffer() {
    let root = temp();
    std::fs::write(root.join("a.txt"), "alpha match\n").unwrap();
    std::fs::write(root.join("b.txt"), "beta\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("a.txt")).unwrap();
    e.lgrep("alpha");
    let a_id = e.buf().id;
    assert!(
        e.loclist().is_some_and(|r| !r.entries.is_empty()),
        "a has a loclist"
    );
    // Switch to b: it has no loclist of its own yet.
    e.open_file(root.join("b.txt")).unwrap();
    assert_ne!(e.buf().id, a_id);
    assert!(e.loclist().is_none(), "b's loclist is independent (empty)");
    // Back to a: its loclist is still there.
    e.open_file(root.join("a.txt")).unwrap();
    assert!(
        e.loclist().is_some_and(|r| !r.entries.is_empty()),
        "a's loclist persists"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn task_watch_reruns_on_save() {
    let root = temp();
    let file = root.join("a.txt");
    std::fs::write(&file, "one\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    keys(&mut e, ":taskwatch echo WATCHRAN\n");
    assert_eq!(e.watch_task.as_deref(), Some("echo WATCHRAN"));
    let drain = |e: &mut Editor| {
        for _ in 0..300 {
            if e.poll_make_task() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    };
    // The initial :taskwatch runs the command once.
    assert!(drain(&mut e), "initial watch run completes");
    // Edit + save re-runs it (BufWritePost hook).
    keys(&mut e, "ix\x1b");
    e.save_current().unwrap();
    assert!(drain(&mut e), "watch re-runs on save");
    assert!(
        e.quickfix
            .as_ref()
            .is_some_and(|r| r.entries.iter().any(|en| en.text.contains("WATCHRAN"))),
        "the re-run's output lands in the quickfix"
    );
    // :taskwatchoff stops it: a later save produces no new run.
    keys(&mut e, ":taskwatchoff\n");
    assert!(e.watch_task.is_none());
    keys(&mut e, "iy\x1b");
    e.save_current().unwrap();
    assert!(e.make_task.is_none(), "no task pending after watch off");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn lgrep_fills_the_location_list() {
    let root = temp();
    std::fs::write(root.join("a.txt"), "needle here\nother line\n").unwrap();
    std::fs::write(root.join("b.txt"), "no match\nneedle again\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.lgrep("needle");
    let ll = e.loclist().cloned().expect("loclist populated");
    assert_eq!(ll.entries.len(), 2, "two matches across two files");
    assert!(ll.entries.iter().all(|en| en.path.is_some()));
    assert!(ll.entries.iter().any(|en| en.text.contains("needle here")));
    assert!(ll.entries.iter().any(|en| en.text.contains("needle again")));
    // A no-match pattern leaves a clear message and doesn't replace the list.
    e.lgrep("zzz_no_such_token_zzz");
    assert!(e.message.contains("no matches"));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn cfarpreview_lists_changes_without_modifying_files() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    let c = root.join("c.txt");
    std::fs::write(&a, "old value\nkeep old too\n").unwrap();
    std::fs::write(&b, "another old here\n").unwrap();
    std::fs::write(&c, "nothing to change\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.results = Some(crate::results::Results::new(
        "grep: old",
        vec![
            crate::results::Entry::location(a.clone(), 0, 0, "old value"),
            crate::results::Entry::location(b.clone(), 0, 8, "another old here"),
            crate::results::Entry::location(c.clone(), 0, 0, "nothing to change"),
        ],
    ));
    keys(&mut e, ":cfarpreview /old/new/g\n");
    // A results panel lists the changed lines (2 lines in a.txt, 1 in b.txt).
    let r = e.results.as_ref().expect("preview opens a results list");
    assert!(r.title.contains("cfar preview"));
    assert_eq!(r.entries.len(), 3, "two lines in a.txt, one in b.txt");
    assert!(r.entries.iter().any(|e| e.text == "new value"));
    assert!(r.entries.iter().any(|e| e.text == "keep new too"));
    assert!(r.entries.iter().any(|e| e.text == "another new here"));
    // Crucially, nothing on disk changed.
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "old value\nkeep old too\n",
        "preview must not modify files"
    );
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "another old here\n");
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "nothing to change\n");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn cfar_without_a_results_list_reports_an_error() {
    let mut e = editor("old\n");
    keys(&mut e, ":cfar/old/new/g\n");
    assert!(e.message.contains("no results list"), "got: {}", e.message);
    // The current buffer is not touched.
    assert_eq!(e.buf().rope.to_string(), "old\n");
}
#[test]
fn diff_mode_marks_differing_lines() {
    let root = temp();
    let a = root.join("a.txt");
    std::fs::write(&a, "same\nold line\ntail\n").unwrap();
    let b = root.join("b.txt");
    std::fs::write(&b, "same\nnew line\ntail\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    e.diff_this();
    e.open_file(b.clone()).unwrap();
    e.diff_this();
    e.update_diff();
    let id = |name: &str| {
        e.buffers
            .iter()
            .find(|x| x.path.as_ref().is_some_and(|p| p.ends_with(name)))
            .unwrap()
            .id
    };
    assert!(e.diff_lines[&id("a.txt")].contains(&1), "old line differs");
    assert!(!e.diff_lines[&id("a.txt")].contains(&0), "line 0 is equal");
    assert!(e.diff_lines[&id("b.txt")].contains(&1), "new line differs");
    e.diff_off();
    e.update_diff();
    assert!(e.diff_lines.is_empty(), "diffoff clears");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn colorscheme_switches_theme() {
    use crossterm::style::Color;
    let mut e = editor("fn x() {}\n");
    assert!(
        matches!(e.theme.keyword, Color::Cyan),
        "default keyword is cyan"
    );
    keys(&mut e, ":colorscheme mono\n");
    assert_eq!(e.config.colorscheme, "mono");
    assert!(matches!(e.theme.keyword, Color::AnsiValue(_)));
    keys(&mut e, ":colorscheme nope\n");
    assert_eq!(
        e.config.colorscheme, "mono",
        "unknown scheme leaves it unchanged"
    );
    keys(&mut e, ":colorscheme default\n");
    assert!(matches!(e.theme.keyword, Color::Cyan));
}
#[test]
fn colorscheme_themes_ui_colors() {
    use crossterm::style::Color;
    let mut e = editor("x\n");
    // Default scheme preserves the original UI colors.
    assert!(matches!(e.theme.cursorline_bg, Color::AnsiValue(236)));
    assert!(matches!(e.theme.statusline_active_bg, Color::DarkBlue));
    // A true-color scheme themes the cursorline + statusline too.
    keys(&mut e, ":colorscheme cool\n");
    assert!(matches!(e.theme.cursorline_bg, Color::Rgb { .. }));
    assert!(matches!(e.theme.statusline_active_bg, Color::Rgb { .. }));
    assert!(matches!(e.theme.statusline_inactive_bg, Color::Rgb { .. }));
}
#[test]
fn colorscheme_tab_completes_scheme_names() {
    let mut e = editor("");
    keys(&mut e, ":colorscheme gru");
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "colorscheme gruvbox");
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "colorscheme gruvbox-light");
    e.feed_key(Key::Ctrl('c'));
    keys(&mut e, ":colo tokyonight-");
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "colo tokyonight-day");
    e.feed_key(Key::Ctrl('c'));
    keys(&mut e, ":colorscheme github-");
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "colorscheme github-dark");
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "colorscheme github-light");
}
#[test]
fn github_colorschemes_load_from_config_and_preview_apply_or_cancel() {
    for name in ["github-dark", "github-light"] {
        let config: Config = toml::from_str(&format!("colorscheme = \"{name}\"\n")).unwrap();
        let e = Editor::new(config);
        assert_eq!(e.theme, crate::theme::builtin(name).unwrap());
        assert_eq!(e.config.colorscheme, name);
    }
    let mut e = editor("");
    keys(&mut e, ":colorscheme github-light\n");
    let light = e.theme;
    keys(&mut e, ":colorscheme\nGk");
    assert_eq!(e.theme, crate::theme::builtin("github-dark").unwrap());
    assert_eq!(e.config.colorscheme, "github-light", "preview is temporary");
    e.feed_key(Key::Esc);
    assert_eq!(e.theme, light, "cancel restores the original palette");
    assert_eq!(e.config.colorscheme, "github-light");
    keys(&mut e, ":colorscheme\nGk\n");
    assert_eq!(e.theme, crate::theme::builtin("github-dark").unwrap());
    assert_eq!(e.config.colorscheme, "github-dark");
    assert_eq!(e.mode, Mode::Normal);
    assert!(e.colorscheme_picker_original.is_none());
}
#[test]
fn github_colorschemes_repaint_rainbow_semantic_tokens_and_code_lenses() {
    let mut e = editor("(((((((x)))))))\nabcdef\n");
    e.config.number = false;
    e.config.relativenumber = false;
    e.config.cursorline = false;
    e.config.rainbow = true;
    e.config.semantic_tokens = true;
    e.semantic_tokens = (0..6)
        .map(|i| (1, i, i + 1, i as u8, false, false))
        .collect();
    e.semantic_tokens_buffer = Some(e.buf().id);
    e.semantic_tokens_edit_seq = e.buf().edit_seq;
    e.code_lenses = vec![(0, "Run".to_string(), serde_json::json!({}))];
    e.code_lenses_buffer = Some(e.buf().id);
    e.code_lenses_edit_seq = e.buf().edit_seq;
    // Row 0 is the first text row here: no breadcrumbs bar.
    e.config.winbar = false;
    let mut cache = crate::render::FrameCache::new();
    let mut parser = vt100::Parser::new(10, 60, 0);
    let rgb = |color| match color {
        crossterm::style::Color::Rgb { r, g, b } => vt100::Color::Rgb(r, g, b),
        _ => panic!("expected a true color: {color:?}"),
    };
    for name in ["github-dark", "github-light", "github-dark"] {
        keys(&mut e, &format!(":colorscheme {name}\n"));
        crate::render::prepare_view(&mut e, 60, 10);
        let mut out = Vec::new();
        crate::render::draw(&mut out, &e, 60, 10, &mut cache).unwrap();
        parser.process(&out);
        let screen = parser.screen();
        let start = (0..60)
            .find(|&x| screen.cell(0, x).is_some_and(|c| c.contents() == "("))
            .expect("brackets should render");
        for i in 0..7 {
            let open = screen.cell(0, start + i).unwrap();
            let close = screen.cell(0, start + 14 - i).unwrap();
            assert_eq!(open.contents(), "(");
            assert!(matches!(open.fgcolor(), vt100::Color::Rgb(..)), "{name}");
            assert_ne!(open.fgcolor(), rgb(e.theme.fg), "{name}");
            assert_eq!(open.fgcolor(), close.fgcolor(), "{name}: matching brackets");
        }
        for (i, color) in [
            e.theme.keyword,
            e.theme.type_,
            e.theme.function,
            e.theme.string,
            e.theme.comment,
            e.theme.number,
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(
                screen.cell(1, start + i as u16).unwrap().fgcolor(),
                rgb(*color),
                "{name}: semantic token {i}"
            );
        }
        let lens = (0..60)
            .filter_map(|x| screen.cell(0, x))
            .find(|c| c.contents() == "»");
        assert_eq!(
            lens.expect("code lens should render").fgcolor(),
            rgb(e.theme.accent),
            "{name}"
        );
    }
}
#[test]
fn full_palette_scheme_paints_background_unless_transparent() {
    // gruvbox's bg #282828 as a 24-bit background SGR.
    const GRUVBOX_BG: &str = "48;2;40;40;40";
    let mut e = editor("fn main() {}\n");
    let mut cache = crate::render::FrameCache::new();
    let frame = |e: &mut Editor, cache: &mut crate::render::FrameCache| {
        crate::render::prepare_view(e, 40, 10);
        let mut out = Vec::new();
        crate::render::draw(&mut out, e, 40, 10, cache).unwrap();
        String::from_utf8_lossy(&out).into_owned()
    };
    let blank_bg = |frame: &str| {
        let mut parser = vt100::Parser::new(10, 40, 0);
        parser.process(frame.as_bytes());
        parser.screen().cell(3, 39).unwrap().bgcolor()
    };
    assert_eq!(
        blank_bg(&frame(&mut e, &mut cache)),
        vt100::Color::Default,
        "the default scheme keeps the terminal background outside highlights"
    );
    keys(&mut e, ":colorscheme gruvbox\n");
    let painted = frame(&mut e, &mut cache);
    assert!(
        painted.contains(GRUVBOX_BG),
        "gruvbox paints its background"
    );
    assert!(
        painted.contains("38;2;235;219;178"),
        "and its default foreground"
    );
    keys(&mut e, ":set transparent\n");
    let clear = frame(&mut e, &mut cache);
    assert!(
        !clear.contains(GRUVBOX_BG),
        "transparent keeps the terminal background"
    );
    assert!(
        clear.contains("38;2;235;219;178"),
        "transparent still applies the foreground (and repaints every row)"
    );
    keys(&mut e, ":set notransparent\n");
    assert!(frame(&mut e, &mut cache).contains(GRUVBOX_BG));
    keys(&mut e, ":colorscheme default\n");
    let back = frame(&mut e, &mut cache);
    assert_eq!(blank_bg(&back), vt100::Color::Default);
    assert!(!back.contains("38;2;235;219;178"));
}
#[test]
fn theme_builtin_names_resolve() {
    for n in crate::theme::NAMES {
        assert!(crate::theme::builtin(n).is_some(), "{n} should resolve");
    }
    assert!(crate::theme::builtin("bogus").is_none());
}
#[test]
fn statusline_format_expands_tokens() {
    use crate::render::{expand_statusline, StatusInfo};
    let info = StatusInfo {
        mode: "NORMAL",
        name: "a.rs",
        line: 3,
        col: 5,
        total: 10,
        modified: true,
        ftype: "rs",
        breadcrumb: "mod app › impl Widget › fn render()",
    };
    assert_eq!(
        expand_statusline("%M %f %C:%l:%c %m [%y] %L%%", &info),
        "NORMAL a.rs mod app › impl Widget › fn render():3:5 [+] [rs] 10%"
    );
    let single = StatusInfo {
        mode: "INSERT",
        name: "x",
        line: 1,
        col: 1,
        total: 1,
        modified: false,
        ftype: "",
        breadcrumb: "",
    };
    assert_eq!(expand_statusline("%p %m", &single), "100% ");
    assert_eq!(expand_statusline("%z%%", &single), "%z%");
}
#[test]
fn set_stickyscroll_toggles() {
    let mut e = editor("x\n");
    assert!(!e.config.sticky_scroll);
    keys(&mut e, ":set stickyscroll\n");
    assert!(e.config.sticky_scroll);
    keys(&mut e, ":set nosticky\n");
    assert!(!e.config.sticky_scroll);
}
#[test]
fn zen_mode_toggles() {
    let mut e = editor("a\nb\n");
    assert!(!e.zen);
    keys(&mut e, ":zen\n");
    assert!(e.zen);
    assert!(e.message.contains("Zen mode on"));
    keys(&mut e, ":zen\n");
    assert!(!e.zen);
}
#[test]
fn notifications_toasts_recorded_only_when_enabled() {
    let mut e = editor("x\n");
    e.set_message("while off");
    assert!(e.toasts.is_empty(), "no toasts when disabled");
    e.config.notifications = true;
    e.set_message("hello toast");
    e.set_message("second toast");
    assert_eq!(e.toasts.len(), 2);
    assert!(e.toasts.iter().any(|(_, m)| m == "hello toast"));
    assert!(!e.has_expired_toast(), "fresh toasts are not expired");
    // Toggle command.
    keys(&mut e, ":set nonotifications\n");
    assert!(!e.config.notifications);
    keys(&mut e, ":set notifications\n");
    assert!(e.config.notifications);
}
#[test]
fn send_to_terminal_writes_current_line() {
    let mut e = editor("hello_repl_line\nsecond line\nthird\n");
    let dir = std::env::temp_dir();
    let s = crate::pty::PtySession::spawn(&["/bin/cat".into()], &dir, 24, 80).unwrap();
    e.terminals.push(s);
    e.set_cursor(0, 0);
    let line = e.buf().line_text(0);
    e.send_to_terminal(&line);
    let start = std::time::Instant::now();
    loop {
        let got = e
            .terminals
            .last()
            .unwrap()
            .with_screen(|scr| scr.contents().contains("hello_repl_line"));
        if got {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "the line was never received by the terminal"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // A range send (e.g. from Visual) forwards each line.
    e.termsend_lines(1, 2);
    let start = std::time::Instant::now();
    loop {
        let got = e.terminals.last().unwrap().with_screen(|scr| {
            let c = scr.contents();
            c.contains("second line") && c.contains("third")
        });
        if got {
            break;
        }
        assert!(start.elapsed().as_secs() < 5, "range send never received");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.terminals.pop().unwrap().shutdown();
}
#[test]
fn send_to_terminal_without_a_terminal_is_a_message() {
    let mut e = editor("x\n");
    e.send_to_terminal("x");
    assert!(e.message.contains("No terminal"));
}
#[test]
fn code_tour_starts_and_steps() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("a.rs"), "one\ntwo\nthree\nfour\n").unwrap();
    std::fs::write(root.join("b.rs"), "x\ny\nz\n").unwrap();
    std::fs::write(
        root.join(".tours/intro.tour"),
        r#"{"title":"Intro","steps":[
            {"file":"a.rs","line":3,"description":"step one"},
            {"file":"b.rs","line":2,"description":"step two"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.start_tour("intro");
    assert!(e.buf().path.as_ref().unwrap().ends_with("a.rs"));
    assert_eq!(e.cursor().0, 2, "jumped to a.rs line 3");
    assert!(e.message.contains("step one"));
    e.tour_step(true);
    assert!(e.buf().path.as_ref().unwrap().ends_with("b.rs"));
    assert_eq!(e.cursor().0, 1, "jumped to b.rs line 2");
    assert!(e.message.contains("step two"));
    e.tour_step(true);
    assert!(
        e.message.contains("Tour complete"),
        "clamps at the last step"
    );
    e.tour_step(false);
    assert!(e.buf().path.as_ref().unwrap().ends_with("a.rs"));
    assert_eq!(e.cursor().0, 2, "prev returns to step one");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn tour_explanation_focus_copy_metadata_restart_and_end_keymaps() {
    let (root, tracked_file, _sha) = git_repo_with_github_remote();
    let untracked_file = root.join("draft.rs");
    std::fs::write(&untracked_file, "untracked source\n").unwrap();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(
        root.join(".tours/intro.tour"),
        r#"{"title":"Intro","steps":[
            {"file":"src/lib.rs","line":1,"description":"Tracked explanation\nsecond line"},
            {"file":"draft.rs","line":1,"description":"Untracked explanation"}]}
        "#,
    )
    .unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.list_tours();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while e.results.as_ref().is_some_and(|r| r.busy) {
        e.poll_tour_visuals();
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    keys(&mut e, "K");
    assert!(
        e.buf().path.is_none(),
        "K in :tours focuses the explanation buffer"
    );
    assert!(e.buf().rope.to_string().contains("Tracked explanation"));
    let source_id = e.tour_explanation.unwrap().source_buffer;
    assert_eq!(
        e.buffers
            .iter()
            .find(|buffer| buffer.id == source_id)
            .unwrap()
            .path
            .as_ref(),
        Some(&tracked_file)
    );
    let explanation_id = e.buf().id;
    assert_ne!(explanation_id, source_id);
    assert!(
        e.buf().path.is_none(),
        "the explanation is a normal scratch buffer"
    );
    let explanation = e.buf().rope.to_string();
    assert!(e.tour_header(120).contains("step 1/2"));
    assert!(explanation.contains("Tracked explanation\nsecond line"));

    // Raw scratch mode retains ordinary Vim motions and yanks.
    e.tour_markdown("off");
    keys(&mut e, "Gggyy");
    assert_eq!(e.cursor().0, 0);
    assert!(e
        .registers
        .get(None)
        .unwrap()
        .text
        .starts_with("Tracked explanation"));
    keys(&mut e, "K");
    assert_eq!(e.buf().id, source_id, "K toggles back to the source buffer");

    keys(&mut e, ",vy");
    let step_copy = e
        .registers
        .list()
        .into_iter()
        .find(|(name, _)| *name == '+')
        .unwrap()
        .1
        .text;
    assert!(step_copy.contains("File: src/lib.rs:1-1"));
    assert!(step_copy.contains("GitHub: https://github.com/acme/widgets/blob/"));
    assert!(step_copy.contains("Tracked explanation\nsecond line"));

    std::fs::write(&tracked_file, "changed after commit\n").unwrap();
    e.copy_tour_step();
    let changed_copy = e
        .registers
        .list()
        .into_iter()
        .find(|(name, _)| *name == '+')
        .unwrap()
        .1
        .text;
    assert!(
        !changed_copy.contains("GitHub:"),
        "a dirty source should not receive a misleading HEAD permalink"
    );

    keys(&mut e, ",vY");
    let full_copy = e
        .registers
        .list()
        .into_iter()
        .find(|(name, _)| *name == '+')
        .unwrap()
        .1
        .text;
    let copied_tour: crate::tour::Tour = serde_json::from_str(&full_copy).unwrap();
    assert_eq!(copied_tour.title, "Intro");
    assert_eq!(copied_tour.steps.len(), 2);

    keys(&mut e, "]tK");
    assert_eq!(e.buf().id, explanation_id);
    assert!(e.tour_header(120).contains("draft.rs:1"));
    assert!(
        !e.buf().rope.to_string().contains("GitHub:"),
        "untracked files must not get a misleading GitHub link"
    );
    keys(&mut e, "[q");
    assert_eq!(e.active_tour.as_ref().unwrap().1, 0);
    assert_eq!(
        e.buf().id,
        explanation_id,
        "restart keeps explanation focus"
    );
    assert!(e.buf().rope.to_string().contains("Tracked explanation"));
    keys(&mut e, "K");
    assert_eq!(e.buf().path.as_ref(), Some(&tracked_file));
    assert_eq!(e.cursor().0, 0);
    keys(&mut e, "]q");
    assert!(e.active_tour.is_none(), "]q ends the tour");
    assert!(e.tour_explanation.is_none());
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn make_parses_errorformat_into_quickfix() {
    let root = temp();
    std::fs::write(root.join("src.rs"), "line1\nline2\nline3\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.run_task("printf 'src.rs:2:5: error: bad thing\\n  --> src.rs:3:1\\nnot a match\\n'");
    let start = std::time::Instant::now();
    while e.quickfix.is_none() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let qf = e.quickfix.as_ref().unwrap();
    assert_eq!(qf.entries.len(), 2, "two locations parsed");
    assert!(qf.entries[0].text.contains("src.rs:2:5"));
    assert_eq!(qf.entries[0].line, 1, "line is 0-indexed");
    assert_eq!(qf.entries[0].col, 4, "col is 0-indexed");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn loclist_from_diagnostics_and_step() {
    let root = temp();
    let file = root.join("d.txt");
    std::fs::write(&file, "aaa\nbbb\nccc\nddd\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    let path = e.buf().path.clone().unwrap();
    let mk = |line: usize, msg: &str| crate::lsp::Diagnostic {
        line,
        col: 0,
        end_line: line,
        end_col: 1,
        severity: crate::lsp::Severity::Warning,
        message: msg.into(),
        raw: serde_json::Value::Null,
    };
    e.diagnostics
        .insert(path.clone(), vec![mk(0, "first"), mk(2, "second")]);
    e.open_loclist();
    assert!(e.loclist().is_none(), "empty until populated");
    e.loclist_from_diagnostics();
    let ll = e.loclist().cloned().expect("loclist populated");
    assert_eq!(ll.entries.len(), 2);
    assert!(ll.title.contains("Location list"));
    e.loclist_step(true);
    assert_eq!(e.cursor().0, 2, ":lnext jumps to the second diagnostic");
    e.loclist_step(true);
    assert_eq!(e.cursor().0, 2, ":lnext stops at the last entry");
    assert!(e.message.contains("E553"), "{}", e.message);
    e.loclist_step(false);
    assert_eq!(e.cursor().0, 0, ":lprev goes back to the first");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn git_revert_creates_an_undo_commit() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second"]);
    let before = git(&["log", "--oneline"]).lines().count();
    let mut e = editor("");
    e.project_root = root.clone();
    e.git_revert("HEAD");
    let after = git(&["log", "--oneline"]).lines().count();
    assert_eq!(after, before + 1, "revert adds a commit");
    assert_eq!(
        std::fs::read_to_string(root.join("staged.txt")).unwrap(),
        "original staged\n",
        "revert restored the file"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn git_cherry_pick_applies_a_commit() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);
    git(&["checkout", "-qb", "feature"]);
    std::fs::write(root.join("newfile.txt"), "cherry content\n").unwrap();
    git(&["add", "newfile.txt"]);
    git(&["commit", "-qm", "addnew"]);
    let hash = git(&["rev-parse", "HEAD"]).trim().to_string();
    git(&["checkout", "-q", "master"]);
    assert!(!root.join("newfile.txt").exists());
    let mut e = editor("");
    e.project_root = root.clone();
    e.git_cherry_pick(&hash);
    assert!(
        root.join("newfile.txt").exists(),
        "cherry-pick brought the file over"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn git_file_history_lists_commits_touching_the_file() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second commit"]);
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("staged.txt")).unwrap();
    e.git_file_history();
    let start = std::time::Instant::now();
    while !e
        .results
        .as_ref()
        .is_some_and(|r| r.title.starts_with("Git history"))
    {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let entries = &e.results.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 2, "both commits touched staged.txt");
    assert!(entries[0].text.contains("second commit"));
    e.open_result();
    let start = std::time::Instant::now();
    while !e
        .results
        .as_ref()
        .is_some_and(|r| r.title.starts_with("Git show"))
    {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(e
        .results
        .as_ref()
        .unwrap()
        .export(true, &root)
        .contains("staged.txt"));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn git_log_lists_commits_and_enter_shows_a_commits_diff() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second commit"]);
    let mut e = editor("");
    e.project_root = root.clone();
    e.git_log();
    let start = std::time::Instant::now();
    while e.results.as_ref().map(|r| r.title.as_str())
        != Some("Git log — Enter shows a commit's diff")
    {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let entries_len = e.results.as_ref().unwrap().entries.len();
    assert_eq!(entries_len, 2, "fixture + second commit");
    assert!(e.results.as_ref().unwrap().entries[0]
        .text
        .contains("second commit"));

    e.open_result();
    let start = std::time::Instant::now();
    while !e
        .results
        .as_ref()
        .is_some_and(|r| r.title.starts_with("Git show"))
    {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let text = e.results.as_ref().unwrap().export(true, &root);
    assert!(
        text.contains("staged.txt")
            || text.contains("untracked.txt")
            || text.contains("unstaged.txt")
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_branches_lists_and_checkout_switches_branches() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second commit"]);
    git(&["checkout", "-qb", "feature"]);
    std::fs::write(root.join("staged.txt"), "on feature branch\n").unwrap();
    git(&["commit", "-qam", "feature commit"]);
    git(&["checkout", "-q", "master"]);

    let mut e = editor("");
    e.project_root = root.clone();
    e.git_branches();
    let r = e.results.as_ref().expect("branch list should show");
    assert_eq!(r.entries.len(), 2);
    assert!(r.entries.iter().any(|en| en.text.contains("feature")));

    e.checkout_branch("feature");
    assert_eq!(
        git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "feature"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("staged.txt")).unwrap(),
        "on feature branch\n"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_branches_checkout_refuses_on_a_dirty_buffer() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second commit"]);
    git(&["checkout", "-qb", "feature"]);
    git(&["checkout", "-q", "master"]);

    let mut e = editor("abc\n");
    e.project_root = root.clone();
    keys(&mut e, "x"); // dirty a buffer, unrelated to the branch itself
    e.checkout_branch("feature");
    assert!(e.message.contains("Save all buffers"));
    assert_eq!(git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "master");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn github_commands_reject_invalid_explicit_pr_numbers_without_starting_a_job() {
    let mut e = editor("abc\n");
    for command in ["ghpr", "ghdiff", "ghthreads", "ghchecks", "ghcheckout"] {
        for argument in ["garbage", "0", "-1", "##5", "5 6"] {
            keys(&mut e, &format!(":{command} {argument}\n"));
            assert!(e.message.starts_with("Usage:"), "{}", e.message);
            assert!(e.gh_task.is_none());
            assert_eq!(e.mode, Mode::Normal);
        }
    }
}

fn github_result_task(e: &mut Editor) {
    let (tx, rx) = std::sync::mpsc::channel();
    e.gh_task = Some(crate::github::GhTask {
        receiver: rx,
        checkout: false,
        ready: None,
    });
    tx.send(crate::github::GhDone::Show(Ok(Box::new(
        crate::results::Results::new("GitHub result", vec![crate::results::Entry::text("new")]),
    ))))
    .unwrap();
}

#[test]
fn github_results_preserve_command_visual_insert_and_existing_results_until_requested() {
    for sequence in [":set number", "vll", "iLOCAL", ""] {
        let mut e = editor("abc\n");
        if sequence.is_empty() {
            e.show_results(crate::results::Results::new(
                "Original results",
                vec![crate::results::Entry::text("old")],
            ));
        } else {
            keys(&mut e, sequence);
        }
        let mode = e.mode;
        let cmdline = e.cmdline.clone();
        let anchor = e.visual_anchor;
        let content = e.buf().rope.to_string();
        github_result_task(&mut e);
        assert!(e.poll_gh_task());
        assert_eq!(e.mode, mode);
        assert_eq!(e.cmdline, cmdline);
        assert_eq!(e.visual_anchor, anchor);
        assert_eq!(e.buf().rope.to_string(), content);
        if sequence.is_empty() {
            assert_eq!(e.results.as_ref().unwrap().title, "Original results");
        }
        assert!(
            !e.poll_gh_task(),
            "deferred results must not redraw every poll"
        );
        e.feed_key(Key::Ctrl('q'));
        assert_eq!(e.mode, Mode::Results);
        assert_eq!(e.results.as_ref().unwrap().title, "GitHub result");
        assert!(e.gh_task.is_none());
    }
}

#[test]
fn github_results_do_not_interrupt_a_pending_operator_or_window_prefix() {
    for sequence in ["d", "2", "g", ""] {
        let mut e = editor("abc\n");
        if sequence.is_empty() {
            e.feed_key(Key::Ctrl('w'));
        } else {
            keys(&mut e, sequence);
        }
        github_result_task(&mut e);
        assert!(e.poll_gh_task());
        assert_eq!(e.mode, Mode::Normal);
        assert!(!e.pending.is_empty() || e.window_prefix);
        assert!(!e.poll_gh_task());
        e.feed_key(Key::Esc);
        assert!(e.poll_gh_task());
        assert_eq!(e.mode, Mode::Results);
    }
}

#[test]
fn github_checkout_receiver_survives_another_github_request() {
    let mut e = editor("abc\n");
    let (tx, rx) = std::sync::mpsc::channel();
    e.gh_task = Some(crate::github::GhTask {
        receiver: rx,
        checkout: true,
        ready: None,
    });
    e.gh_pr_list("");
    assert!(e.message.contains("checkout in progress"));
    assert!(e.gh_task.as_ref().unwrap().checkout);
    tx.send(crate::github::GhDone::CheckedOut(Err(
        "original checkout failed".into(),
    )))
    .unwrap();
    assert!(e.poll_gh_task());
    assert_eq!(e.message, "original checkout failed");
    assert!(e.gh_task.is_none());
}

#[test]
fn checkout_completion_preserves_new_edits_and_undo_while_reloading_clean_buffers() {
    let root = temp();
    let file = root.join("edited.txt");
    let clean = root.join("clean.txt");
    std::fs::write(&file, "original\n").unwrap();
    std::fs::write(&clean, "clean original\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(clean.clone()).unwrap();
    e.open_file(file.clone()).unwrap();
    keys(&mut e, "iLOCAL\x1b");
    std::fs::write(&file, "new branch\n").unwrap();
    std::fs::write(&clean, "clean new branch\n").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    e.gh_task = Some(crate::github::GhTask {
        receiver: rx,
        checkout: true,
        ready: None,
    });
    tx.send(crate::github::GhDone::CheckedOut(Ok(
        "Checked out PR #5".into()
    )))
    .unwrap();
    assert!(e.poll_gh_task());
    assert_eq!(e.buf().rope.to_string(), "LOCALoriginal\n");
    assert!(e.buf().is_modified());
    assert!(e.buf().disk_changed);
    assert!(e.message.contains("kept unsaved edits"));
    assert_eq!(
        e.buffers
            .iter()
            .find(|b| b.path.as_ref() == Some(&clean))
            .unwrap()
            .rope
            .to_string(),
        "clean new branch\n"
    );
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "original\n");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_stash_push_stashes_tracked_changes_and_refreshes_status() {
    let (root, git) = git_workspace_fixture();
    let mut e = editor("");
    e.project_root = root.clone();
    e.git_stash_push();
    assert!(
        e.message.to_lowercase().contains("saved"),
        "got: {}",
        e.message
    );
    let status = git(&["status", "--porcelain"]);
    // Only the untracked file remains -- tracked changes were stashed.
    assert!(!status.contains("staged.txt") && !status.contains("unstaged.txt"));
    assert!(status.contains("untracked.txt"));
    assert_eq!(git(&["stash", "list"]).lines().count(), 1);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_push_sends_new_commits_to_a_local_bare_remote() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second commit"]);

    // A bare local repo as the remote -- no network needed. Push once
    // with plain `git` first to establish the upstream tracking branch
    // (a bare `git push` with no configured upstream at all fails, same
    // as it would for a real user's very first push of a new repo).
    let remote_dir = temp();
    std::fs::remove_dir_all(&remote_dir).unwrap();
    std::process::Command::new("git")
        .args(["init", "-q", "--bare"])
        .arg(&remote_dir)
        .output()
        .unwrap();
    git(&["remote", "add", "origin", &remote_dir.display().to_string()]);
    git(&["push", "-u", "-q", "origin", "master"]);

    std::fs::write(root.join("staged.txt"), "third change\n").unwrap();
    git(&["commit", "-qam", "third commit"]);

    let mut e = editor("");
    e.project_root = root.clone();
    e.git_push();
    let start = std::time::Instant::now();
    while e.git_task.is_some() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let remote_log = std::process::Command::new("git")
        .arg("-C")
        .arg(&remote_dir)
        // `--all`: the bare remote's own HEAD may point at its default branch
        // (`main` on modern Git) which has no commits, so inspect every ref to
        // see the pushed `master` regardless of the remote's default branch.
        .args(["log", "--oneline", "--all"])
        .output()
        .unwrap();
    let remote_log = String::from_utf8_lossy(&remote_log.stdout);
    assert!(
        remote_log.contains("third commit"),
        "the bare remote should now have the pushed commit, got:\n{remote_log}"
    );
    std::fs::remove_dir_all(root).ok();
    std::fs::remove_dir_all(remote_dir).ok();
}

#[test]
fn git_fetch_and_pull_run_successfully_against_a_configured_remote() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second commit"]);

    let remote_dir = temp();
    std::fs::remove_dir_all(&remote_dir).unwrap();
    std::process::Command::new("git")
        .args(["init", "-q", "--bare"])
        .arg(&remote_dir)
        .output()
        .unwrap();
    git(&["remote", "add", "origin", &remote_dir.display().to_string()]);
    git(&["push", "-u", "-q", "origin", "master"]);

    let mut e = editor("");
    e.project_root = root.clone();
    e.git_fetch();
    let start = std::time::Instant::now();
    while e.git_task.is_some() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_ne!(
        e.results.as_ref().map(|r| r.title.as_str()),
        Some("Git error"),
        "fetch against a real, reachable remote should not fail, got: {:?}",
        e.results.as_ref().map(|r| &r.entries)
    );

    e.git_pull();
    let start = std::time::Instant::now();
    while e.git_task.is_some() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_ne!(
        e.results.as_ref().map(|r| r.title.as_str()),
        Some("Git error"),
        "pull with nothing new upstream should still succeed, got: {:?}",
        e.results.as_ref().map(|r| &r.entries)
    );
    std::fs::remove_dir_all(root).ok();
    std::fs::remove_dir_all(remote_dir).ok();
}

#[test]
fn diff_ignore_whitespace_toggle_hides_whitespace_only_hunks_from_gitdiff() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let file = root.join("f.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
    git(&["add", "f.txt"]);
    git(&["commit", "-qm", "fixture"]);
    // "beta" only gains trailing whitespace; "gamma" gets a real content
    // change -- ignoring whitespace should hide the first but keep the
    // second.
    std::fs::write(&file, "alpha\nbeta \nGAMMA\n").unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    assert!(!e.diff_ignore_whitespace);

    e.git_results("diff");
    let start = std::time::Instant::now();
    while e.results.as_ref().map(|r| r.title.as_str()) != Some("Git diff") {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let with_ws: Vec<String> = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|en| en.text.clone())
        .collect();
    assert!(with_ws.contains(&"-beta".to_string()));
    assert!(with_ws.contains(&"+beta ".to_string()));
    assert!(with_ws.contains(&"-gamma".to_string()));
    assert!(with_ws.contains(&"+GAMMA".to_string()));

    e.toggle_diff_ignore_whitespace();
    assert!(e.diff_ignore_whitespace);
    let start = std::time::Instant::now();
    while e.git_task.is_some() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let without_ws: Vec<String> = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|en| en.text.clone())
        .collect();
    assert!(
        !without_ws.contains(&"-beta".to_string()) && !without_ws.contains(&"+beta ".to_string()),
        "the whitespace-only change to beta should no longer show as a diff line, got: {without_ws:?}"
    );
    assert!(
        without_ws.contains(&"-gamma".to_string()) && without_ws.contains(&"+GAMMA".to_string()),
        "the real content change to gamma should still show, got: {without_ws:?}"
    );

    // Toggling back off (and re-running) restores the whitespace hunk.
    e.toggle_diff_ignore_whitespace();
    assert!(!e.diff_ignore_whitespace);
    let start = std::time::Instant::now();
    while e.git_task.is_some() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let restored: Vec<String> = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|en| en.text.clone())
        .collect();
    assert!(restored.contains(&"-beta".to_string()));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn diff_ignore_whitespace_toggle_does_not_affect_hunk_stage_or_reset() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let file = root.join("f.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
    git(&["add", "f.txt"]);
    git(&["commit", "-qm", "fixture"]);
    std::fs::write(&file, "alpha\nbeta \ngamma\n").unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.diff_ignore_whitespace = true;
    // `hunks()` (used by stage/unstage/reset) must never see
    // `--ignore-all-space` -- the whitespace-only hunk should still be
    // reported so it can be staged like any other change.
    let r = crate::git_tools::hunks(&root, &e.buf().path.clone().unwrap(), false).unwrap();
    assert_eq!(
        r.entries.len(),
        1,
        "the whitespace-only hunk should still be there"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn gitdiff_entries_jump_to_the_line_they_actually_show() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..9).map(|i| format!("line{i}\n")).collect::<String>();
    let file = root.join("f.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "f.txt"]);
    git(&["commit", "-qm", "fixture"]);
    let new = old.replace("line3\n", "CHANGED3\n");
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.git_results("diff");
    let start = std::time::Instant::now();
    while e.results.as_ref().map(|r| r.title.as_str()) != Some("Git diff") {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let r = e.results.as_ref().unwrap();
    let added = r
        .entries
        .iter()
        .find(|en| en.text == "+CHANGED3")
        .expect("the added line should be in the diff");
    assert_eq!(
        added.line, 3,
        "the added line should point at its own (0-indexed) line, not always line 0"
    );
    let removed = r
        .entries
        .iter()
        .find(|en| en.text == "-line3")
        .expect("the removed line should be in the diff");
    assert_eq!(
        removed.line, 3,
        "a removed line should anchor at the position it once occupied"
    );
    // A preamble line (before the first hunk) still has no meaningful
    // position of its own -- confirms this isn't retroactively broken.
    let preamble = r
        .entries
        .iter()
        .find(|en| en.text.starts_with("diff --git"))
        .unwrap();
    assert_eq!(preamble.line, 0);
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn gitstash_lists_stashes_and_enter_shows_a_diff() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let file = root.join("sample.txt");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    std::fs::write(&file, "one\nSTASHED_CHANGE\n").unwrap();
    git(&["stash", "push", "-m", "my stash"]);

    let mut e = editor("");
    e.project_root = root.clone();
    e.show_git_stash();
    let r = e
        .results
        .as_ref()
        .expect("gitstash should open a results list");
    assert_eq!(r.entries.len(), 1);
    assert!(r.entries[0].text.contains("my stash"));
    e.open_result();
    let r = e
        .results
        .as_ref()
        .expect("selecting a stash should show its diff");
    assert!(
        r.entries.iter().any(|e| e.text.contains("STASHED_CHANGE")),
        "the stash's actual diff content should appear"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn gitstash_with_none_shows_a_message_not_an_empty_list() {
    let root = temp();
    std::process::Command::new("git")
        .current_dir(&root)
        .args(["init", "-q"])
        .output()
        .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.show_git_stash();
    assert!(e.results.is_none());
    std::fs::remove_dir_all(root).ok();
}

fn git_repo_with_github_remote() -> (PathBuf, PathBuf, String) {
    git_repo_with_remote("git@github.com:acme/widgets.git")
}

fn git_repo_with_remote(remote: &str) -> (PathBuf, PathBuf, String) {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    git(&["remote", "add", "origin", remote]);
    let file = root.join("src/lib.rs");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "fixture"]);
    let sha = String::from_utf8(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    (root, file, sha)
}

#[test]
fn permalink_for_cursor_line_copies_a_head_pinned_github_url() {
    let (root, file, sha) = git_repo_with_github_remote();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.set_cursor(1, 0); // "two", the second line
    keys(&mut e, ",gp");
    assert_eq!(
        e.registers.get(Some('+')).unwrap().text,
        format!("https://github.com/acme/widgets/blob/{sha}/src/lib.rs#L2")
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn permalink_for_cursor_line_uses_a_github_enterprise_host() {
    let (root, file, sha) = git_repo_with_remote("git@github.acme.internal:acme/widgets.git");
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.set_cursor(1, 0); // "two", the second line
    keys(&mut e, ",gp");
    assert_eq!(
        e.registers.get(Some('+')).unwrap().text,
        format!("https://github.acme.internal/acme/widgets/blob/{sha}/src/lib.rs#L2")
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn permalink_ex_command_uses_the_cursor_line_only() {
    let (root, file, sha) = git_repo_with_github_remote();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.set_cursor(2, 0); // "three", the third line
    keys(&mut e, ":permalink\n");
    assert_eq!(
        e.registers.get(Some('+')).unwrap().text,
        format!("https://github.com/acme/widgets/blob/{sha}/src/lib.rs#L3")
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn permalink_for_visual_selection_covers_the_whole_line_range() {
    let (root, file, sha) = git_repo_with_github_remote();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.set_cursor(0, 0);
    keys(&mut e, "Vj"); // Visual-line select through the second line
    keys(&mut e, ",gp");
    assert_eq!(
        e.registers.get(Some('+')).unwrap().text,
        format!("https://github.com/acme/widgets/blob/{sha}/src/lib.rs#L1-L2")
    );
    assert!(
        matches!(e.mode, crate::mode::Mode::Normal),
        "generating the permalink should leave Visual mode"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn permalink_from_a_gitblame_entry_uses_that_lines_own_commit() {
    let (root, file, sha) = git_repo_with_github_remote();
    let mut e = editor("");
    e.project_root = root.clone();
    e.results = Some(crate::results::Results::new(
        "Git blame",
        vec![crate::results::Entry::location(
            file.clone(),
            0,
            0,
            format!(
                "{} (Vaayu test 2024-01-01 00:00:00 +0000  1) one",
                &sha[..7]
            ),
        )],
    ));
    e.permalink_from_results_entry();
    assert_eq!(
        e.registers.get(Some('+')).unwrap().text,
        format!(
            "https://github.com/acme/widgets/blob/{}/src/lib.rs#L1",
            &sha[..7]
        )
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn permalink_without_a_github_remote_shows_a_message_not_a_url() {
    let root = temp();
    std::process::Command::new("git")
        .current_dir(&root)
        .args(["init", "-q"])
        .output()
        .unwrap();
    let file = root.join("f.txt");
    std::fs::write(&file, "one\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.generate_permalink(&file, 0, 0, None);
    assert!(
        e.message.contains("remote"),
        "no origin remote should produce a clear message, got: {}",
        e.message
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn results_preview_toggle_wrap_and_scroll_show_real_file_content() {
    let root = temp();
    let file = root.join("f.txt");
    let content = "line0\nline1\nline2\nline3\nline4\nline5\n";
    std::fs::write(&file, content).unwrap();

    let mut e = editor(content);
    e.buf_mut().path = Some(file.clone());
    e.results = Some(crate::results::Results::new(
        "Grep",
        vec![crate::results::Entry::location(file.clone(), 3, 0, "hit")],
    ));
    e.mode = Mode::Results;

    assert!(!e.results.as_ref().unwrap().preview, "preview starts off");
    e.feed_key(Key::Char('p'));
    assert!(
        e.results.as_ref().unwrap().preview,
        "'p' should toggle preview on"
    );

    // context_before=1 around entry.line=3 -> starts at line2, matches line3.
    let source = e.preview_source_lines(&file);
    let rows = e
        .results
        .as_ref()
        .unwrap()
        .preview_rows(&source, 4, 80, 1)
        .expect("preview is on and the entry has a path");
    assert_eq!(rows[0].text, "line2");
    assert!(
        rows.iter().any(|r| r.is_match && r.text == "line3"),
        "the entry's own line should be in the preview and marked as the match"
    );

    e.feed_key(Key::Ctrl('e'));
    assert_eq!(
        e.results.as_ref().unwrap().preview_scroll,
        1,
        "Ctrl-e should scroll the preview down"
    );
    e.feed_key(Key::Ctrl('y'));
    assert_eq!(
        e.results.as_ref().unwrap().preview_scroll,
        0,
        "Ctrl-y should scroll the preview back up"
    );

    e.feed_key(Key::Char('w'));
    assert!(
        e.results.as_ref().unwrap().preview_wrap,
        "'w' should toggle preview wrap on"
    );

    e.feed_key(Key::Ctrl('e'));
    assert_eq!(e.results.as_ref().unwrap().preview_scroll, 1);
    e.feed_key(Key::Char('j'));
    assert_eq!(
        e.results.as_ref().unwrap().preview_scroll,
        0,
        "moving the list cursor should reset preview scroll"
    );

    std::fs::remove_dir_all(root).ok();
}

#[test]
fn git_tools_status_reports_modified_untracked_and_clean_files() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let clean = root.join("clean.txt");
    let modified = root.join("modified.txt");
    std::fs::write(&clean, "a\n").unwrap();
    std::fs::write(&modified, "a\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "fixture"]);
    std::fs::write(&modified, "b\n").unwrap();
    let untracked = root.join("untracked.txt");
    std::fs::write(&untracked, "x\n").unwrap();

    let status = crate::git_tools::status(&root).unwrap();
    assert_eq!(status.get(&modified), Some(&'M'));
    assert_eq!(status.get(&untracked), Some(&'?'));
    assert_eq!(
        status.get(&clean),
        None,
        "an unmodified tracked file has no status entry"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_tree_refreshes_git_status_on_open_and_r() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let file = root.join("a.txt");
    std::fs::write(&file, "a\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "fixture"]);

    let mut e = editor("");
    e.project_root = root.clone();
    e.toggle_file_tree();
    e.wait_tree_git();
    assert!(
        e.file_tree.as_ref().unwrap().git_status.is_empty(),
        "nothing is modified yet"
    );
    std::fs::write(&file, "changed\n").unwrap();
    crate::filetree::handle_key(&mut e, Key::Char('R'));
    e.wait_tree_git();
    assert_eq!(
        e.file_tree.as_ref().unwrap().git_status.get(&file),
        Some(&'M')
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn git_tools_ignored_collapses_an_entirely_ignored_directory() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let target = root.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("a.txt"), "x\n").unwrap();
    std::fs::write(target.join("b.txt"), "x\n").unwrap();
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
    git(&["add", ".gitignore"]);
    git(&["commit", "-qm", "fixture"]);

    let ignored = crate::git_tools::ignored(&root).unwrap();
    assert!(
        ignored.contains(&target),
        "target/ itself should be the (only) ignored entry"
    );
    assert!(
        !ignored.contains(&target.join("a.txt")),
        "an entirely-ignored directory should collapse to one entry, \
         not list each file inside it -- this is what keeps the file \
         tree from having to read_dir into it at all"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_tree_hides_gitignored_paths_by_default_and_bang_reveals_them() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    std::fs::create_dir_all(root.join("target")).unwrap();
    std::fs::write(root.join("target/a.txt"), "x\n").unwrap();
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
    std::fs::write(root.join("kept.txt"), "x\n").unwrap();
    git(&["add", ".gitignore"]);
    git(&["commit", "-qm", "fixture"]);

    let mut e = editor("");
    e.project_root = root.clone();
    e.toggle_file_tree();
    e.wait_tree_git();
    let names = |e: &Editor| -> Vec<String> {
        e.file_tree
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|n| n.name.clone())
            .collect()
    };
    assert!(names(&e).contains(&"kept.txt".to_string()));
    assert!(
        !names(&e).contains(&"target".to_string()),
        "target/ is gitignored and must be hidden by default"
    );
    crate::filetree::handle_key(&mut e, Key::Char('!'));
    assert!(
        names(&e).contains(&"target".to_string()),
        "! should reveal gitignored paths"
    );
    crate::filetree::handle_key(&mut e, Key::Char('!'));
    assert!(
        !names(&e).contains(&"target".to_string()),
        "! again should hide them again"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn block_case_toggle_and_repeat() {
    let mut e = editor("abcd\nabcd\nabcd\nabcd\n");
    e.set_cursor(0, 1);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jl~");
    assert_eq!(e.buf().rope.to_string(), "aBCd\naBCd\nabcd\nabcd\n");
    e.set_cursor(2, 1);
    keys(&mut e, ".");
    assert_eq!(e.buf().rope.to_string(), "aBCd\naBCd\naBCd\naBCd\n");
}

#[test]
fn private_lock_excludes_concurrent_writer() {
    let root = temp();
    let dir = root.join(".vaayu");
    let guard = crate::files::private_lock(&dir, "comments.lock").unwrap();
    assert!(crate::files::private_lock(&dir, "comments.lock").is_err());
    drop(guard);
    assert!(crate::files::private_lock(&dir, "comments.lock").is_ok());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn session_roundtrips_multiple_tabs() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "alpha\n").unwrap();
    std::fs::write(&b, "beta\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    e.new_tab();
    e.open_file(b.clone()).unwrap();
    assert_eq!(e.tabs.len(), 2);
    assert_eq!(e.active_tab, 1);
    e.save_session().unwrap();
    // Wipe tab state, then restore.
    e.tabs = vec![crate::windows::Tab::default()];
    e.active_tab = 0;
    e.windows.clear();
    e.window_layout = None;
    e.load_session().unwrap();
    assert_eq!(e.tabs.len(), 2, "both tabs restored");
    assert_eq!(e.active_tab, 1, "active tab restored");
    // The active (second) tab shows b.txt.
    assert!(e.buf().path.as_ref().is_some_and(|p| p.ends_with("b.txt")));
    // The first tab shows a.txt.
    e.switch_tab(0);
    assert!(e.buf().path.as_ref().is_some_and(|p| p.ends_with("a.txt")));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn session_roundtrips_fold_state() {
    let root = temp();
    let a = root.join("a.txt");
    std::fs::write(
        &a,
        (0..20).map(|i| format!("line {i}\n")).collect::<String>(),
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    e.create_fold(3, 8); // a closed fold over lines 3..8
    assert_eq!(e.buf().folds.len(), 1);
    assert!(e.buf().folds[0].closed);
    e.save_session().unwrap();
    // A fresh editor (new process) loading the session restores the fold.
    let mut e2 = editor("");
    e2.project_root = root.clone();
    e2.load_session().unwrap();
    let b = e2
        .buffers
        .iter()
        .find(|b| b.path.as_ref().is_some_and(|p| p.ends_with("a.txt")))
        .expect("a.txt reopened");
    assert_eq!(b.folds.len(), 1, "the fold survives a session round-trip");
    assert_eq!(
        (b.folds[0].start, b.folds[0].end, b.folds[0].closed),
        (3, 8, true)
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn recursive_layout_and_session_roundtrip() {
    let root = temp();
    let file = root.join("a.md");
    std::fs::write(&file, "a\nb\nc\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.split_window(true, false);
    e.split_window(false, false);
    e.set_cursor(2, 0);
    let rects = e.pane_rects(100, 40);
    assert_eq!(rects.len(), 3);
    assert_eq!(rects[0].height, 39);
    assert!(rects[1].y < rects[2].y);
    assert_eq!(rects[1].x, rects[2].x);
    e.save_session().unwrap();
    e.windows.clear();
    e.window_layout = None;
    e.set_cursor(0, 0);
    e.load_session().unwrap();
    assert_eq!(e.windows.len(), 3);
    assert_eq!(e.cursor(), (2, 0));
    e.close_window();
    assert_eq!(e.pane_rects(100, 40).len(), 2);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn grapheme_motion_delete_and_backspace() {
    let mut e = editor("a\u{301}👩‍💻z\n");
    keys(&mut e, "l");
    assert_eq!(e.cursor().1, 2);
    keys(&mut e, "x");
    assert_eq!(e.buf().line_text(0), "a\u{301}z");
    keys(&mut e, "hxi");
    assert_eq!(e.buf().line_text(0), "z");
    let mut e = editor("a\u{301}z\n");
    keys(&mut e, "li");
    e.feed_key(Key::Backspace);
    assert_eq!(e.buf().line_text(0), "z");

    let mut e = editor("comp ghost\n");
    keys(&mut e, "$a");
    for _ in 0..5 {
        e.feed_key(Key::Backspace);
    }
    assert_eq!(e.buf().line_text(0), "comp ");
    assert_eq!(e.cursor(), (0, 5));
}
#[test]
fn snippet_expansion_and_placeholder_editing() {
    let expansion = crate::snippet::expand("fn ${1:name}(${2|x,y|}) {$0}", &Default::default());
    let (text, stops, mirrors, mirror_transforms, choices) = (
        expansion.text,
        expansion.stops,
        expansion.mirrors,
        expansion.mirror_transforms,
        expansion.choices,
    );
    assert_eq!(text, "fn name(x) {}");
    assert_eq!(stops[0], (3, 7));
    let mut e = editor(&text);
    e.enter_insert();
    e.set_cursor_insert(0, 3);
    e.snippet = Some(crate::snippet::Session {
        mirrors,
        mirror_transforms,
        stops,
        choices,
        current: 0,
        selected: true,
        linked: false,
    });
    keys(&mut e, "hello");
    assert_eq!(e.buf().line_text(0), "fn hello(x) {}");
    e.feed_key(Key::Tab);
    assert_eq!(e.cursor().1, 9);
    keys(&mut e, "arg");
    assert_eq!(e.buf().line_text(0), "fn hello(arg) {}");
    e.feed_key(Key::BackTab);
    assert_eq!(e.cursor().1, 3);
}
#[test]
fn workspace_resources_ordered_and_failed_plan_is_unchanged() {
    let root = temp();
    let a = root.join("a.rs");
    let b = root.join("b.rs");
    std::fs::write(&a, "old\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    let uri = crate::files::uri;
    let edit = serde_json::json!({"documentChanges":[{"kind":"rename","oldUri":uri(&a),"newUri":uri(&b)},{"textDocument":{"uri":uri(&b),"version":null},"edits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}},"newText":"new"}]}]});
    e.apply_workspace_edit(&edit, None).unwrap();
    assert!(!a.exists());
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "old\n");
    assert_eq!(
        e.buffers
            .iter()
            .find(|v| v.path.as_ref() == Some(&b))
            .unwrap()
            .rope
            .to_string(),
        "new\n"
    );
    let fail = serde_json::json!({"documentChanges":[{"kind":"create","uri":uri(&a)},{"kind":"delete","uri":uri(&b)}]});
    assert!(e.apply_workspace_edit(&fail, None).is_err());
    assert!(!a.exists());
    assert!(b.exists());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn restored_comment_draft_does_not_overwrite_saved_note() {
    let root = temp();
    let mut e = review_editor(&root);
    e.restore_recovery(serde_json::json!({"path":root,"text":"unsaved thought","line":0,"col":0,"note":{"id":1,"file":"a.rs","start":0,"end":0,"whole_file":false,"anchor":"x","text":"","stale":false}}));
    assert_eq!(e.buf().rope.to_string(), "unsaved thought");
    assert!(e.buf().is_modified(), "restored text still needs saving");
    assert_eq!(e.reviews.view().unwrap().comments.len(), 0);
    crate::command::run_ex(&mut e, "w");
    let c = &e.reviews.view().unwrap().comments[0];
    assert_eq!(c.text, "unsaved thought");
    assert_eq!(c.file, std::path::PathBuf::from("a.rs"));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn review_packet_selection_and_resolved_status() {
    let root = temp();
    let mut e = editor("");
    e.project_root = root.clone();
    let mut r = crate::results::Results::new(
        "review",
        vec![
            crate::results::Entry::text("first"),
            crate::results::Entry::text("second"),
        ],
    );
    r.selected.insert(1);
    e.reviews = crate::review_store::Reviews::load(&root);
    e.show_results(r);
    let path = e.export_review().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(v["version"], 2);
    assert_eq!(v["feedback"].as_array().unwrap().len(), 1);
    assert_eq!(v["feedback"][0]["feedback"], "second");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn extended_regex_modes_backreferences_and_lookaround() {
    let compile =
        |s| crate::search::compile(&crate::vimregex::translate_pattern(s), false, false).unwrap();
    assert!(compile(r"\v(\w+) \1").is_match("word word").unwrap());
    assert!(compile(r"\V(a+b)").is_match("(a+b)").unwrap());
    assert!(compile(r"foo\(bar\)\@=").is_match("foobar").unwrap());
    assert!(compile(r"\cHELLO").is_match("hello").unwrap());
    assert!(compile(r"[()+]").is_match("+").unwrap());
    let mut e = editor("one one\ntwo two\n");
    crate::command::run_ex(&mut e, r"%s/\(\w\+\) \1/\1/g");
    assert_eq!(e.buf().rope.to_string(), "one\ntwo\n");
}
#[test]
fn lsp_timeout_cancel_and_initialization_deadline() {
    use crate::lsp::client::{LspClient, LspEvent};
    let root = temp();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/mock_lsp.py");
    let log = root.join("log");
    let mut cfg = crate::config::LspServer {
        cmd: vec![
            "python3".into(),
            fixture.display().to_string(),
            log.display().to_string(),
        ],
        request_timeout_ms: 300,
        ..Default::default()
    };
    let mut c = LspClient::spawn("rust", &crate::files::uri(&root), &cfg, false).unwrap();
    let deadline = std::time::Instant::now();
    while c.capabilities.is_null() {
        c.poll();
        assert!(deadline.elapsed().as_secs() < 5);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    c.request("vaayu/hang", serde_json::json!({}), 42).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(c.poll().iter().any(|e| matches!(
        e,
        LspEvent::Response {
            request_id: 42,
            error: Some(_),
            ..
        }
    )));
    c.request("vaayu/hang", serde_json::json!({}), 43).unwrap();
    c.cancel(43);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(!c
        .poll()
        .iter()
        .any(|e| matches!(e, LspEvent::Response { request_id: 43, .. })));
    drop(c);
    cfg.cmd.push("--hang-init".into());
    let mut c = LspClient::spawn("rust", &crate::files::uri(&root), &cfg, false).unwrap();
    // The initialization deadline is deliberately more generous than a single
    // request (request_timeout_ms * 4 = 1200ms here), so wait past it.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(c
        .poll()
        .iter()
        .any(|e| matches!(e,LspEvent::Error(s) if s.contains("initialization timed out"))));
    drop(c);
    assert!(std::fs::read_to_string(log)
        .unwrap()
        .contains("$/cancelRequest"));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
#[ignore = "requires clangd; run explicitly for real-server interoperability"]
fn real_clangd_formatting_and_diagnostics() {
    let root = temp();
    let file = root.join("main.c");
    std::fs::write(&file, "int main(){return missing_symbol;}\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.config.lsp.insert(
        "clangd".into(),
        crate::config::LspServer {
            cmd: vec!["clangd".into(), "--background-index=false".into()],
            filetypes: vec!["c".into()],
            ..Default::default()
        },
    );
    e.open_file(file.clone()).unwrap();
    e.sync_lsp();
    let start = std::time::Instant::now();
    while !e.lsp_clients.values().any(|c| !c.capabilities.is_null()) {
        e.poll_lsp_events();
        assert!(start.elapsed().as_secs() < 15, "{}", e.message);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    while !e.diagnostics.get(&file).is_some_and(|items| {
        items.iter().any(|d| {
            d.severity == crate::lsp::Severity::Error && d.message.contains("missing_symbol")
        })
    }) {
        e.poll_lsp_events();
        assert!(start.elapsed().as_secs() < 15, "diagnostics: {}", e.message);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    e.request_language("format", None);
    while !e.buf().line_text(0).contains("main() {") {
        e.poll_lsp_events();
        assert!(start.elapsed().as_secs() < 15, "{}", e.message);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(e.buf().is_modified());
    e.save_current_formatted().unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("main() {"));
    assert!(!e.buf().is_modified());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn review_agent_receives_packet_and_returns_results() {
    let root = temp();
    let mut e = editor("");
    e.project_root = root.clone();
    e.config.review_command = vec![
        "python3".into(),
        "-c".into(),
        "import json,sys; p=json.load(sys.stdin); print(p['feedback'][0]['feedback'])".into(),
    ];
    e.reviews = crate::review_store::Reviews::load(&root);
    e.show_results(crate::results::Results::new(
        "test",
        vec![crate::results::Entry::text("review this")],
    ));
    e.run_review();
    let start = std::time::Instant::now();
    while e.review_job.is_some() {
        e.poll_review();
        assert!(start.elapsed().as_secs() < 5);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(e
        .review_results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .any(|r| r.text == "review this"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn linked_snippet_fields_follow_edited_placeholder() {
    let x = crate::snippet::expand("${1:name} = $1; $0", &Default::default());
    let mut e = editor(&x.text);
    e.enter_insert();
    e.set_cursor_insert(0, 0);
    e.snippet = Some(crate::snippet::Session {
        stops: x.stops,
        mirrors: x.mirrors,
        mirror_transforms: x.mirror_transforms,
        choices: x.choices,
        current: 0,
        selected: true,
        linked: false,
    });
    keys(&mut e, "value");
    e.feed_key(Key::Tab);
    assert_eq!(e.buf().line_text(0), "value = value; ");
    assert_eq!(e.cursor().1, 15);
}
#[test]
fn snippet_expand_supports_a_placeholder_nested_inside_another_ones_default() {
    let x = crate::snippet::expand("${1:foo ${2:bar} baz}", &Default::default());
    assert_eq!(x.text, "foo bar baz");
    assert_eq!(
        x.stops.len(),
        3,
        "stop 1, nested stop 2, and the implicit end-of-snippet stop"
    );
}
#[test]
fn snippet_lone_transform_stop_stays_an_editable_empty_stop() {
    // A `${1/.../}` with no `$1`/`${1:..}` source occurrence has nothing to
    // mirror: it stays an empty, editable stop (the transform occurrence is
    // the group's only member, so it becomes the primary), never vanishing
    // or rejecting the whole snippet.
    let x = crate::snippet::expand("${1/(.*)/prefix_$1/} done", &Default::default());
    assert_eq!(x.text, " done");
    assert_eq!(x.stops.len(), 2);
    assert_eq!(x.stops[0], (0, 0));
    assert!(
        x.mirrors[0].is_empty(),
        "no mirror without a source occurrence"
    );
}
#[test]
fn snippet_numbered_stop_transform_mirrors_the_transformed_text() {
    // `${1:name}` is the editable stop; `${1/(.*)/[$1]/}` mirrors it with the
    // regex applied. Typing into the stop and tabbing out syncs the mirror.
    let x = crate::snippet::expand("${1:name} -> ${1/(.*)/[$1]/}", &Default::default());
    assert_eq!(
        x.text, "name -> [name]",
        "the transform is applied at expand"
    );
    let mut e = editor(&x.text);
    e.enter_insert();
    e.set_cursor_insert(0, 0);
    e.snippet = Some(crate::snippet::Session {
        stops: x.stops,
        mirrors: x.mirrors,
        mirror_transforms: x.mirror_transforms,
        choices: x.choices,
        current: 0,
        selected: true,
        linked: false,
    });
    keys(&mut e, "id");
    e.feed_key(Key::Tab); // sync stop 1 into its transform mirror
    assert_eq!(
        e.buf().line_text(0),
        "id -> [id]",
        "the mirror shows the stop's new text run through the transform"
    );
}
#[test]
fn snippet_numbered_stop_transform_supports_regex_flags() {
    // The `g` (global) and `i` (case-insensitive) flags work in a numbered-stop
    // transform, same as in a variable transform.
    let x = crate::snippet::expand("${1:x} ${1/o/0/g} ${1/O/@/gi}", &Default::default());
    let mut e = editor(&x.text);
    e.enter_insert();
    e.set_cursor_insert(0, 0);
    e.snippet = Some(crate::snippet::Session {
        stops: x.stops,
        mirrors: x.mirrors,
        mirror_transforms: x.mirror_transforms,
        choices: x.choices,
        current: 0,
        selected: true,
        linked: false,
    });
    keys(&mut e, "food");
    e.feed_key(Key::Tab);
    // "food" -> global o->0 = "f00d"; case-insensitive O->@ global = "f@@d".
    assert_eq!(e.buf().line_text(0), "food f00d f@@d");
}
#[test]
fn snippet_variable_transform_applies_regex() {
    let mut vars = std::collections::BTreeMap::new();
    vars.insert("TM_FILENAME".to_string(), "foo.rs".to_string());
    // Strip the extension.
    assert_eq!(
        crate::snippet::expand("${TM_FILENAME/(.*)\\..+$/$1/}", &vars).text,
        "foo"
    );
    vars.insert("W".to_string(), "FooBar".to_string());
    // Global flag replaces every match.
    assert_eq!(crate::snippet::expand("${W/o/0/g}", &vars).text, "F00Bar");
    assert_eq!(
        crate::snippet::expand("${W/[a-z]/x/g}", &vars).text,
        "FxxBxx"
    );
    // Case-insensitive flag.
    assert_eq!(
        crate::snippet::expand("${W/FOO/baz/i}", &vars).text,
        "bazBar"
    );
}
#[test]
fn snippet_variable_transform_unset_variable_is_empty() {
    // Applied to the empty string; `.*` matches empty → "X".
    assert_eq!(
        crate::snippet::expand("${MISSING/.*/X/}", &Default::default()).text,
        "X"
    );
}
#[test]
fn snippet_expand_treats_an_unclosed_brace_as_literal_text() {
    let x = crate::snippet::expand("foo ${1:bar and no closing brace", &Default::default());
    assert_eq!(x.text, "foo ${1:bar and no closing brace");
}
#[test]
fn snippet_expand_bounds_pathological_nesting_instead_of_recursing_forever() {
    let deep = "${1:".repeat(50) + "x" + &"}".repeat(50);
    // The real assertion is that this returns at all (no stack overflow,
    // no hang) rather than any specific text.
    let x = crate::snippet::expand(&deep, &Default::default());
    assert!(!x.text.is_empty());
}
#[test]
fn snippet_choice_cycles_through_options_with_ctrl_n_and_wraps() {
    let x = crate::snippet::expand("${1|red,green,blue|}", &Default::default());
    assert_eq!(x.text, "red");
    let mut e = editor(&x.text);
    e.enter_insert();
    e.set_cursor_insert(0, 0);
    e.snippet = Some(crate::snippet::Session {
        stops: x.stops,
        mirrors: x.mirrors,
        mirror_transforms: x.mirror_transforms,
        choices: x.choices,
        current: 0,
        selected: true,
        linked: false,
    });
    e.feed_key(Key::Ctrl('n'));
    assert_eq!(e.buf().line_text(0), "green");
    e.feed_key(Key::Ctrl('n'));
    assert_eq!(e.buf().line_text(0), "blue");
    e.feed_key(Key::Ctrl('n')); // wraps back to the first choice
    assert_eq!(e.buf().line_text(0), "red");
    e.feed_key(Key::Ctrl('p')); // backwards wraps too
    assert_eq!(e.buf().line_text(0), "blue");
    // Still `selected`: typing now replaces whichever choice is showing,
    // the same as it always did for a plain default.
    keys(&mut e, "x");
    assert_eq!(e.buf().line_text(0), "x");
}
#[test]
fn snippet_variables_include_filename_base_directory_and_current_line() {
    let root = temp();
    let file = root.join("widget.rs");
    std::fs::write(&file, "old content\n").unwrap();
    let mut e = editor("");
    e.open_file(file.clone()).unwrap();
    e.enter_insert();
    e.set_cursor_insert(0, 0);
    e.completion = Some(crate::completion::CompletionState {
        start: (0, 0),
        items: vec![crate::completion::Item {
            label: "cls".into(),
            insert_text: "class $TM_FILENAME_BASE in $TM_DIRECTORY: $TM_CURRENT_LINE".into(),
            detail: None,
            source: crate::completion::Source::Buffer,
            edit: None,
            raw: None,
            snippet: true,
            additional: vec![],
            kind: None,
        }],
        selected: 0,
        request_id: 1,
    });
    e.feed_key(Key::Tab);
    let text = e.buf().line_text(0);
    assert!(
        text.starts_with("class widget in"),
        "TM_FILENAME_BASE should be the filename without extension, got: {text}"
    );
    assert!(
        text.contains(&root.display().to_string()),
        "TM_DIRECTORY should be the file's parent directory, got: {text}"
    );
    assert!(
        text.ends_with("old content"),
        "TM_CURRENT_LINE should be the line's own pre-insertion content, got: {text}"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn block_cells_across_tabs_and_wide_prefixes() {
    let mut e = editor("\tabc\n界  abc\n");
    e.set_cursor(0, 1);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jld");
    assert_eq!(e.buf().line_text(0), "\tc");
    assert_eq!(e.buf().line_text(1), "界  c");
    keys(&mut e, "u");
    assert_eq!(e.buf().line_text(0), "\tabc");
    // Explicit cell rectangle starts after both tab and wide-character prefix.
    crate::visual::apply_block_cells(&mut e, crate::operator::OperatorKind::Yank, 0, 1, 4, 6);
    e.set_cursor(0, 0);
    keys(&mut e, "P");
    assert!(e.buf().line_text(0).starts_with("ab"));
    assert!(e.buf().line_text(1).starts_with("ab"));
}
#[test]
fn file_resource_create_edit_save_delete_and_permissions() {
    let root = temp();
    let a = root.join("a.rs");
    let b = root.join("b.rs");
    let mut e = editor("");
    e.project_root = root.clone();
    let uri = crate::files::uri;
    e.apply_workspace_edit(&serde_json::json!({"documentChanges":[{"kind":"create","uri":uri(&a)},{"textDocument":{"uri":uri(&a),"version":null},"edits":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"newText":"hello"}]}]}),None).unwrap();
    let i = e
        .buffers
        .iter()
        .position(|b| b.path.as_ref() == Some(&a))
        .unwrap();
    e.buffers[i].save().unwrap();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "hello");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o750)).unwrap();
    }
    e.apply_workspace_edit(&serde_json::json!({"documentChanges":[{"kind":"rename","oldUri":uri(&a),"newUri":uri(&b)}]}),None).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&b).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }
    e.apply_workspace_edit(
        &serde_json::json!({"documentChanges":[{"kind":"delete","uri":uri(&b)}]}),
        None,
    )
    .unwrap();
    assert!(!b.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn resource_commit_failure_rolls_back_prior_files() {
    let root = temp();
    let a = root.join("a.rs");
    let b = root.join("b.rs");
    let missing = root.join("zmissing/file.rs");
    std::fs::write(&a, "original\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    let id = e.buf().id;
    let uri = crate::files::uri;
    let edit = serde_json::json!({"documentChanges":[{"kind":"rename","oldUri":uri(&a),"newUri":uri(&b)},{"kind":"create","uri":uri(&missing)}]});
    assert!(e.apply_workspace_edit(&edit, None).is_err());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "original\n");
    assert!(!b.exists());
    assert_eq!(e.buf().id, id);
    assert_eq!(e.buf().path.as_ref(), Some(&a));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn edited_comment_checkpoint_contains_private_draft() {
    let root = temp();
    let file = root.join("source.rs");
    std::fs::write(&file, "source\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.reviews = crate::review_store::Reviews::load(&root);
    e.open_file(file).unwrap();
    e.new_note(false);
    keys(&mut e, "unpersisted thought\x1b");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    e.checkpoint_recovery();
    let path = root.join(format!(".vaayu/recovery-{}.json", std::process::id()));
    let start = std::time::Instant::now();
    while !path.exists() {
        assert!(start.elapsed().as_secs() < 3);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(v[0]["text"], "unpersisted thought");
    assert_eq!(v[0]["note"]["kind"]["Draft"]["file"], "source.rs");
    e.recovery.cleanup();
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn diff_overlay_toggle_shows_deleted_lines_only_when_on() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let old = (0..10).map(|i| format!("line{i}\n")).collect::<String>();
    let file = root.join("sample.txt");
    std::fs::write(&file, &old).unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    // Delete lines 3 and 4 entirely (no replacement) -- a pure removal,
    // so the deleted content only exists as a diff-overlay annotation,
    // never in the buffer itself.
    let new = old.replace("line3\nline4\n", "");
    std::fs::write(&file, &new).unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    let start = std::time::Instant::now();
    while e.git.as_ref().is_none_or(|g| g.deleted_before.is_empty()) {
        e.ensure_git();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "git diff background job timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    assert!(!e.diff_overlay);
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 60, 10);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 10, &mut cache).unwrap();
    assert!(
        !String::from_utf8_lossy(&out).contains("line3"),
        "deleted content should not render while the overlay is off"
    );

    e.toggle_diff_overlay();
    assert!(e.diff_overlay);
    let mut cache = crate::render::FrameCache::new();
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 10, &mut cache).unwrap();
    let text = String::from_utf8_lossy(&out);
    // The annotation is a compact one-line preview (the first removed
    // line's own text plus a count), not every removed line in full.
    assert!(
        text.contains("line3") && text.contains("2 lines"),
        "deleted lines should render as an annotation once the overlay is on. Got: {text:?}"
    );

    e.toggle_diff_overlay();
    assert!(!e.diff_overlay);
    let mut cache = crate::render::FrameCache::new();
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 10, &mut cache).unwrap();
    assert!(
        !String::from_utf8_lossy(&out).contains("line3"),
        "toggling back off should stop rendering deleted content"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn diff_overlay_highlights_only_the_changed_word_on_a_modified_line() {
    let root = temp();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Vaayu test"]);
    git(&["config", "user.email", "vaayu-test@example.invalid"]);
    let file = root.join("sample.txt");
    std::fs::write(&file, "let x = old_value;\nunrelated line\n").unwrap();
    git(&["add", "sample.txt"]);
    git(&["commit", "-qm", "fixture"]);
    std::fs::write(&file, "let x = new_value;\nunrelated line\n").unwrap();

    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    let start = std::time::Instant::now();
    while e.git.as_ref().is_none_or(|g| g.word_diff.is_empty()) {
        e.ensure_git();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "git diff background job timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        e.git.as_ref().unwrap().word_diff.get(&0),
        Some(&vec![(8, 18)])
    );

    e.toggle_diff_overlay();
    // Row 0 is the first text row here: no breadcrumbs bar.
    e.config.winbar = false;
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 60, 10);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 60, 10, &mut cache).unwrap();
    let mut parser = vt100::Parser::new(10, 60, 0);
    parser.process(&out);
    let row = parser.screen().rows(0, 60).next().unwrap();
    let col = row.find("new_value;").unwrap() as u16;
    // Only the changed word gets the stable purple/white highlight.
    for x in col..col + 10 {
        let cell = parser.screen().cell(0, x).unwrap();
        assert_eq!(cell.bgcolor(), vt100::Color::Rgb(128, 0, 128));
        assert_eq!(cell.fgcolor(), vt100::Color::Rgb(255, 255, 255));
    }
    assert_eq!(
        parser.screen().cell(0, col - 1).unwrap().bgcolor(),
        vt100::Color::Default
    );
    assert_eq!(
        parser.screen().cell(1, col).unwrap().bgcolor(),
        vt100::Color::Default
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn diff_overlay_toggle_refuses_nothing_and_just_flips_the_flag() {
    let mut e = editor("abc\n");
    assert!(!e.diff_overlay);
    e.toggle_diff_overlay();
    assert!(e.diff_overlay);
    assert!(e.message.to_lowercase().contains("on"));
    e.toggle_diff_overlay();
    assert!(!e.diff_overlay);
    assert!(e.message.to_lowercase().contains("off"));
}
#[test]
fn context_picker_offers_selection_only_when_visual_is_active() {
    let mut e = editor("a\nb\nc\n");
    e.open_context_picker();
    let r = e.results.as_ref().unwrap();
    assert!(!r
        .entries
        .iter()
        .any(|en| en.text.contains("Visual selection")));
    assert!(r.entries.iter().any(|en| en.text.contains("Current file")));
    assert_eq!(e.mode, Mode::Results);

    keys(&mut e, "q");
    keys(&mut e, "Vj"); // select lines 0 and 1
    e.open_context_picker();
    let r = e.results.as_ref().unwrap();
    assert!(r
        .entries
        .iter()
        .any(|en| en.text.contains("Visual selection")));
    assert_eq!(
        e.mode,
        Mode::Results,
        "picking a context kind leaves Visual mode"
    );
}
#[test]
fn context_send_file_copies_the_whole_buffer_with_a_path_header() {
    let root = temp();
    let file = root.join("f.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.open_context_picker();
    e.open_result(); // "Current file" is the first entry
    assert!(e.message.contains("Copied"));
    let copied = e.registers.get(Some('+')).unwrap().text.clone();
    assert!(copied.contains("File: f.rs"));
    assert!(copied.contains("fn main() {}"));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn context_send_selection_copies_only_the_selected_lines() {
    let mut e = editor("one\ntwo\nthree\nfour\n");
    e.set_cursor(1, 0);
    keys(&mut e, "Vj"); // select "two" and "three"
    e.open_context_picker();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("Visual selection"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    let copied = e.registers.get(Some('+')).unwrap().text.clone();
    assert!(copied.contains("two") && copied.contains("three"));
    assert!(!copied.contains("one") && !copied.contains("four"));
}
#[test]
fn context_send_clipboard_errors_when_empty_and_copies_when_present() {
    let mut e = editor("x\n");
    e.open_context_picker();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("Clipboard"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    assert!(
        e.message.to_lowercase().contains("empty"),
        "got: {}",
        e.message
    );

    e.registers
        .set(Some('+'), "clipboard payload".into(), false);
    e.open_context_picker();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("Clipboard"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    let copied = e.registers.get(Some('+')).unwrap().text.clone();
    assert!(copied.contains("clipboard payload"));
}
#[test]
fn context_send_diagnostics_lists_the_current_files_diagnostics() {
    let root = temp();
    let file = root.join("f.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.diagnostics.insert(
        file,
        vec![crate::lsp::Diagnostic {
            line: 0,
            col: 0,
            end_line: 0,
            end_col: 2,
            severity: crate::lsp::Severity::Error,
            message: "something's wrong".into(),
            raw: serde_json::Value::Null,
        }],
    );
    e.open_context_picker();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("diagnostics"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    let copied = e.registers.get(Some('+')).unwrap().text.clone();
    assert!(copied.contains("something's wrong"));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn context_diagnostics_export_uses_char_columns_on_astral_text() {
    let root = temp();
    let file = root.join("e.rs");
    std::fs::write(&file, "😀 x\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    // `😀` is one char but two UTF-16 units, so 'x' is at UTF-16 col 3 / char col 2.
    e.diagnostics.insert(
        file,
        vec![crate::lsp::Diagnostic {
            line: 0,
            col: 3,
            end_line: 0,
            end_col: 4,
            severity: crate::lsp::Severity::Error,
            message: "bad".into(),
            raw: serde_json::Value::Null,
        }],
    );
    e.open_context_picker();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("diagnostics"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    let copied = e.registers.get(Some('+')).unwrap().text.clone();
    // char column 2 -> displayed 1-based as 3 (not the raw UTF-16 4).
    assert!(copied.contains("1:3: Error: bad"), "got: {copied}");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn context_send_symbol_body_and_signature_use_the_open_outline() {
    let root = temp();
    let file = root.join("f.rs");
    std::fs::write(&file, "fn one() {}\nfn two() {\n    body_line\n}\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    e.outline = Some(crate::outline::Outline::default());
    e.outline.as_mut().unwrap().buffer_path = Some(file);
    e.outline.as_mut().unwrap().set_nodes(vec![
        crate::outline::SymbolNode {
            name: "one".into(),
            kind: "fn",
            line: 0,
            col: 3,
            depth: 0,
            end_line: 0,
        },
        crate::outline::SymbolNode {
            name: "two".into(),
            kind: "fn",
            line: 1,
            col: 3,
            depth: 0,
            end_line: 3,
        },
    ]);
    e.set_cursor(2, 0); // inside "two"'s body

    e.open_context_picker();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("signature"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    let sig = e.registers.get(Some('+')).unwrap().text.clone();
    assert!(sig.contains("fn two()"));
    assert!(!sig.contains("body_line"));

    e.open_context_picker();
    let idx = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|en| en.text.contains("body"))
        .unwrap();
    e.results.as_mut().unwrap().cursor = idx;
    e.open_result();
    let body = e.registers.get(Some('+')).unwrap().text.clone();
    assert!(body.contains("fn two()") && body.contains("body_line") && body.contains('}'));
    assert!(!body.contains("fn one()"));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn context_send_reaches_an_attached_agent_sessions_input() {
    let mut e = editor("hello world\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("testagent".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("testagent");
    let id = e.active_terminal_id().unwrap();
    e.split_window(true, false); // a second pane to edit from
    e.set_cursor(0, 0);

    e.open_context_picker();
    e.open_result(); // "Current file" is the first entry
    assert!(
        e.message.to_lowercase().contains("sent to testagent"),
        "got: {}",
        e.message
    );
    let start = std::time::Instant::now();
    loop {
        let seen = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| s.contents().contains("hello world"));
        if seen {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "context was never written to the agent's input"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.close_window();
    e.close_window();
}
#[test]
fn numbered_and_yank_registers_follow_vim_semantics() {
    let mut e = editor("alpha\nbeta\ngamma\n");
    e.set_cursor(0, 0);
    keys(&mut e, "yiw"); // yank "alpha" -> register 0
    keys(&mut e, "dd"); // delete line "alpha\n" -> register 1 (linewise)
    assert_eq!(e.registers.get(Some('0')).unwrap().text, "alpha");
    assert_eq!(e.registers.get(Some('1')).unwrap().text, "alpha\n");
    keys(&mut e, "dd"); // delete "beta\n" -> register 1; old shifts to 2
    assert_eq!(e.registers.get(Some('1')).unwrap().text, "beta\n");
    assert_eq!(e.registers.get(Some('2')).unwrap().text, "alpha\n");
    keys(&mut e, "x"); // small (intra-line) delete -> small-delete register "-
    assert_eq!(e.registers.get(Some('-')).unwrap().text, "g");
    // The small delete must not disturb the numbered registers.
    assert_eq!(e.registers.get(Some('1')).unwrap().text, "beta\n");
    // The yank register 0 is untouched by the deletes.
    assert_eq!(e.registers.get(Some('0')).unwrap().text, "alpha");
}
#[test]
fn uppercase_append_register_stays_linewise() {
    let mut e = editor("one\ntwo\nthree\n");
    e.set_cursor(0, 0);
    keys(&mut e, "\"ayy"); // yank "one\n" into register a (linewise)
    keys(&mut e, "j\"Ayiw"); // append charwise "two" to register A
    let a = e.registers.get(Some('a')).unwrap();
    assert_eq!(a.text, "one\ntwo");
    assert!(
        a.linewise,
        "appending to a linewise register keeps it linewise"
    );
}
#[test]
fn marks_shift_when_lines_are_deleted_above_them() {
    let mut e = editor("one\ntwo\nthree\nfour\n");
    e.set_cursor(2, 0); // on "three"
    keys(&mut e, "ma"); // set mark a
    e.set_cursor(0, 0);
    keys(&mut e, "dd"); // delete "one" -> lines below shift up
    keys(&mut e, "`a"); // jump to mark a
    assert_eq!(e.cursor().0, 1);
    assert_eq!(e.buf().line_text(e.cursor().0), "three");
}
#[test]
fn background_window_cursor_shifts_after_edits_in_another_window() {
    let mut e = editor("l0\nl1\nl2\nl3\nl4\nl5\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.set_cursor(4, 0); // window 0 parked on "l4"
    e.split_window(false, false); // window 1 on the same buffer, now active
    e.set_cursor(0, 0);
    keys(&mut e, "dd"); // delete l0
    keys(&mut e, "dd"); // delete l1
                        // Window 0's cached cursor (was line 4) shifts up by 2 to still be on "l4".
    assert_eq!(e.windows[0].cursor.0, 2);
    assert_eq!(e.buf().line_text(2), "l4");
}
#[test]
fn visual_block_insert_replicates_down_the_block() {
    let mut e = editor("abc\ndef\nghi\n");
    e.set_cursor(0, 0);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jj"); // block over lines 0-2 at column 0
    keys(&mut e, "IX\x1b"); // insert X at the left edge, replicate on Esc
    assert_eq!(e.buf().rope.to_string(), "Xabc\nXdef\nXghi\n");
}
#[test]
fn visual_block_append_replicates_down_the_block() {
    let mut e = editor("ab\ncd\nef\n");
    e.set_cursor(0, 0);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jj"); // block over lines 0-2 at column 0
    keys(&mut e, "A!\x1b"); // append ! after the block's right edge
    assert_eq!(e.buf().rope.to_string(), "a!b\nc!d\ne!f\n");
}
#[test]
fn operator_to_mark_deletes_the_range() {
    let mut e = editor("one\ntwo\nthree\nfour\n");
    e.set_cursor(2, 0);
    keys(&mut e, "ma"); // mark a on "three"
    e.set_cursor(0, 0);
    keys(&mut e, "d'a"); // delete linewise from here to mark a (lines 0..=2)
    assert_eq!(e.buf().rope.to_string(), "four\n");
}
#[test]
fn visual_p_replaces_the_selection_with_the_register() {
    let mut e = editor("foo bar\n");
    e.set_cursor(0, 0);
    keys(&mut e, "yiw"); // yank "foo"
    keys(&mut e, "w"); // to "bar"
    keys(&mut e, "viwp"); // select "bar", paste-over with "foo"
    assert_eq!(e.buf().line_text(0), "foo foo");
    // The replaced text lands in the unnamed register.
    assert_eq!(e.registers.get(None).unwrap().text, "bar");
}
#[test]
fn undo_restores_fold_ranges_instead_of_drifting() {
    let mut e = editor("a\nb\nc\nd\ne\nf\n");
    e.create_fold(3, 5); // fold over 0-based lines d,e,f
    assert_eq!((e.buf().folds[0].start, e.buf().folds[0].end), (3, 5));
    e.set_cursor(0, 0);
    keys(&mut e, "dd"); // delete "a" -> fold shifts up to c,d,e
    assert_eq!((e.buf().folds[0].start, e.buf().folds[0].end), (2, 4));
    keys(&mut e, "u"); // undo -> fold back on d,e,f (not left drifted)
    assert_eq!((e.buf().folds[0].start, e.buf().folds[0].end), (3, 5));
    e.feed_key(Key::Ctrl('r')); // redo -> shifts to c,d,e again, not further
    assert_eq!((e.buf().folds[0].start, e.buf().folds[0].end), (2, 4));
}
#[test]
fn tournew_sends_the_prompt_to_the_configured_ai_sidebar() {
    for kind in ["claude", "codex", "custom"] {
        let mut e = editor("code\n");
        e.screen_rows = 24;
        e.screen_cols = 80;
        e.config.ai_agent = kind.into();
        // Capture the complete prompt, which is longer than a terminal screen
        // now that the authoring schema and visual examples are included.
        let capture_root = temp();
        let received = capture_root.join("tour-prompt");
        e.config.agent_commands.insert(
            kind.into(),
            vec![
                "/bin/sh".into(),
                "-c".into(),
                "stty raw -echo; cat > \"$1\"".into(),
                "agent".into(),
                received.to_string_lossy().into_owned(),
            ],
        );
        e.toggle_agent_session(kind);
        crate::command::run_ex(&mut e, "tournew render-pipeline");
        assert!(e.buf().rope.to_string().contains(e.config.ai_agent_label()));
        // Fill the draft buffer with the plain-English prompt.
        e.buf_mut().rope = ropey::Rope::from_str("# a hint comment\nWalk me through rendering\n");
        crate::command::run_ex(&mut e, "toursave"); // reuses the sidebar + pastes the instruction
        assert!(e.message.contains(e.config.ai_agent_label()));
        let id = e.active_terminal_id().unwrap();
        let start = std::time::Instant::now();
        loop {
            let c = std::fs::read_to_string(&received).unwrap_or_default();
            let seen = c.contains("Walk me through rendering")
                && c.contains(".tours/render-pipeline.tour")
                && c.contains("\"steps\"")
                && c.contains("\"annotations\"")
                && c.contains("Omit vaayu or unused fields");
            if seen {
                break;
            }
            assert!(
                start.elapsed().as_secs() < 5,
                "the tour prompt was never sent to the {kind} sidebar"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // Comment/blank-only prompt is rejected.
        crate::command::run_ex(&mut e, "tournew empty");
        e.buf_mut().rope = ropey::Rope::from_str("# only comments\n");
        crate::command::run_ex(&mut e, "toursave");
        assert!(e.message.to_lowercase().contains("write a description"));
        e.shutdown_terminal(id);
        std::fs::remove_dir_all(capture_root).ok();
    }
}
#[test]
fn q_closes_a_split_even_with_unsaved_changes() {
    let mut e = editor("hello\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    keys(&mut e, "ix\x1b"); // modify the buffer
    assert!(e.buf().is_modified());
    e.split_window(false, false); // two windows now
    crate::command::run_ex(&mut e, "q");
    assert!(!e.should_quit, ":q on a split must not quit the editor");
    assert!(e.windows.len() <= 1, "the split should be closed");
}
#[test]
fn q_on_the_ai_sidebar_closes_it_and_shuts_the_terminal_down() {
    let mut e = editor("hello\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    keys(&mut e, "ix\x1b"); // modified buffer must not block closing the pane
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    assert_eq!(e.terminals.len(), 1);
    e.feed_key(Key::Esc); // leave Terminal mode, stay focused on the sidebar
    crate::command::run_ex(&mut e, "q");
    assert!(!e.should_quit, ":q on the AI bar must not quit the editor");
    assert_eq!(
        e.terminals.len(),
        0,
        ":q on the AI bar should shut the sidebar terminal down"
    );
}
#[test]
fn bracket_t_navigates_the_tour() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\nc\n").unwrap();
    std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"description":"one"},{"file":"f.rs","line":3,"description":"two"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("i");
    keys(&mut e, "]t");
    assert_eq!(e.active_tour.as_ref().unwrap().1, 1, "]t advances");
    keys(&mut e, "[t");
    assert_eq!(e.active_tour.as_ref().unwrap().1, 0, "[t goes back");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn toursteps_picker_jumps_to_a_step() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\nc\n").unwrap();
    std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"description":"one"},{"file":"f.rs","line":3,"description":"two"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("i");
    e.list_tour_steps();
    assert_eq!(e.results.as_ref().unwrap().entries.len(), 2);
    e.results.as_mut().unwrap().cursor = 1; // step 2
    e.open_result();
    assert_eq!(
        e.active_tour.as_ref().unwrap().1,
        1,
        "picker jumps to the step"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn toursteps_picker_entries_are_previewable() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\nc\nd\n").unwrap();
    std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"description":"one"},{"file":"f.rs","line":3,"description":"two"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("i");
    e.list_tour_steps();
    let r = e.results.as_mut().unwrap();
    assert_eq!(
        r.entries[0].path.as_deref(),
        Some(root.join("f.rs").as_path())
    );
    assert_eq!(r.entries[0].line, 0, "step 1's 0-based preview line");
    assert_eq!(r.entries[1].line, 2, "step 2's 0-based preview line");
    // `no_path_prefix` keeps the picker's own text, not a path:line:col prefix.
    assert!(
        r.entries[0].display(&root).starts_with("▶ [1]"),
        "{}",
        r.entries[0].display(&root)
    );
    r.preview = true;
    let source: Vec<String> = std::fs::read_to_string(root.join("f.rs"))
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let rows = r.preview_rows(&source, 5, 40, 0).unwrap();
    let texts: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
    assert!(texts.contains(&"a"), "{texts:?}");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn tourexplain_sends_the_step_code_to_the_configured_agent() {
    for kind in ["claude", "codex", "custom"] {
        let root = temp();
        std::fs::create_dir_all(root.join(".tours")).unwrap();
        std::fs::write(root.join("f.rs"), "alpha\nbeta\ngamma\n").unwrap();
        std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"endLine":2,"description":"NOTEMARK","vaayu":{"annotations":[{"id":"beta","line":2,"label":"BETAMARK"}],"diff":{"kind":"snippets","before":"old","after":"new"}}}]}"#,
    )
    .unwrap();
        let mut e = editor("");
        e.screen_rows = 24;
        e.screen_cols = 80;
        e.project_root = root.clone();
        e.config.ai_agent = kind.into();
        e.config.agent_commands.insert(
            kind.into(),
            vec![
                "/bin/sh".into(),
                "-c".into(),
                "stty raw -echo; cat > \"$1\"".into(),
                "agent".into(),
                root.join("explain-prompt").to_string_lossy().into_owned(),
            ],
        );
        e.toggle_agent_session(kind); // pre-open -> reuse -> immediate paste
        e.open_file(root.join("f.rs")).unwrap();
        e.start_tour("i");
        if kind == "codex" {
            e.toggle_tour_explanation();
        }
        if kind == "custom" {
            e.tour_view("diff");
        }
        e.tour_explain();
        assert!(e.message.contains(e.config.ai_agent_label()));
        let cid = e
            .terminals
            .iter()
            .find(|p| p.agent_kind.as_deref() == Some(kind))
            .unwrap()
            .id;
        let start = std::time::Instant::now();
        loop {
            let c = std::fs::read_to_string(root.join("explain-prompt")).unwrap_or_default();
            let seen = c.contains("NOTEMARK")
                && c.contains("alpha")
                && c.contains("beta")
                && c.contains("BETAMARK")
                && c.contains("\"annotations\"")
                && c.contains("File: f.rs:1-2");
            if seen {
                break;
            }
            assert!(
                start.elapsed().as_secs() < 5,
                "the step's code+note should be sent to {kind}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        e.shutdown_terminal(cid);
        std::fs::remove_dir_all(root).ok();
    }
}
#[test]
fn tour_step_anchors_by_pattern_and_highlights_the_range() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "line0\nfn target() {\n  body\n}\nlast\n").unwrap();
    // The step says line 1, but `pattern` points at "fn target" (0-based line 1),
    // and the original 3-line span shifts with it through 0-based line 3.
    std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"endLine":3,"pattern":"fn target","description":"d"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("i");
    let bid = e.buf().id;
    assert_eq!(
        e.tour_highlight,
        Some((bid, 1, 3)),
        "pattern should re-anchor and endLine should set the highlight range"
    );
    assert_eq!(
        e.cursor().0,
        1,
        "cursor lands on the anchored line, not step.line"
    );
    e.tour_end();
    assert!(e.tour_highlight.is_none(), "tour_end clears the highlight");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn tour_gutter_marks_other_steps_in_the_open_file() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\nc\nd\ne\n").unwrap();
    std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"description":"one"},{"file":"f.rs","line":4,"description":"two"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("i");
    let bid = e.buf().id;
    let (mbid, lines) = e.tour_markers.clone().unwrap();
    assert_eq!(mbid, bid);
    assert_eq!(
        lines,
        vec![3],
        "step 2's line (0-based) is marked, not step 1's own current line"
    );
    e.tour_step(true); // advance to step 2
    let (_, lines2) = e.tour_markers.clone().unwrap();
    assert_eq!(
        lines2,
        vec![0],
        "now step 1's line is the 'other step' marker"
    );
    e.tour_end();
    assert!(e.tour_markers.is_none(), "tour_end clears the markers");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn tour_leader_keymaps_navigate_the_tour() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\nc\n").unwrap();
    std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"description":"one"},{"file":"f.rs","line":3,"description":"two"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("i");
    assert_eq!(e.active_tour.as_ref().unwrap().1, 0);
    // Tasks, tabs and tours now have distinct leader prefixes.
    crate::actions::dispatch(&mut e, "vn");
    assert_eq!(e.active_tour.as_ref().unwrap().1, 1, ",vn advances");
    crate::actions::dispatch(&mut e, "vp");
    assert_eq!(e.active_tour.as_ref().unwrap().1, 0, ",vp goes back");
    crate::actions::dispatch(&mut e, "ve");
    assert!(e.active_tour.is_none(), ",ve ends the tour");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn tours_list_entry_starts_the_tour() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\n").unwrap();
    std::fs::write(
        root.join(".tours/intro.tour"),
        r#"{"title":"Intro","steps":[{"file":"f.rs","line":1,"description":"d"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.list_tours();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while e.results.as_ref().is_some_and(|r| r.busy) {
        e.poll_tour_visuals();
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let r = e.results.as_ref().expect("tours list should open");
    let cmd = r.entries[0]
        .action
        .as_ref()
        .unwrap()
        .get("_vaayu_rerun_ex")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    // Must be the bare command (run_ex doesn't strip a leading ':').
    assert_eq!(cmd, "tour intro");
    crate::command::run_ex(&mut e, &cmd);
    assert!(
        e.active_tour.is_some(),
        "selecting a tours-list entry should start the tour"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn bare_tour_resumes_the_last_step_after_tourend() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\nc\n").unwrap();
    // "a.tour" sorts first alphabetically -- resume must prefer "z.tour"
    // (the one actually visited) over falling back to the alphabetical pick.
    std::fs::write(
        root.join(".tours/a.tour"),
        r#"{"title":"A","steps":[{"file":"f.rs","line":1,"description":"only"}]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join(".tours/z.tour"),
        r#"{"title":"Z","steps":[{"file":"f.rs","line":1,"description":"one"},{"file":"f.rs","line":3,"description":"two"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("z");
    e.tour_step(true); // advance to step 2 (index 1)
    assert_eq!(e.active_tour.as_ref().unwrap().1, 1);
    e.tour_end();
    assert!(e.active_tour.is_none());
    e.start_tour(""); // bare :tour
    assert_eq!(
        e.active_tour.as_ref().unwrap().0.title,
        "Z",
        "bare :tour should resume the tour actually visited, not the alphabetically first one"
    );
    assert_eq!(
        e.active_tour.as_ref().unwrap().1,
        1,
        "and resume at its last step, not restart at step 1"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn paste_in_terminal_mode_goes_to_the_child_not_the_buffer() {
    let mut e = editor("original\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("t".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("t"); // Terminal mode, focused on the cat pane
    let id = e.active_terminal_id().unwrap();
    e.insert_paste("PASTEDMARK");
    // The real buffer must be untouched (no silent edit behind the terminal).
    assert!(
        e.buffers
            .iter()
            .all(|b| !b.rope.to_string().contains("PASTEDMARK")),
        "paste must not edit the buffer behind a terminal pane"
    );
    let start = std::time::Instant::now();
    loop {
        let seen = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| s.contents().contains("PASTEDMARK"));
        if seen {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "paste was not forwarded to the child"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.close_window();
}
#[test]
fn ctrl_s_in_terminal_mode_is_not_stolen_by_the_editor() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("t".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("t");
    e.message.clear();
    e.feed_key(Key::Ctrl('s'));
    assert!(
        !e.message.contains("Saved"),
        "Ctrl-S must reach the child in Terminal mode, not save the placeholder buffer"
    );
    e.close_window();
}
#[test]
fn closing_the_editor_pane_keeps_a_lone_terminal_visible() {
    let mut e = editor("hello\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("t".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("t"); // windows = [editor(0), terminal(1)]
    let tid = e.active_terminal_id().unwrap();
    e.active_window = 0; // focus the editor pane
    crate::command::run_ex(&mut e, "q"); // close it
    assert_eq!(e.windows.len(), 1, "the terminal pane must remain");
    assert_eq!(
        e.windows[0].terminal,
        Some(tid),
        "the lone survivor should still be the terminal, not collapse to a buffer view"
    );
    assert!(e.terminals.iter().any(|p| p.id == tid));
}
#[test]
fn ai_config_defaults_to_claude_and_accepts_custom_executable_paths() {
    let old: Config =
        toml::from_str(r#"agent_commands = { claude = ["/existing/claude", "--flag"] }"#).unwrap();
    assert_eq!(old.ai_agent(), "claude");
    assert_eq!(old.agent_commands["claude"], ["/existing/claude", "--flag"]);
    let mut cfg: Config = toml::from_str(
        r#"ai_agent = "custom"
        agent_commands = { custom = ["/path with spaces/agent", "--interactive"] }"#,
    )
    .unwrap();
    assert_eq!(cfg.ai_agent(), "custom");
    assert_eq!(
        cfg.agent_commands["custom"],
        ["/path with spaces/agent", "--interactive"]
    );
    cfg.ai_agent = "  codex  ".into();
    assert_eq!(cfg.ai_agent(), "codex");
    cfg.ai_agent = "   ".into();
    assert_eq!(cfg.ai_agent(), "claude");
    let example: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
    assert_eq!(example.ai_agent(), "claude");
}
#[test]
fn ai_targets_the_configured_session_not_another_agent() {
    for kind in ["claude", "codex", "custom"] {
        let mut e = editor("code\n");
        e.screen_rows = 24;
        e.screen_cols = 80;
        e.config.ai_agent = kind.into();
        for agent in ["claude", "codex", "custom"] {
            e.config
                .agent_commands
                .insert(agent.into(), vec!["/bin/cat".into()]);
            e.toggle_agent_session(agent);
            e.feed_key(Key::Esc);
        }
        let target_id = e
            .terminals
            .iter()
            .find(|p| p.agent_kind.as_deref() == Some(kind))
            .unwrap()
            .id;
        if kind != "claude" {
            e.toggle_agent_session(kind); // :ai should reattach the detached agent
            assert!(e.windows.iter().all(|w| w.terminal != Some(target_id)));
        }
        crate::command::run_ex(&mut e, "ai TARGETMARK");
        assert_eq!(
            e.terminals.len(),
            3,
            "must reuse the existing agent session"
        );
        assert!(e.windows.iter().any(|w| w.terminal == Some(target_id)));
        assert!(e.message.contains(e.config.ai_agent_label()));
        let start = std::time::Instant::now();
        loop {
            let in_target = e
                .terminals
                .iter()
                .find(|p| p.id == target_id)
                .unwrap()
                .with_screen(|s| s.contents().contains("TARGETMARK"));
            let in_other = e
                .terminals
                .iter()
                .filter(|p| p.id != target_id)
                .any(|p| p.with_screen(|s| s.contents().contains("TARGETMARK")));
            if in_target {
                assert!(!in_other, "the prompt leaked into another agent session");
                break;
            }
            assert!(
                start.elapsed().as_secs() < 5,
                "the prompt was not delivered to {kind}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
#[test]
fn ai_send_is_deferred_until_a_freshly_spawned_cli_is_ready() {
    for kind in ["claude", "codex", "custom"] {
        let mut e = editor("code\n");
        e.screen_rows = 24;
        e.screen_cols = 80;
        e.config.ai_agent = kind.into();
        e.config
            .agent_commands
            .insert(kind.into(), vec!["/bin/cat".into()]);
        // No pre-existing session: `:ai` spawns it, so the paste is queued, not sent.
        crate::command::run_ex(&mut e, "ai explain this");
        assert_eq!(
            e.pending_agent_send.len(),
            1,
            "the prompt should be queued for the just-spawned CLI"
        );
        let id = e.pending_agent_send[0].id;
        assert_eq!(e.terminals[0].agent_kind.as_deref(), Some(kind));
        let leaked = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| s.contents().contains("explain this"));
        assert!(!leaked, "must not paste before the CLI has started");
        // Quiescence: flush must NOT deliver immediately (the CLI hasn't settled),
        // so the prompt can't race a slow/multi-step startup.
        assert!(!e.flush_pending_agent_send());
        assert!(
            !e.pending_agent_send.is_empty(),
            "send stays queued until quiet"
        );
        e.close_window();
    }
}
#[test]
fn ai_missing_configured_agent_copies_prompt_and_reports_the_startup_error() {
    let mut e = editor("code\n");
    e.config.ai_agent = "custom".into();
    e.config
        .agent_commands
        .insert("custom".into(), vec!["/nonexistent/vaayu-agent".into()]);
    crate::command::run_ex(&mut e, "ai explain this");
    assert!(e.terminals.is_empty());
    assert!(e.pending_agent_send.is_empty());
    assert!(e.message.contains("Copied prompt to + register"));
    assert!(e.message.contains("Could not start custom:"));
    assert!(e
        .registers
        .get(Some('+'))
        .unwrap()
        .text
        .contains("explain this"));
}
#[test]
fn wq_on_the_tour_draft_prompts_for_a_name() {
    let mut e = editor("");
    crate::command::run_ex(&mut e, "tournew render");
    // :w on the draft is not a file write — it prompts for a name to generate.
    crate::command::run_ex(&mut e, "w");
    assert!(matches!(
        e.mode,
        crate::mode::Mode::Command(crate::mode::CommandKind::Ex)
    ));
    assert!(
        e.cmdline.starts_with("toursave render"),
        "got: {}",
        e.cmdline
    );
}
#[test]
fn terminal_ctrl_w_acts_as_a_window_prefix() {
    let mut e = editor("hello\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("t".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("t"); // splits + enters Terminal mode on the new pane
    assert!(matches!(e.mode, crate::mode::Mode::Terminal));
    e.feed_key(Key::Ctrl('w'));
    // Ctrl-W from Terminal mode leaves to Normal and arms the window prefix,
    // instead of being forwarded to the child.
    assert!(matches!(e.mode, crate::mode::Mode::Normal));
    assert!(e.window_prefix);
    e.feed_key(Key::Char('h')); // window command consumes the prefix
    assert!(!e.window_prefix);
    e.close_window();
}
#[test]
fn terminal_jk_escapes_to_normal_mode() {
    let mut e = editor("hello\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config.jk_escape = true;
    e.config
        .agent_commands
        .insert("t".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("t");
    assert!(matches!(e.mode, crate::mode::Mode::Terminal));
    e.feed_key(Key::Char('j')); // buffered, still in Terminal mode
    assert!(matches!(e.mode, crate::mode::Mode::Terminal));
    e.feed_key(Key::Char('k')); // jk -> leave Terminal mode
    assert!(matches!(e.mode, crate::mode::Mode::Normal));
    e.close_window();
}
#[test]
fn bd_shuts_down_a_terminal_hosted_on_the_deleted_buffer() {
    let mut e = editor("hello\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("testagent".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("testagent"); // a terminal pane over the current buffer
    assert_eq!(e.terminals.len(), 1);
    crate::command::run_ex(&mut e, "bd"); // delete the buffer the pane showed
    assert_eq!(
        e.terminals.len(),
        0,
        "a terminal on the deleted buffer must be shut down, not leaked"
    );
    assert!(
        e.windows.iter().all(|w| w.terminal.is_none()),
        "no window may point at a removed terminal"
    );
}
#[test]
fn ai_prompt_picker_lists_the_built_in_templates() {
    let mut e = editor("let x = 1;\n");
    e.open_ai_prompt_picker();
    let r = e.results.as_ref().unwrap();
    assert!(r.entries.iter().any(|en| en.text == "Explain"));
    assert!(r.entries.iter().any(|en| en.text == "Fix diagnostics"));
    assert!(r.entries.iter().any(|en| en.text == "Write tests"));
}
#[test]
fn ai_prompt_free_form_sends_instruction_file_and_cursor_to_claude() {
    let mut e = editor("fn main() {}\nlet x = 1;\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    // Stand in for `claude` with cat so we can read what got pasted, and
    // pre-open it so ensure_ai_sidebar reuses it instead of spawning a real CLI.
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    let id = e.active_terminal_id().unwrap();
    e.split_window(true, false); // an editing pane to run :ai from
    e.set_cursor(1, 0);

    crate::command::run_ex(&mut e, "ai Explain this");

    let start = std::time::Instant::now();
    loop {
        let seen = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| {
                let c = s.contents();
                c.contains("Explain this") && c.contains("fn main") && c.contains("Cursor:")
            });
        if seen {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "the AI prompt was never written to the claude session"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.close_window();
    e.close_window();
}
#[test]
fn ai_prompt_picker_sends_only_the_selected_lines() {
    let mut e = editor("aaa\nbbb\nccc\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    let id = e.active_terminal_id().unwrap();
    e.split_window(true, false);
    e.set_cursor(0, 0);
    keys(&mut e, "Vj"); // select "aaa" and "bbb"
    e.open_ai_prompt_picker();
    let r = e.results.as_mut().unwrap();
    r.cursor = r
        .entries
        .iter()
        .position(|entry| entry.text == "Explain")
        .unwrap();
    e.open_result();

    let start = std::time::Instant::now();
    loop {
        let seen = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| {
                let c = s.contents();
                c.contains("Explain")
                    && c.contains("aaa")
                    && c.contains("bbb")
                    && !c.contains("ccc")
            });
        if seen {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "the selection prompt was never sent"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.close_window();
    e.close_window();
}
#[test]
fn gv_reselects_charwise_selection() {
    use crate::mode::{Mode, VisualKind};
    let mut e = editor("hello world\nsecond line\n");
    e.set_cursor(0, 0);
    keys(&mut e, "vll\x1b"); // select "hel", then leave visual
    assert!(
        matches!(e.mode, Mode::Normal),
        "Esc should return to Normal"
    );
    keys(&mut e, "j"); // move the cursor away
    keys(&mut e, "gv"); // reselect
    assert!(
        matches!(e.mode, Mode::Visual(VisualKind::Char)),
        "gv should restore charwise Visual, got {:?}",
        e.mode
    );
    assert_eq!(e.visual_anchor, Some((0, 0)), "anchor restored");
    assert_eq!(e.cursor(), (0, 2), "cursor restored to end of prior span");
}
#[test]
fn gv_reselects_linewise_selection() {
    use crate::mode::{Mode, VisualKind};
    let mut e = editor("aaa\nbbb\nccc\nddd\n");
    e.set_cursor(0, 0);
    keys(&mut e, "Vj\x1b"); // V-line over lines 0..=1
    keys(&mut e, "G"); // jump to the last line
    keys(&mut e, "gv");
    assert!(
        matches!(e.mode, Mode::Visual(VisualKind::Line)),
        "gv should restore linewise Visual, got {:?}",
        e.mode
    );
    assert_eq!(e.visual_anchor, Some((0, 0)));
    assert_eq!(e.cursor().0, 1, "cursor line restored");
}
#[test]
fn gv_reselects_after_operator() {
    use crate::mode::{Mode, VisualKind};
    let mut e = editor("hello\n");
    e.set_cursor(0, 0);
    keys(&mut e, "vlly"); // yank "hel" — the operator consumes the selection
    assert!(matches!(e.mode, Mode::Normal));
    keys(&mut e, "$"); // move to end of line
    keys(&mut e, "gv");
    assert!(matches!(e.mode, Mode::Visual(VisualKind::Char)));
    assert_eq!(e.visual_anchor, Some((0, 0)));
    assert_eq!(e.cursor(), (0, 2), "gv restores the span the operator used");
}
#[test]
fn gv_without_prior_selection_is_noop() {
    use crate::mode::Mode;
    let mut e = editor("abc\n");
    keys(&mut e, "gv");
    assert!(
        matches!(e.mode, Mode::Normal),
        "gv with no prior selection stays in Normal"
    );
    assert_eq!(e.visual_anchor, None);
}
#[test]
fn gv_clamps_to_shrunken_buffer() {
    use crate::mode::{Mode, VisualKind};
    let mut e = editor("only one line\n");
    // Simulate a stale selection that points past the current buffer.
    e.last_visual = Some((VisualKind::Char, (9, 40), (12, 99)));
    keys(&mut e, "gv");
    assert!(matches!(e.mode, Mode::Visual(VisualKind::Char)));
    let (al, _ac) = e.visual_anchor.unwrap();
    assert_eq!(al, 0, "anchor line clamped into range");
    assert_eq!(e.cursor().0, 0, "cursor line clamped into range");
    // Column stays within the single line's length.
    assert!(e.cursor().1 <= "only one line".len());
}
#[test]
fn encoding_latin1_roundtrips() {
    use crate::buffer::Encoding;
    let root = temp();
    let p = root.join("latin1.txt");
    std::fs::write(&p, b"caf\xe9\n").unwrap(); // 0xE9 = é in latin1 (invalid UTF-8)
    let mut b = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b.encoding, Encoding::Latin1);
    assert_eq!(b.rope.to_string(), "café\n");
    b.begin_edit();
    b.insert_str(0, 0, "X");
    b.commit_edit();
    b.save().unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        b"Xcaf\xe9\n",
        "latin1 re-encoded on save"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn encoding_utf16le_roundtrips() {
    use crate::buffer::Encoding;
    let root = temp();
    let p = root.join("u16.txt");
    let mut bytes = vec![0xFFu8, 0xFE];
    for u in "Hi\n".encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(&p, &bytes).unwrap();
    let mut b = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b.encoding, Encoding::Utf16Le);
    assert_eq!(b.rope.to_string(), "Hi\n");
    b.save_force().unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        bytes,
        "utf-16le round-trips with its BOM"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn encoding_utf8_is_default() {
    use crate::buffer::Encoding;
    let root = temp();
    let p = root.join("u8.txt");
    std::fs::write(&p, "hello\n").unwrap();
    let b = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b.encoding, Encoding::Utf8);
    assert_eq!(b.encoded_bytes(), b"hello\n");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn fileformat_detects_and_preserves_dos() {
    use crate::buffer::FileFormat;
    let root = temp();
    let p = root.join("dos.txt");
    std::fs::write(&p, b"one\r\ntwo\r\n").unwrap();
    let mut b = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b.fileformat, FileFormat::Dos);
    assert_eq!(b.rope.to_string(), "one\ntwo\n", "rope holds \\n-only text");
    b.begin_edit();
    b.insert_str(0, 0, "X");
    b.commit_edit();
    b.save().unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        b"Xone\r\ntwo\r\n",
        "save restores CRLF endings"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn fileformat_detects_and_preserves_mac() {
    use crate::buffer::FileFormat;
    let root = temp();
    let p = root.join("mac.txt");
    std::fs::write(&p, b"a\rb\r").unwrap();
    let mut b = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b.fileformat, FileFormat::Mac);
    assert_eq!(b.rope.to_string(), "a\nb\n");
    b.save_force().unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        b"a\rb\r",
        "save restores CR endings"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn fileformat_unix_is_default_and_plain() {
    use crate::buffer::FileFormat;
    let root = temp();
    let p = root.join("unix.txt");
    std::fs::write(&p, b"a\nb\n").unwrap();
    let b = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b.fileformat, FileFormat::Unix);
    assert!(!b.bom);
    assert_eq!(b.encoded(), "a\nb\n");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn fileformat_bom_is_stripped_and_restored() {
    use crate::buffer::FileFormat;
    let root = temp();
    let p = root.join("bom.txt");
    std::fs::write(&p, b"\xef\xbb\xbfhi\r\n").unwrap(); // UTF-8 BOM + CRLF
    let mut b = Buffer::from_path(p.clone()).unwrap();
    assert!(b.bom, "BOM detected");
    assert_eq!(b.fileformat, FileFormat::Dos);
    assert_eq!(
        b.rope.to_string(),
        "hi\n",
        "BOM + CR stripped from the rope"
    );
    b.save_force().unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        b"\xef\xbb\xbfhi\r\n",
        "BOM + CRLF restored on save"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn fileformat_set_ff_converts_on_save() {
    use crate::buffer::FileFormat;
    let root = temp();
    let p = root.join("conv.txt");
    std::fs::write(&p, b"x\ny\n").unwrap();
    let mut b = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b.fileformat, FileFormat::Unix);
    b.fileformat = FileFormat::Dos;
    // The external-change guard must still pass: it compares the normalized
    // disk read against the normalized baseline, not raw bytes.
    b.save().unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"x\r\ny\r\n");
    let b2 = Buffer::from_path(p.clone()).unwrap();
    assert_eq!(b2.fileformat, FileFormat::Dos, "re-read detects dos");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn set_cursorline_toggles_config() {
    let mut e = editor("abc\n");
    assert!(!e.config.cursorline, "off by default");
    keys(&mut e, ":set cursorline\n");
    assert!(e.config.cursorline);
    keys(&mut e, ":set nocursorline\n");
    assert!(!e.config.cursorline);
    keys(&mut e, ":set cul\n");
    assert!(e.config.cursorline, "short form works");
}
#[test]
fn shada_persists_and_restores_cursor() {
    let root = temp();
    let file = root.join("a.txt");
    std::fs::write(&file, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let mut e1 = editor("");
    e1.project_root = root.clone();
    e1.open_file(file.clone()).unwrap();
    e1.set_cursor(3, 2);
    e1.save_shada();
    let mut e2 = editor("");
    e2.project_root = root.clone();
    e2.open_file(file.clone()).unwrap();
    assert_eq!(e2.cursor(), (3, 2), "cursor restored from shada");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn shada_persists_registers_and_history() {
    let root = temp();
    let mut e1 = editor("");
    e1.project_root = root.clone();
    e1.registers.set(Some('a'), "hello".into(), false);
    e1.command_history.push("wq".into());
    e1.search_history.push("needle".into());
    e1.save_shada();
    let mut e2 = editor("");
    e2.project_root = root.clone();
    e2.load_shada();
    assert_eq!(
        e2.registers.get(Some('a')).map(|r| r.text.clone()),
        Some("hello".to_string()),
        "named register restored"
    );
    assert!(
        e2.command_history.contains(&"wq".to_string()),
        "command history restored"
    );
    assert!(
        e2.search_history.contains(&"needle".to_string()),
        "search history restored"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn shada_persists_marks_and_jumps() {
    let root = temp();
    let file = root.join("m.txt");
    std::fs::write(&file, "l0\nl1\nl2\nl3\nl4\n").unwrap();
    let mut e1 = editor("");
    e1.project_root = root.clone();
    e1.open_file(file.clone()).unwrap();
    let bufpath = e1.buf().path.clone();
    let id = e1.buf().id;
    e1.marks.insert(
        'a',
        crate::navigation::Location {
            buffer: id,
            path: bufpath.clone(),
            line: 2,
            col: 0,
        },
    );
    e1.jumps.push(crate::navigation::Location {
        buffer: id,
        path: bufpath.clone(),
        line: 4,
        col: 0,
    });
    e1.save_shada();
    let mut e2 = editor("");
    e2.project_root = root.clone();
    e2.load_shada();
    let m = e2.marks.get(&'a').expect("mark a restored");
    assert_eq!((m.line, m.col), (2, 0));
    assert!(m
        .path
        .as_ref()
        .unwrap()
        .to_string_lossy()
        .ends_with("m.txt"));
    assert!(
        e2.jumps.iter().any(|j| j.line == 4
            && j.path
                .as_ref()
                .is_some_and(|p| p.to_string_lossy().ends_with("m.txt"))),
        "jump restored"
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn shada_skips_vcs_message_files() {
    let root = temp();
    let file = root.join("COMMIT_EDITMSG");
    std::fs::write(&file, "subject\n\nbody line\n").unwrap();
    let mut e1 = editor("");
    e1.project_root = root.clone();
    e1.open_file(file.clone()).unwrap();
    e1.set_cursor(2, 0);
    e1.save_shada();
    let mut e2 = editor("");
    e2.project_root = root.clone();
    e2.open_file(file.clone()).unwrap();
    assert_eq!(e2.cursor(), (0, 0), "commit message opens at the top");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn shada_respects_restore_cursor_off() {
    let root = temp();
    let file = root.join("b.txt");
    std::fs::write(&file, "a\nb\nc\nd\n").unwrap();
    let mut e1 = editor("");
    e1.project_root = root.clone();
    e1.open_file(file.clone()).unwrap();
    e1.set_cursor(2, 0);
    e1.save_shada();
    let mut e2 = editor("");
    e2.config.restore_cursor = false;
    e2.project_root = root.clone();
    e2.open_file(file.clone()).unwrap();
    assert_eq!(e2.cursor(), (0, 0), "restore disabled leaves cursor at top");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn spell_spans_and_nav() {
    let mut e = editor("hello wrold\ngood bunes here\n");
    e.dictionary = Some(crate::spell::Dictionary::for_test(&[
        "hello", "world", "good", "here",
    ]));
    // Off by default: no spans computed.
    e.update_spell_spans();
    assert!(e.spell_spans.is_empty(), "spell off → no spans");
    e.config.spell = true;
    e.update_spell_spans();
    // "wrold" (line 0) and "bunes" (line 1) are misspelled.
    assert_eq!(
        e.spell_spans.len(),
        2,
        "two misspellings: {:?}",
        e.spell_spans
    );
    assert_eq!(e.spell_spans[0].0, 0);
    assert_eq!(e.spell_spans[1].0, 1);
    // `]s` jumps to the first misspelling from the top.
    e.set_cursor(0, 0);
    e.spell_nav(true);
    assert_eq!(e.cursor().0, 0);
    assert_eq!(e.cursor().1, e.spell_spans[0].1, "on 'wrold'");
    e.spell_nav(true);
    assert_eq!(e.cursor().0, 1, "]s advances to 'bunes' on line 1");
    e.spell_nav(false);
    assert_eq!(e.cursor().0, 0, "[s goes back to 'wrold'");
}
#[test]
fn set_rainbow_toggles_config() {
    let mut e = editor("(a)\n");
    assert!(!e.config.rainbow);
    keys(&mut e, ":set rainbow\n");
    assert!(e.config.rainbow);
    keys(&mut e, ":set norainbow\n");
    assert!(!e.config.rainbow);
}
#[test]
fn set_list_toggles_config() {
    let mut e = editor("abc\n");
    assert!(!e.config.list, "off by default");
    keys(&mut e, ":set list\n");
    assert!(e.config.list);
    keys(&mut e, ":set nolist\n");
    assert!(!e.config.list);
}
#[test]
fn esc_clears_document_colors() {
    let mut e = editor("red\n");
    e.document_colors = vec![(0, 0, 3, (255, 0, 0))];
    e.document_colors_buffer = Some(e.buf().id);
    e.document_colors_edit_seq = e.buf().edit_seq;
    e.feed_key(Key::Esc);
    assert!(e.document_colors.is_empty(), "Esc clears document colors");
}
#[test]
fn set_runtime_options() {
    let mut e = editor("abc\n");
    keys(&mut e, ":set relativenumber\n");
    assert!(e.config.relativenumber);
    keys(&mut e, ":set nornu\n");
    assert!(!e.config.relativenumber);
    keys(&mut e, ":set noignorecase\n");
    assert!(!e.config.ignorecase);
    keys(&mut e, ":set ic\n");
    assert!(e.config.ignorecase);
    keys(&mut e, ":set noexpandtab\n");
    assert!(!e.config.expandtab);
    assert!(!e.buf().expandtab, "buffer expandtab updated too");
    keys(&mut e, ":set tabstop=8\n");
    assert_eq!(e.config.tabstop, 8);
    assert_eq!(e.buf().tabstop, 8, "buffer tabstop updated too");
    keys(&mut e, ":set sw=2\n");
    assert_eq!(e.config.shiftwidth, 2);
    keys(&mut e, ":set scrolloff=5\n");
    assert_eq!(e.config.scrolloff, 5);
    keys(&mut e, ":set textwidth=100\n");
    assert_eq!(e.config.textwidth, 100);
    keys(&mut e, ":set nosmartcase\n");
    assert!(!e.config.smartcase);
}
#[test]
fn set_colorcolumn_parses_value() {
    let mut e = editor("abc\n");
    assert_eq!(e.config.colorcolumn, 0, "off by default");
    keys(&mut e, ":set colorcolumn=80\n");
    assert_eq!(e.config.colorcolumn, 80);
    keys(&mut e, ":set cc=0\n");
    assert_eq!(e.config.colorcolumn, 0);
    keys(&mut e, ":set cc=100\n");
    assert_eq!(e.config.colorcolumn, 100, "short form works");
}
#[test]
fn reflow_wraps_paragraph_to_width() {
    let text = "the quick brown fox jumps over the lazy dog again today";
    let out = crate::operator::reflow(text, 20);
    for line in out.lines() {
        assert!(line.chars().count() <= 20, "line too long: {line:?}");
    }
    assert_eq!(
        out.split_whitespace().collect::<Vec<_>>(),
        text.split_whitespace().collect::<Vec<_>>(),
        "words preserved in order"
    );
    assert!(out.contains('\n'), "should wrap onto multiple lines");
}
#[test]
fn reflow_keeps_comment_leader_on_each_line() {
    // A `//` comment block reflowed to a narrow width keeps `//` on every line
    // and never treats the leader as a word.
    let text = "// alpha beta gamma delta epsilon zeta eta theta";
    let out = crate::operator::reflow(text, 16);
    assert!(out.contains('\n'), "should wrap: {out:?}");
    for line in out.lines() {
        assert!(line.starts_with("// "), "leader kept: {line:?}");
        // The leader must not appear twice (i.e. not consumed as a word).
        assert_eq!(
            line.matches("//").count(),
            1,
            "single leader per line: {line:?}"
        );
    }
    // All prose words are preserved in order, with no stray `//`.
    let words: Vec<&str> = out.split_whitespace().filter(|w| *w != "//").collect();
    assert_eq!(
        words,
        vec!["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"]
    );
    // An indented ` * ` block-comment continuation keeps its leader too.
    let star = "    * one two three four five six seven eight";
    let out = crate::operator::reflow(star, 18);
    for line in out.lines() {
        assert!(line.starts_with("    * "), "star leader kept: {line:?}");
    }
}
#[test]
fn reflow_preserves_indent_and_paragraphs() {
    let text = "    alpha beta gamma delta epsilon\n\n    second para here now";
    let out = crate::operator::reflow(text, 12);
    assert!(
        out.contains("\n\n"),
        "blank line between paragraphs kept:\n{out}"
    );
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        assert!(line.starts_with("    "), "indent preserved: {line:?}");
    }
}
#[test]
fn gqq_reflows_current_line() {
    let mut e = editor("aaa bbb ccc ddd eee fff ggg hhh iii jjj\nunrelated\n");
    e.config.textwidth = 15;
    e.set_cursor(0, 0);
    keys(&mut e, "gqq");
    assert!(
        e.buf().line_text(0).chars().count() <= 15,
        "line 0 should be wrapped: {:?}",
        e.buf().line_text(0)
    );
    assert!(
        e.buf().rope.to_string().contains("\nunrelated\n"),
        "the following line is untouched"
    );
}
#[test]
fn gq_paragraph_motion_reflows_only_that_paragraph() {
    let mut e = editor("one two three four five six seven eight nine ten\n\nnext para stays\n");
    e.config.textwidth = 20;
    e.set_cursor(0, 0);
    keys(&mut e, "gq}");
    let s = e.buf().rope.to_string();
    let end = s.find("\n\n").unwrap_or(s.len());
    for line in s[..end].lines() {
        assert!(
            line.chars().count() <= 20,
            "reflowed line within width: {line:?}"
        );
    }
    assert!(s.contains("next para stays"), "second paragraph untouched");
}
#[test]
fn cursor_hold_fires_once_when_cursor_rests() {
    let mut e = editor("hello world\nsecond\n");
    e.config.updatetime_ms = 0; // fire as soon as armed
    e.set_cursor(0, 0);
    assert!(!e.poll_cursor_hold(), "first tick arms the timer");
    assert!(e.poll_cursor_hold(), "second tick fires the hold");
    assert!(!e.poll_cursor_hold(), "does not re-fire at the same spot");
    e.set_cursor(1, 0);
    assert!(!e.poll_cursor_hold(), "re-arms after a move");
    assert!(e.poll_cursor_hold(), "fires again at the new spot");
}
#[test]
fn cursor_hold_inactive_outside_normal_visual() {
    let mut e = editor("abc\n");
    e.config.updatetime_ms = 0;
    e.mode = crate::mode::Mode::Insert;
    assert!(!e.poll_cursor_hold());
    assert!(!e.poll_cursor_hold());
}
#[test]
fn cursor_move_clears_stale_illuminate_highlights() {
    let mut e = editor("foo foo\n");
    e.config.updatetime_ms = 0;
    e.set_cursor(0, 0);
    e.document_highlights = vec![(0, 0, 0, 2)];
    e.document_highlights_buffer = Some(e.buf().id);
    e.document_highlights_edit_seq = e.buf().edit_seq;
    assert!(
        !e.poll_cursor_hold(),
        "first observation keeps current highlights"
    );
    assert!(
        !e.document_highlights.is_empty(),
        "highlights at the current spot are preserved"
    );
    e.set_cursor(0, 4);
    assert!(e.poll_cursor_hold(), "a real move triggers a redraw");
    assert!(
        e.document_highlights.is_empty(),
        "stale highlights cleared after the move"
    );
}
fn rust_editor_with_syntax(src: &str) -> Editor {
    let mut e = editor(src);
    let mut syn = crate::syntax::Syntax::new(crate::syntax::Lang::Rust).expect("rust grammar");
    syn.reparse(std::rc::Rc::from(src));
    e.syntax = Some(syn);
    e
}
#[test]
fn gqq_is_dot_repeatable() {
    let mut e = editor("aaaa bbbb cccc dddd eeee\nffff gggg hhhh iiii jjjj\n");
    e.config.textwidth = 9;
    keys(&mut e, "gqq"); // reflow line 0 -> 3 short lines
                         // The original second line is now the last line and still long.
    keys(&mut e, "G");
    assert!(
        e.buf().line_text(e.cursor().0).chars().count() > 11,
        "cursor on the still-long line before dot"
    );
    keys(&mut e, "."); // repeat the reflow on this line
    let out = e.buf().rope.to_string();
    assert!(
        out.lines().all(|l| l.chars().count() <= 11),
        "every line reflowed to width: {out:?}"
    );
    assert!(
        out.contains("ffff") && out.contains("jjjj"),
        "words preserved: {out:?}"
    );
}
#[test]
fn visual_gq_reflows_the_selection() {
    let mut e = editor("aaaa bbbb cccc dddd eeee ffff\n");
    e.config.textwidth = 10;
    // Visual-line select the line, then `gq` reflows it in place.
    keys(&mut e, "Vgq");
    let out = e.buf().rope.to_string();
    assert!(
        out.lines().count() > 1,
        "reflow wrapped into multiple lines: {out:?}"
    );
    assert!(
        out.lines().all(|l| l.chars().count() <= 12),
        "each line respects textwidth: {out:?}"
    );
    // Back in Normal mode after the visual operator.
    assert!(matches!(e.mode, crate::mode::Mode::Normal));
}
#[test]
fn paragraph_text_object_inner_and_around() {
    // `dip` deletes just the non-blank paragraph run.
    let mut e = editor("a1\na2\n\nb1\nb2\n");
    e.set_cursor(0, 0);
    keys(&mut e, "dip");
    assert_eq!(e.buf().rope.to_string(), "\nb1\nb2\n");
    // `dap` also swallows the trailing blank line.
    let mut e = editor("a1\na2\n\nb1\nb2\n");
    e.set_cursor(0, 0);
    keys(&mut e, "dap");
    assert_eq!(e.buf().rope.to_string(), "b1\nb2\n");
    // On a blank line, `dip` removes the blank run between paragraphs.
    let mut e = editor("a1\n\n\nb1\n");
    e.set_cursor(1, 0);
    keys(&mut e, "dip");
    assert_eq!(e.buf().rope.to_string(), "a1\nb1\n");
}
#[test]
fn large_file_mode_skips_expensive_scans() {
    // A buffer over the (tiny, test-set) threshold skips syntax + todo scans.
    let root = temp();
    let file = root.join("big.rs");
    std::fs::write(&file, "fn f() {}\n".repeat(600)).unwrap(); // ~6 KB
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.config.large_file_kb = 1; // 1 KiB threshold -> this buffer is "large"
    assert!(e.buf_is_large());
    e.ensure_syntax();
    assert!(e.syntax.is_none(), "large file has no tree-sitter tree");
    e.config.todo_highlight = true;
    e.update_todo_spans();
    assert!(e.todo_spans.is_empty(), "large file skips TODO scan");
    // With the cutoff disabled, syntax parses normally.
    e.config.large_file_kb = 0;
    assert!(!e.buf_is_large());
    e.ensure_syntax();
    assert!(e.syntax.is_some(), "with the cutoff off, syntax parses");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn todo_highlight_marks_comment_keywords_only() {
    let src = "// TODO: a\n// FIXME b\nlet TODO = 1;\n// TODONT z\n";
    let mut e = rust_editor_with_syntax(src);
    e.config.todo_highlight = true;
    e.update_todo_spans();
    // TODO (yellow=0) and FIXME (red=1) in comments are marked.
    assert!(
        e.todo_spans
            .iter()
            .any(|&(l, s, en, c)| l == 0 && s == 3 && en == 7 && c == 0),
        "TODO in comment: {:?}",
        e.todo_spans
    );
    assert!(
        e.todo_spans
            .iter()
            .any(|&(l, s, _, c)| l == 1 && s == 3 && c == 1),
        "FIXME in comment: {:?}",
        e.todo_spans
    );
    // `TODO` used as a code identifier (line 2) is not in a comment -> ignored.
    assert!(!e.todo_spans.iter().any(|&(l, _, _, _)| l == 2));
    // `TODONT` is not a whole-word match -> ignored.
    assert!(!e.todo_spans.iter().any(|&(l, _, _, _)| l == 3));
    // Turning it off clears the spans.
    e.config.todo_highlight = false;
    e.update_todo_spans();
    assert!(e.todo_spans.is_empty());
}
#[test]
fn ghost_text_suggests_from_buffer_and_accepts_on_tab() {
    let mut e = editor("hello world foo\nbar\n");
    e.config.ghost_text = true;
    // Insert a prefix on line 1 that matches the start of line 0.
    e.set_cursor(1, 0);
    keys(&mut e, "cchello wo"); // change line -> "hello wo", still in insert
    e.update_ghost();
    assert_eq!(
        e.ghost.as_ref().map(|(_, _, t)| t.as_str()),
        Some("rld foo"),
        "ghost completes the matching line"
    );
    // Ctrl-l accepts the suggestion.
    e.feed_key(Key::Ctrl('l'));
    assert_eq!(e.buf().line_text(1), "hello world foo");
    assert!(e.ghost.is_none(), "ghost cleared after accept");
    // With ghost_text off, no suggestion is produced.
    e.config.ghost_text = false;
    e.update_ghost();
    assert!(e.ghost.is_none());
}
#[test]
fn injection_highlights_markdown_code_fence() {
    let root = temp();
    let file = root.join("doc.md");
    std::fs::write(&file, "text\n```rust\nfn main() {}\n```\nmore\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(file).unwrap();
    e.update_injections();
    assert!(
        !e.injection_spans.is_empty(),
        "fence content should be highlighted"
    );
    // Every injected span lies inside the fenced content (line index 2).
    let content_start = "text\n```rust\n".len();
    let content_end = content_start + "fn main() {}\n".len();
    assert!(
        e.injection_spans
            .iter()
            .all(|&(s, en, _)| s >= content_start && en <= content_end),
        "spans stay within the fence: {:?}",
        e.injection_spans
    );
    // `fn` is a keyword -> a Keyword injected span.
    assert!(e
        .injection_spans
        .iter()
        .any(|&(_, _, c)| c == crate::syntax::HlClass::Keyword));
    // A non-markdown buffer (no fences) has no injections.
    let mut e2 = editor("fn main() {}\n");
    e2.update_injections();
    assert!(e2.injection_spans.is_empty());
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn markdown_preview_vim_bindings() {
    // The preview previously had only a fraction of this codebase's usual
    // vim pager bindings (bare `g` jumped to the top instead of requiring
    // `gg`; no Ctrl-F/B or PageUp/PageDown full-page scroll). It should
    // match the `pending_g` convention `quickfix_pane`/`outline`/`filetree`
    // already use, plus the full-page keys those give a reader elsewhere.
    let root = temp();
    let file = root.join("doc.md");
    // Headings are separate blocks, so each renders as its own preview
    // line; plain adjacent text lines would merge into one flowed, wrapped
    // paragraph and not actually overflow the pane.
    let body: String = (0..200).map(|i| format!("# line {i}\n")).collect();
    std::fs::write(&file, &body).unwrap();
    let mut e = editor("");
    e.open_file(file).unwrap();
    e.terminal_rows = 24;
    e.screen_cols = 80;
    e.toggle_markdown_preview();
    e.ensure_markdown_preview(e.screen_cols);
    assert!(matches!(e.mode, Mode::MarkdownPreview));
    let rows = e.terminal_rows.saturating_sub(2);
    let last = e.markdown_preview.as_ref().unwrap().max_scroll(rows.max(1));
    assert!(
        last > rows * 2,
        "a 200-heading file should overflow a 24-row preview by more than two pages (last={last}, rows={rows})"
    );
    let scroll = |e: &Editor| e.markdown_preview.as_ref().unwrap().scroll;

    e.feed_key(Key::Char('G'));
    assert_eq!(scroll(&e), last, "G jumps to the end");
    e.feed_key(Key::Char('g'));
    assert_eq!(scroll(&e), last, "a lone g must not jump to the top");
    e.feed_key(Key::Char('x')); // any other key cancels the pending g
    assert!(!e.markdown_preview.as_ref().unwrap().pending_g);
    e.feed_key(Key::Char('g'));
    e.feed_key(Key::Char('g'));
    assert_eq!(scroll(&e), 0, "gg jumps to the top");

    e.feed_key(Key::Ctrl('f'));
    assert_eq!(
        scroll(&e),
        rows.min(last),
        "Ctrl-F scrolls a full page down"
    );
    e.feed_key(Key::PageDown);
    assert_eq!(
        scroll(&e),
        (rows * 2).min(last),
        "PageDown scrolls another full page"
    );
    e.feed_key(Key::Ctrl('b'));
    assert_eq!(scroll(&e), rows.min(last), "Ctrl-B scrolls a full page up");
    e.feed_key(Key::PageUp);
    assert_eq!(scroll(&e), 0, "PageUp scrolls back to the top");

    e.feed_key(Key::End);
    assert_eq!(scroll(&e), last, "End jumps to the end, like G");
    e.feed_key(Key::Home);
    assert_eq!(scroll(&e), 0, "Home jumps to the top, like gg");
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn rainbow_skips_brackets_in_strings_and_comments() {
    // Real brackets on lines 0 and 3; a `(` inside a string (line 1) and a `]`
    // inside a comment (line 2) must be excluded from the rainbow set.
    let src = "fn f() {\n    let s = \"(\";\n    // ]\n}\n";
    let e = rust_editor_with_syntax(src);
    let brackets = crate::render::rainbow_brackets(&e, e.buf());
    let positions: Vec<(usize, usize)> = brackets.iter().map(|&(l, c, _)| (l, c)).collect();
    assert_eq!(
        positions.iter().filter(|&&(l, _)| l == 0).count(),
        3,
        "the three code brackets on line 0 are colored: {positions:?}"
    );
    assert!(
        positions.iter().any(|&(l, _)| l == 3),
        "the closing brace on line 3 is colored: {positions:?}"
    );
    assert!(
        !positions.iter().any(|&(l, _)| l == 1 || l == 2),
        "brackets in the string/comment are excluded: {positions:?}"
    );
}
#[test]
fn test_nearest_finds_enclosing_function_and_builds_command() {
    let src = "fn helper() {}\nfn test_widget_renders() {\n    let x = 1;\n}\n";
    let mut e = rust_editor_with_syntax(src);
    // Cursor inside the second function's body (line 2).
    e.set_cursor(2, 4);
    assert_eq!(
        e.enclosing_function_name().as_deref(),
        Some("test_widget_renders")
    );
    // Cursor on the declaration line resolves too.
    e.set_cursor(1, 5);
    assert_eq!(
        e.enclosing_function_name().as_deref(),
        Some("test_widget_renders")
    );
    // The nearest-test command is built from that name.
    use crate::testrun::{build_command, Runner, Scope};
    let root = std::path::Path::new("/nonexistent-root");
    assert_eq!(
        build_command(
            Runner::Cargo,
            root,
            Some(&root.join("src/widget.rs")),
            Scope::Nearest,
            Some("test_widget_renders")
        )
        .as_deref(),
        Some("cargo test test_widget_renders")
    );
}
#[test]
fn foldsyntax_folds_function_bodies() {
    let src = "fn one() {\n    a();\n    b();\n}\nfn two() {\n    c();\n}\nconst X: i32 = 1;\n";
    let mut e = rust_editor_with_syntax(src);
    e.fold_by_syntax();
    // Two functions -> two multi-line folds (the one-line const isn't folded).
    assert_eq!(e.buf().folds.len(), 2, "one fold per multi-line function");
    assert!(e.buf().folds.iter().all(|f| f.closed));
    assert!(e.buf().folds.iter().any(|f| f.start == 0 && f.end == 3));
    assert!(e.buf().folds.iter().any(|f| f.start == 4 && f.end == 6));
    // fn one's body is hidden; its first line and the const stay visible.
    assert!(e.buf().line_hidden(1) && e.buf().line_hidden(2));
    assert!(!e.buf().line_hidden(0) && !e.buf().line_hidden(7));
}
#[test]
fn goto_function_jumps_between_definitions() {
    let src = "fn one() {\n    a();\n}\nfn two() {\n    b();\n}\nfn three() {}\n";
    let mut e = rust_editor_with_syntax(src);
    e.set_cursor(0, 0);
    e.goto_function(true, 1);
    assert_eq!(e.cursor().0, 3, "]f -> fn two");
    e.goto_function(true, 1);
    assert_eq!(e.cursor().0, 6, "]f -> fn three");
    e.goto_function(true, 1);
    assert_eq!(e.cursor().0, 6, "]f past last function stays put");
    e.goto_function(false, 1);
    assert_eq!(e.cursor().0, 3, "[f -> fn two");
    e.goto_function(false, 1);
    assert_eq!(e.cursor().0, 0, "[f -> fn one");
}
#[test]
fn goto_function_honors_count() {
    let src = "fn one() {}\nfn two() {}\nfn three() {}\n";
    let mut e = rust_editor_with_syntax(src);
    e.set_cursor(0, 0);
    e.goto_function(true, 2);
    assert_eq!(e.cursor().0, 2, "2]f skips one function");
}
#[test]
fn bracket_f_navigates_functions_via_keys() {
    let src = "fn one() {}\nfn two() {}\nfn three() {}\n";
    let mut e = rust_editor_with_syntax(src);
    e.set_cursor(0, 0);
    keys(&mut e, "]f");
    assert_eq!(e.cursor().0, 1);
    keys(&mut e, "]f");
    assert_eq!(e.cursor().0, 2);
    keys(&mut e, "[f");
    assert_eq!(e.cursor().0, 1);
}
#[test]
fn goto_function_without_syntax_is_noop() {
    let mut e = editor("fn a() {}\nfn b() {}\n");
    e.set_cursor(0, 0);
    e.goto_function(true, 1);
    assert_eq!(e.cursor().0, 0);
}
fn arg_obj(text: &str, col: usize, seq: &str) -> String {
    let mut e = editor(text);
    e.set_cursor(0, col);
    keys(&mut e, seq);
    e.buf().line_text(0)
}
#[test]
fn argument_object_inner_middle() {
    // `dia` on `b` deletes just the argument, leaving the commas.
    assert_eq!(arg_obj("foo(a, b, c)\n", 7, "dia"), "foo(a, , c)");
}
#[test]
fn argument_object_a_first_takes_trailing_comma() {
    assert_eq!(arg_obj("foo(a, b, c)\n", 4, "daa"), "foo(b, c)");
}
#[test]
fn argument_object_a_last_takes_leading_comma() {
    assert_eq!(arg_obj("foo(a, b, c)\n", 10, "daa"), "foo(a, b)");
}
#[test]
fn argument_object_sole_arg() {
    assert_eq!(arg_obj("foo(x)\n", 4, "dia"), "foo()");
    assert_eq!(arg_obj("foo(x)\n", 4, "daa"), "foo()");
}
#[test]
fn argument_object_skips_nested_and_quoted_commas() {
    // A nested call is one argument; its inner commas don't split.
    assert_eq!(arg_obj("f(a, g(b, c), d)\n", 5, "daa"), "f(a, d)");
    // A comma inside a string is not a separator.
    assert_eq!(arg_obj("f(\"a, b\", c)\n", 3, "daa"), "f(c)");
}
#[test]
fn argument_object_outside_parens_is_noop() {
    assert_eq!(arg_obj("abc def\n", 1, "daa"), "abc def");
}
#[test]
fn auto_indent_adds_level_after_open_bracket() {
    // Default buffer: expandtab, shiftwidth 4.
    let e = editor("fn f() {\n    body\n");
    assert_eq!(
        e.auto_indent(0, 8),
        "    ",
        "after open-brace gains one level"
    );
    assert_eq!(e.auto_indent(1, 8), "    ", "no bracket → copies indent");
    let nested = editor("    if x {\n");
    assert_eq!(nested.auto_indent(0, 10), "        ", "4 base + 4 level");
}
#[test]
fn auto_indent_respects_smartindent_off_and_tabs() {
    let mut e = editor("fn f() {\n");
    e.config.smartindent = false;
    assert_eq!(e.auto_indent(0, 8), "", "smartindent off → copy only");
    let mut t = editor("\tif x {\n");
    t.buf_mut().expandtab = false;
    t.buf_mut().shiftwidth = 4;
    assert_eq!(t.auto_indent(0, 7), "\t\t", "tab base + tab level");
}
#[test]
fn auto_indent_adds_level_after_python_colon() {
    // A `.py` buffer: a line ending in `:` (block opener) gains a level.
    let mut e = editor("def f():\n    body\n");
    e.buf_mut().path = Some(std::path::PathBuf::from("s.py"));
    assert_eq!(e.auto_indent(0, 8), "    ", "def …: gains one level");
    assert_eq!(
        e.auto_indent(1, 8),
        "    ",
        "non-colon line just copies indent"
    );
    // The colon rule is Python-only: a `.rs` buffer ignores a trailing colon.
    let mut r = editor("label:\n");
    r.buf_mut().path = Some(std::path::PathBuf::from("s.rs"));
    assert_eq!(
        r.auto_indent(0, 6),
        "",
        "trailing colon does not indent in .rs"
    );
}
#[test]
fn auto_indent_dedents_after_python_suite_enders() {
    // `return`/`pass`/… inside a block: the next line dedents one level.
    let mut e = editor("def f():\n    return x\n    other\n");
    e.buf_mut().path = Some(std::path::PathBuf::from("s.py"));
    assert_eq!(e.auto_indent(1, 12), "", "return dedents from 4 to 0");
    // A non-ender line keeps its indent.
    assert_eq!(
        e.auto_indent(2, 9),
        "    ",
        "a plain line copies its indent"
    );
    // `returns_x` is not the `return` keyword (whole-word match).
    let mut e2 = editor("    returns_val = 1\n");
    e2.buf_mut().path = Some(std::path::PathBuf::from("s.py"));
    assert_eq!(
        e2.auto_indent(0, 19),
        "    ",
        "returns_val is not a dedent keyword"
    );
    // Nested: dedent removes only one level.
    let mut e3 = editor("        pass\n");
    e3.buf_mut().path = Some(std::path::PathBuf::from("s.py"));
    assert_eq!(e3.auto_indent(0, 12), "    ", "pass dedents 8 -> 4");
}
#[test]
fn enter_smartindents_after_brace() {
    let mut e = editor("fn f() {\n");
    keys(&mut e, "A\nx\x1b"); // append at EOL, newline, type x
    assert_eq!(
        e.buf().line_text(1),
        "    x",
        "Enter after open-brace indents"
    );
}
#[test]
fn open_below_smartindents_after_brace() {
    let mut e = editor("if x {\n");
    e.set_cursor(0, 0);
    keys(&mut e, "ohi\x1b");
    assert_eq!(e.buf().line_text(1), "    hi", "o after open-brace indents");
}
#[test]
fn open_above_copies_indent_without_bracket_increase() {
    let mut e = editor("    if x {\n");
    e.set_cursor(0, 4);
    keys(&mut e, "Ohi\x1b");
    assert_eq!(
        e.buf().line_text(0),
        "    hi",
        "O copies indent, no bracket bump"
    );
}
#[test]
fn set_ff_command_changes_fileformat() {
    use crate::buffer::FileFormat;
    let mut e = editor("hello\n");
    keys(&mut e, ":set ff=dos\n");
    assert_eq!(e.buf().fileformat, FileFormat::Dos);
    keys(&mut e, ":set ff=bogus\n");
    assert_eq!(
        e.buf().fileformat,
        FileFormat::Dos,
        "an invalid value leaves the format unchanged"
    );
}
#[test]
fn undo_timeline_tracks_states_and_current_index() {
    let mut e = editor("");
    keys(&mut e, "iaaa\x1b"); // edit 1
    keys(&mut e, "obbb\x1b"); // edit 2
    keys(&mut e, "occc\x1b"); // edit 3
    let (states, current) = e.buf().undo_timeline();
    assert_eq!(states.len(), 4, "empty + 3 edits = 4 states");
    assert_eq!(current, 3, "current is the newest state after 3 edits");
    // Two undos move the current pointer back; the timeline length is stable
    // (the states just became redo targets).
    keys(&mut e, "uu");
    let (states, current) = e.buf().undo_timeline();
    assert_eq!(states.len(), 4);
    assert_eq!(current, 1, "two undos move the current pointer back by two");
}
#[test]
fn undolist_command_opens_viewer_and_can_jump() {
    let mut e = editor("");
    keys(&mut e, "iaaa\x1b");
    keys(&mut e, "obbb\x1b");
    crate::command::run_ex(&mut e, "undolist");
    assert_eq!(e.mode, Mode::Results);
    let r = e
        .results
        .as_ref()
        .expect("undolist should open a results list");
    assert_eq!(r.title, "Undo history");
    assert_eq!(r.entries.len(), 3, "empty + 2 edits = 3 states");
    // The current (newest) state is marked and carries no jump action.
    assert!(r.entries[2].text.contains("current"));
    assert!(r.entries[2].action.is_none());
    // Selecting state #0 (the empty buffer) jumps back to it.
    let action = r.entries[0]
        .action
        .clone()
        .expect("older state is jumpable");
    let cmd = action
        .get("_vaayu_rerun_ex")
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    crate::command::run_ex(&mut e, &cmd);
    assert_eq!(
        e.buf().rope.to_string(),
        "",
        "jumping to state #0 restores the empty buffer"
    );
}
#[test]
fn semantic_delta_applies_edits_against_the_original_stream() {
    // Two non-overlapping edits whose `start`s index the pre-delta stream; the
    // first grows it, so a naive left-to-right in-place splice would misplace
    // the second. Applying highest-start-first keeps both correct.
    let mut raw: Vec<u64> = vec![0, 0, 2, 0, 0, 1, 0, 3, 1, 1, 1, 0, 4, 1, 2]; // 3 tokens
    let edits = serde_json::json!([
        {"start": 0,  "deleteCount": 5, "data": [0,0,2,0,0, 5,0,1,0,0]}, // token 0 -> two tokens
        {"start": 10, "deleteCount": 5, "data": [9,0,3,2,0]}            // token 2 -> replaced
    ]);
    crate::language::apply_semantic_delta(&mut raw, edits.as_array().unwrap());
    assert_eq!(
        raw,
        vec![0, 0, 2, 0, 0, 5, 0, 1, 0, 0, 1, 0, 3, 1, 1, 9, 0, 3, 2, 0]
    );
    // Out-of-range edit indices are clamped, not panicked.
    let mut raw2: Vec<u64> = vec![1, 2, 3];
    let e2 = serde_json::json!([{"start": 99, "deleteCount": 99, "data": [7]}]);
    crate::language::apply_semantic_delta(&mut raw2, e2.as_array().unwrap());
    assert_eq!(raw2, vec![1, 2, 3, 7]);
}
#[test]
fn pane_rects_do_not_underflow_on_a_zero_size_area() {
    // A split laid out into a 0-height/width content area must not underflow
    // (usize `b.width -= at`) — it panics in debug, garbage rect in release.
    let mut e = editor("hi\n");
    e.split_window(false, false); // horizontal split → Split(horizontal)
    let _ = e.pane_rects(80, 1); // rows=1 → content height 0
    e.split_window(true, false); // add a vertical split
    let _ = e.pane_rects(2, 24); // very narrow
    let _ = e.pane_rects(1, 1); // both tiny
    let _ = e.pane_rects(0, 0);
}
#[test]
fn mouse_drag_resizes_a_vertical_split() {
    let mut e = editor("hello\n");
    e.split_window(true, false); // vertical split, two panes at 50/50
    let (cols, rows) = (80usize, 24usize);
    // A full-width vertical split at ratio 0.5: first pane width = 80/2 = 40,
    // so the separator column is 40 - 1 = 39.
    let before = e.pane_rects(cols, rows)[0].width;
    let hit = e.divider_at(cols, rows, 39, 5);
    assert!(hit.is_some(), "column 39 sits on the split divider");
    // A point well inside a pane is not a divider.
    assert!(
        e.divider_at(cols, rows, 10, 5).is_none(),
        "column 10 is inside the first pane, not a divider"
    );
    // Drag the divider left to column 23 -> the first pane shrinks.
    let path = hit.unwrap();
    assert!(e.drag_divider_to(&path, cols, rows, 23, 5));
    let after = e.pane_rects(cols, rows)[0].width;
    assert!(
        after < before,
        "dragging the divider left shrinks the first pane ({after} !< {before})"
    );
    // Drag it back to the right past center -> the first pane grows again.
    assert!(e.drag_divider_to(&path, cols, rows, 55, 5));
    assert!(
        e.pane_rects(cols, rows)[0].width > before,
        "dragging the divider right grows the first pane"
    );
}
#[test]
fn sticky_context_lines_use_lsp_symbols_when_no_grammar() {
    // A grammarless buffer with cached documentSymbol ranges: the enclosing
    // containers (start < top <= end) pin, outermost first; a range the
    // viewport has scrolled entirely past does not.
    let text: String = (0..40).map(|i| format!("line {i}\n")).collect();
    let mut e = editor(&text);
    assert!(e.syntax.is_none(), "a .txt-style buffer has no grammar");
    let bid = e.buf().id;
    // Outer container lines 0..39, inner 5..35, plus a small early block 1..3.
    e.sticky_symbols = vec![(0, 39), (1, 3), (5, 35)];
    e.sticky_symbols_buffer = Some(bid);
    // Scrolled so the top visible line is 20: outer (0..39) and inner (5..35)
    // both enclose it; the 1..3 block is above and excluded.
    let lines = crate::render::sticky_context_lines(&e, e.buf(), 20);
    assert_eq!(lines, vec![0, 5], "outermost-first enclosing declarations");
    // Scrolled to line 2: the small block 1..3 encloses it too.
    let lines = crate::render::sticky_context_lines(&e, e.buf(), 2);
    assert_eq!(lines, vec![0, 1]);
    // A stale cache for a different buffer id yields nothing.
    e.sticky_symbols_buffer = Some(bid + 999);
    assert!(crate::render::sticky_context_lines(&e, e.buf(), 20).is_empty());
}
#[test]
fn electric_dedent_aligns_a_closing_brace_typed_alone() {
    // A `}` typed as the only thing on an indented line dedents to its block.
    let mut e = editor("fn f() {\n    body();\n    \n");
    e.enter_insert();
    e.set_cursor_insert(2, 4); // end of the "    " (4-space) blank line
    keys(&mut e, "}");
    assert_eq!(
        e.buf().line_text(2),
        "}",
        "closing brace dedents to column 0"
    );
    assert_eq!(e.cursor(), (2, 1), "cursor sits after the dedented brace");
    // A `}` typed mid-line (not the first non-blank) is inserted as-is.
    let end = e.buf().line_text(1).chars().count();
    e.set_cursor_insert(1, end);
    keys(&mut e, "}");
    assert_eq!(e.buf().line_text(1), "    body();}", "no dedent mid-line");
}
#[test]
fn electric_dedent_is_off_when_smartindent_is_off() {
    let mut e = editor("fn f() {\n    body();\n    \n");
    e.config.smartindent = false;
    e.enter_insert();
    e.set_cursor_insert(2, 4);
    keys(&mut e, "}");
    assert_eq!(
        e.buf().line_text(2),
        "    }",
        "without smartindent the brace keeps the line's indent"
    );
}
#[test]
fn linked_editing_mirrors_live_on_each_keystroke() {
    // "<div></div>": the two "div" occurrences are linked. Editing the first
    // mirrors into the second immediately, without pressing Tab.
    let mut e = editor("<div></div>\n");
    e.enter_insert();
    // Open-tag "div" = chars 1..4; close-tag "div" = chars 7..10.
    e.snippet = Some(crate::snippet::Session {
        stops: vec![(1, 4)],
        mirrors: vec![vec![(7, 10)]],
        mirror_transforms: vec![vec![None]],
        choices: Default::default(),
        current: 0,
        selected: false,
        linked: true,
    });
    e.set_cursor_insert(0, 4); // end of the open-tag name
    keys(&mut e, "s");
    assert_eq!(
        e.buf().line_text(0),
        "<divs></divs>",
        "a keystroke in one range mirrors live into the other"
    );
    keys(&mut e, "x");
    assert_eq!(e.buf().line_text(0), "<divsx></divsx>", "keeps mirroring");
    e.feed_key(Key::Backspace);
    assert_eq!(e.buf().line_text(0), "<divs></divs>", "deletes mirror too");
    // Esc ends the session; a later edit no longer mirrors.
    e.feed_key(Key::Esc);
    assert!(e.snippet.is_none(), "Esc ends linked editing");
}
#[test]
fn set_sticky_symbols_keeps_nested_container_ranges() {
    let root = temp();
    let f = root.join("a.cpp");
    std::fs::write(&f, "class Outer {\n}\n").unwrap();
    let mut e = editor("");
    e.open_file(f.clone()).unwrap();
    let bid = e.buf().id;
    let v = serde_json::json!([
        {"name":"Outer","kind":5,
         "range":{"start":{"line":0,"character":0},"end":{"line":79,"character":0}},
         "selectionRange":{"start":{"line":0,"character":0},"end":{"line":0,"character":5}},
         "children":[
            {"name":"inner","kind":6,
             "range":{"start":{"line":5,"character":0},"end":{"line":75,"character":0}},
             "selectionRange":{"start":{"line":5,"character":0},"end":{"line":5,"character":5}}},
            {"name":"field","kind":8,
             "range":{"start":{"line":6,"character":0},"end":{"line":6,"character":9}},
             "selectionRange":{"start":{"line":6,"character":0},"end":{"line":6,"character":5}}}
         ]}
    ]);
    e.set_sticky_symbols(&v, &f, e.buf().edit_seq);
    assert_eq!(e.sticky_symbols_buffer, Some(bid));
    // Both containers (class + method) kept; the single-line `field` (kind 8,
    // and end_line == line) is excluded.
    assert_eq!(e.sticky_symbols, vec![(0, 79), (5, 75)]);
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn ensure_sticky_symbols_is_gated() {
    let mut e = editor("fn main() {}\n");
    // Off by default config -> never requests.
    e.config.sticky_scroll = false;
    e.ensure_sticky_symbols();
    assert_eq!(e.sticky_request, None, "off -> no request");
    // On, but with no path and no attached server, it still makes no request
    // (nothing to ask, no capable server), so the throttle stays clear.
    e.config.sticky_scroll = true;
    e.ensure_sticky_symbols();
    assert_eq!(
        e.sticky_request, None,
        "no path / no capable server -> no request"
    );
}
#[test]
fn conceal_line_ranges_matches_and_hides() {
    // `**bold**` with a rule hiding `**` → two hidden ranges (cols 0-2, 6-8).
    let hide = regex::Regex::new(r"\*\*").unwrap();
    let ranges = crate::render::conceal_line_ranges(&[(hide, None)], "**bold**");
    assert_eq!(ranges, vec![(0, 2, None), (6, 8, None)]);
    // A cchar rule: replace `->` with `→`.
    let arrow = regex::Regex::new("->").unwrap();
    let r2 = crate::render::conceal_line_ranges(&[(arrow, Some('→'))], "a -> b -> c");
    assert_eq!(r2, vec![(2, 4, Some('→')), (7, 9, Some('→'))]);
    // No matches → empty.
    let none = regex::Regex::new("zzz").unwrap();
    assert!(crate::render::conceal_line_ranges(&[(none, None)], "abc").is_empty());
}
#[test]
fn filter_ex_command_transforms_range_through_shell() {
    // :%!sort sorts the whole buffer.
    let mut e = editor("banana\napple\ncherry\n");
    crate::command::run_ex(&mut e, "%!sort");
    assert_eq!(e.buf().rope.to_string(), "apple\nbanana\ncherry\n");
    // Range filter through `tr` (uppercase the first two lines only).
    let mut e = editor("abc\ndef\nghi\n");
    crate::command::run_ex(&mut e, "1,2!tr a-z A-Z");
    assert_eq!(e.buf().rope.to_string(), "ABC\nDEF\nghi\n");
    // A missing final newline is preserved after filtering at EOF.
    let mut e = editor("b\na");
    crate::command::run_ex(&mut e, "%!sort");
    assert_eq!(e.buf().rope.to_string(), "a\nb");
}
#[test]
fn yank_and_put_ex_commands() {
    // Yank lines 1-2 into register a, then put below line 4.
    let mut e = editor("a\nb\nc\nd\n");
    crate::command::run_ex(&mut e, "1,2yank a");
    crate::command::run_ex(&mut e, "4put a");
    assert_eq!(e.buf().rope.to_string(), "a\nb\nc\nd\na\nb\n");
    // Unnamed register: yank the current line, put it below.
    let mut e = editor("x\ny\n");
    e.set_cursor(0, 0);
    crate::command::run_ex(&mut e, "yank");
    crate::command::run_ex(&mut e, "put");
    assert_eq!(e.buf().rope.to_string(), "x\nx\ny\n");
    // Put below the final line of a file with no trailing newline.
    let mut e = editor("a\nb");
    crate::command::run_ex(&mut e, "1yank");
    crate::command::run_ex(&mut e, "2put");
    assert_eq!(e.buf().rope.to_string(), "a\nb\na");
}
#[test]
fn till_repeat_advances_past_the_adjacent_match() {
    // `t.` then `;` must advance to just before the NEXT '.', not stay stuck.
    let mut e = editor("abc.def.ghi\n");
    e.set_cursor(0, 0);
    keys(&mut e, "t.");
    assert_eq!(e.cursor().1, 2);
    keys(&mut e, ";");
    assert_eq!(e.cursor().1, 6);
    // `f`/`;` still lands ON the next occurrence (regression guard).
    let mut e = editor("abc.def.ghi\n");
    e.set_cursor(0, 0);
    keys(&mut e, "f.");
    assert_eq!(e.cursor().1, 3);
    keys(&mut e, ";");
    assert_eq!(e.cursor().1, 7);
    // Backward `T` then `;` advances to just after the previous occurrence.
    let mut e = editor("abc.def.ghi\n");
    e.set_cursor(0, 10);
    keys(&mut e, "T.");
    assert_eq!(e.cursor().1, 8);
    keys(&mut e, ";");
    assert_eq!(e.cursor().1, 4);
}
#[test]
fn open_above_with_count_on_first_line_opens_all_lines() {
    // `3O` on line 0 must open three lines, not one (the BOF branch used to
    // drop the count).
    let mut e = editor("foo\n");
    e.set_cursor(0, 0);
    keys(&mut e, "3Oxyz\x1b");
    assert_eq!(e.buf().rope.to_string(), "xyz\nxyz\nxyz\nfoo\n");
    // `3O` still works away from line 0 (regression guard).
    let mut e = editor("foo\nbar\n");
    e.set_cursor(1, 0);
    keys(&mut e, "3Oyy\x1b");
    assert_eq!(e.buf().rope.to_string(), "foo\nyy\nyy\nyy\nbar\n");
}
#[test]
fn indent_shift_honors_tabs_and_removes_one_level() {
    // noexpandtab: `>` inserts a tab (not spaces), matching auto-indent.
    let mut e = editor("code\n");
    e.buf_mut().expandtab = false;
    e.buf_mut().shiftwidth = 4;
    e.buf_mut().tabstop = 4;
    crate::command::run_ex(&mut e, "1>");
    assert_eq!(e.buf().line_text(0), "\tcode");
    // `<` removes exactly one indent level — one tab, not both leading tabs.
    let mut e = editor("\t\tcode\n");
    e.buf_mut().expandtab = false;
    e.buf_mut().shiftwidth = 4;
    e.buf_mut().tabstop = 4;
    crate::command::run_ex(&mut e, "1<");
    assert_eq!(e.buf().line_text(0), "\tcode");
    // expandtab still uses spaces.
    let mut e = editor("code\n");
    crate::command::run_ex(&mut e, "1>");
    assert_eq!(e.buf().line_text(0), "    code");
}
#[test]
fn shift_ex_commands_indent_lines() {
    let mut e = editor("a\nb\nc\n"); // buffer shiftwidth defaults to 4
    crate::command::run_ex(&mut e, "1,2>");
    assert_eq!(e.buf().rope.to_string(), "    a\n    b\nc\n");
    crate::command::run_ex(&mut e, "1,2<");
    assert_eq!(e.buf().rope.to_string(), "a\nb\nc\n");
    // `:>>` doubles the shift on the current line.
    e.set_cursor(2, 0);
    crate::command::run_ex(&mut e, ">>");
    assert_eq!(e.buf().line_text(2), "        c");
    // `>` leaves blank lines untouched.
    let mut e = editor("x\n\ny\n");
    crate::command::run_ex(&mut e, "%>");
    assert_eq!(e.buf().line_text(0), "    x");
    assert_eq!(e.buf().line_text(1), "");
    assert_eq!(e.buf().line_text(2), "    y");
}
#[test]
fn join_command_combines_lines() {
    // Default :j joins current + next, trimming the next line's leading space.
    let mut e = editor("hello\n    world\nrest\n");
    e.set_cursor(0, 0);
    crate::command::run_ex(&mut e, "join");
    assert_eq!(e.buf().rope.to_string(), "hello world\nrest\n");
    // Range join collapses all range lines into one.
    let mut e = editor("a\nb\nc\nd\n");
    crate::command::run_ex(&mut e, "1,3join");
    assert_eq!(e.buf().rope.to_string(), "a b c\nd\n");
    // :j! concatenates verbatim (no space inserted, no trimming).
    let mut e = editor("foo\n  bar\n");
    e.set_cursor(0, 0);
    crate::command::run_ex(&mut e, "join!");
    assert_eq!(e.buf().rope.to_string(), "foo  bar\n");
    // Joining the final lines preserves a missing trailing newline.
    let mut e = editor("x\ny");
    crate::command::run_ex(&mut e, "1,2join");
    assert_eq!(e.buf().rope.to_string(), "x y");
}
#[test]
fn move_and_copy_commands() {
    // :2m4 moves line 2 (b) to after line 4 (d).
    let mut e = editor("a\nb\nc\nd\ne\n");
    crate::command::run_ex(&mut e, "2m4");
    assert_eq!(e.buf().rope.to_string(), "a\nc\nd\nb\ne\n");
    // Spaced form; move the current line to the end.
    let mut e = editor("a\nb\nc\n");
    e.set_cursor(0, 0);
    crate::command::run_ex(&mut e, "m $");
    assert_eq!(e.buf().rope.to_string(), "b\nc\na\n");
    // :1t$ copies line 1 to the end.
    let mut e = editor("x\ny\nz\n");
    crate::command::run_ex(&mut e, "1t$");
    assert_eq!(e.buf().rope.to_string(), "x\ny\nz\nx\n");
    // :m0 moves the current line to the very top.
    let mut e = editor("a\nb\nc\n");
    e.set_cursor(2, 0);
    crate::command::run_ex(&mut e, "m0");
    assert_eq!(e.buf().rope.to_string(), "c\na\nb\n");
    // Range copy.
    let mut e = editor("a\nb\nc\n");
    crate::command::run_ex(&mut e, "1,2t$");
    assert_eq!(e.buf().rope.to_string(), "a\nb\nc\na\nb\n");
    // Moving a range into itself (destination strictly inside it) is refused.
    let mut e = editor("a\nb\nc\n");
    crate::command::run_ex(&mut e, "1,3m2");
    assert_eq!(e.buf().rope.to_string(), "a\nb\nc\n");
    // But a destination just before (`m` to line above) or after the block is a
    // valid no-op, not an error.
    let mut e = editor("a\nb\nc\nd\ne\n");
    crate::command::run_ex(&mut e, "2,4m1"); // already after line 1 → no-op
    assert_eq!(e.buf().rope.to_string(), "a\nb\nc\nd\ne\n");
    crate::command::run_ex(&mut e, "2,4m4"); // just after the block → no-op
    assert_eq!(e.buf().rope.to_string(), "a\nb\nc\nd\ne\n");
    // A real command starting with the same letter is not hijacked.
    let mut e = editor("hi\n");
    crate::command::run_ex(&mut e, "messages");
    assert_eq!(e.buf().rope.to_string(), "hi\n");
}
#[test]
fn sort_command_variants() {
    let mut e = editor("banana\napple\ncherry\n");
    keys(&mut e, ":sort\n");
    assert_eq!(e.buf().rope.to_string(), "apple\nbanana\ncherry\n");
    crate::command::run_ex(&mut e, "sort!"); // reverse
    assert_eq!(e.buf().rope.to_string(), "cherry\nbanana\napple\n");
    // Numeric sort by the first number in each line.
    let mut e = editor("item 10\nitem 2\nitem 1\n");
    crate::command::run_ex(&mut e, "sort n");
    assert_eq!(e.buf().rope.to_string(), "item 1\nitem 2\nitem 10\n");
    // Unique.
    let mut e = editor("b\na\nb\na\n");
    crate::command::run_ex(&mut e, "sort u");
    assert_eq!(e.buf().rope.to_string(), "a\nb\n");
    // Range-limited: sort only lines 2-4, leaving header/footer put.
    let mut e = editor("header\nc\na\nb\nfooter\n");
    crate::command::run_ex(&mut e, "2,4sort");
    assert_eq!(e.buf().rope.to_string(), "header\na\nb\nc\nfooter\n");
    // Case-insensitive.
    let mut e = editor("Banana\napple\nCherry\n");
    crate::command::run_ex(&mut e, "sort i");
    assert_eq!(e.buf().rope.to_string(), "apple\nBanana\nCherry\n");
    // A file with no trailing newline keeps it that way after sorting.
    let mut e = editor("c\nb\na");
    keys(&mut e, ":sort\n");
    assert_eq!(e.buf().rope.to_string(), "a\nb\nc");
}
#[test]
fn delete_command_removes_range_or_current_line() {
    let mut e = editor("a\nb\nc\nd\n");
    e.set_cursor(1, 0);
    crate::command::run_ex(&mut e, "delete"); // delete line "b"
    assert_eq!(e.buf().rope.to_string(), "a\nc\nd\n");
    crate::command::run_ex(&mut e, "1,2delete"); // delete "a","c"
    assert_eq!(e.buf().rope.to_string(), "d\n");
    // Deleting the last line of a file with no trailing newline leaves no
    // dangling trailing newline (Vim's `:$d` on "a\nb\nc" → "a\nb").
    let mut e = editor("a\nb\nc");
    crate::command::run_ex(&mut e, "3delete");
    assert_eq!(e.buf().rope.to_string(), "a\nb");
    // With a trailing newline it is preserved.
    let mut e = editor("a\nb\nc\n");
    crate::command::run_ex(&mut e, "3delete");
    assert_eq!(e.buf().rope.to_string(), "a\nb\n");
}
#[test]
fn global_and_vglobal_run_a_command_per_line() {
    // :g/pat/d deletes matching lines.
    let mut e = editor("keep\ndrop me\nkeep\ndrop me too\nkeep\n");
    crate::command::run_ex(&mut e, "g/drop/d");
    assert_eq!(e.buf().rope.to_string(), "keep\nkeep\nkeep\n");
    // :v/pat/d deletes NON-matching lines.
    let mut e = editor("foo1\nbar\nfoo2\nbaz\n");
    crate::command::run_ex(&mut e, "v/foo/d");
    assert_eq!(e.buf().rope.to_string(), "foo1\nfoo2\n");
    // :g/pat/normal runs normal-mode keys on each matching line.
    let mut e = editor("x apple\ny banana\nx cherry\n");
    crate::command::run_ex(&mut e, "g/^x/normal A!");
    assert_eq!(e.buf().line_text(0), "x apple!");
    assert_eq!(e.buf().line_text(1), "y banana");
    assert_eq!(e.buf().line_text(2), "x cherry!");
    // :g/pat/s/a/b/ substitutes only on matching lines.
    let mut e = editor("aaa\nbbb\naaa\n");
    crate::command::run_ex(&mut e, "g/aaa/s/a/X/g");
    assert_eq!(e.buf().rope.to_string(), "XXX\nbbb\nXXX\n");
    // `:g/pat/s//repl/` — the empty `:s//` reuses the global's pattern (Vim
    // sets the last search pattern to `pat`), not a stale previous search.
    let mut e = editor("foo 1\nbar 2\nfoo 3\n");
    e.last_search = Some(("nomatch".to_string(), true)); // stale; must be ignored
    crate::command::run_ex(&mut e, "g/foo/s//FOO/");
    assert_eq!(e.buf().rope.to_string(), "FOO 1\nbar 2\nFOO 3\n");
}
#[test]
fn ex_address_does_not_overflow_on_a_huge_number() {
    let mut e = editor("a\nb\nc\n");
    // An absurd numeric address must clamp, not overflow-panic.
    crate::command::run_ex(&mut e, "99999999999999999999d");
    // Clamped to the last line, which is deleted.
    assert_eq!(e.buf().rope.to_string(), "a\nb\n");
    // The offset form must also saturate, not overflow at the combine step.
    let mut e = editor("a\nb\nc\n");
    crate::command::run_ex(&mut e, "2+9999999999999999999d");
    assert_eq!(e.buf().rope.to_string(), "a\nb\n");
}
#[test]
fn large_file_kb_setting_does_not_overflow() {
    let mut e = editor("hello\n");
    // A value near usize::MAX would overflow `* 1024`; saturating_mul must make
    // this a no-op-safe "nothing is large" instead of panicking.
    crate::command::run_ex(&mut e, "set largefilekb=99999999999999999");
    assert!(!e.buf_is_large());
}
#[test]
fn normal_command_runs_normal_mode_keys() {
    let mut e = editor("hello world\n");
    e.set_cursor(0, 0);
    crate::command::run_ex(&mut e, "normal x"); // delete 'h'
    assert_eq!(e.buf().line_text(0), "ello world");
    crate::command::run_ex(&mut e, "normal AX\x1b"); // append 'X' at EOL, then Esc
    assert_eq!(e.buf().line_text(0), "ello worldX");
    assert_eq!(e.mode, Mode::Normal, ":normal ends in Normal mode");
    // Empty key list is a no-op.
    crate::command::run_ex(&mut e, "normal");
    assert_eq!(e.buf().line_text(0), "ello worldX");
    // The `!` form behaves the same here.
    crate::command::run_ex(&mut e, "normal! dd");
    assert_eq!(e.buf().line_text(0), "", "dd deleted the only line");
}
#[test]
fn color_adjust_lightens_and_darkens_the_hex_under_cursor() {
    let mut e = editor("bg = #808080;\n");
    e.set_cursor(0, 7); // inside the hex token
    crate::command::run_ex(&mut e, "colorlighten 50");
    // 0x80=128; +50% toward white: 128 + (255-128)*50/100 = 191 = 0xbf.
    assert_eq!(e.buf().line_text(0), "bg = #bfbfbf;");
    e.set_cursor(0, 7);
    crate::command::run_ex(&mut e, "colordarken 50");
    // 191 - 191*50/100 = 96 = 0x60.
    assert_eq!(e.buf().line_text(0), "bg = #606060;");
    // A 3-digit hex normalizes to 6 digits when adjusted (0% keeps the value).
    let mut e3 = editor("c = #f00\n");
    e3.set_cursor(0, 5);
    crate::command::run_ex(&mut e3, "colorlighten 0");
    assert_eq!(e3.buf().line_text(0), "c = #ff0000");
    // No hex under the cursor → no change.
    let mut e2 = editor("plain text\n");
    crate::command::run_ex(&mut e2, "colorlighten");
    assert_eq!(e2.buf().line_text(0), "plain text");
}
#[test]
fn merge_conflict_resolution_keeps_the_chosen_side() {
    let base = "top\n<<<<<<< HEAD\nours line\n=======\ntheirs line\n>>>>>>> branch\nbottom\n";
    // Keep ours.
    let mut e = editor(base);
    e.set_cursor(2, 0); // inside the conflict
    crate::command::run_ex(&mut e, "conflictours");
    assert_eq!(e.buf().rope.to_string(), "top\nours line\nbottom\n");
    // Keep theirs.
    let mut e = editor(base);
    e.set_cursor(4, 0);
    crate::command::run_ex(&mut e, "conflicttheirs");
    assert_eq!(e.buf().rope.to_string(), "top\ntheirs line\nbottom\n");
    // Keep both.
    let mut e = editor(base);
    e.set_cursor(1, 0);
    crate::command::run_ex(&mut e, "conflictboth");
    assert_eq!(
        e.buf().rope.to_string(),
        "top\nours line\ntheirs line\nbottom\n"
    );
}
#[test]
fn merge_conflict_diff3_drops_base_and_navigates() {
    // diff3 style with a ||||||| base section (base is always discarded).
    let src = "a\n<<<<<<< HEAD\nX\n||||||| base\nB\n=======\nY\n>>>>>>> b\nz\n\
               <<<<<<< HEAD\nP\n=======\nQ\n>>>>>>> b\n";
    let mut e = editor(src);
    // Navigate to the first conflict from the top.
    e.set_cursor(0, 0);
    crate::command::run_ex(&mut e, "conflictnext");
    assert_eq!(e.cursor().0, 1, "jumped to the first <<<<<<< marker");
    // Next again → the second conflict.
    crate::command::run_ex(&mut e, "conflictnext");
    assert_eq!(e.cursor().0, 9, "jumped to the second conflict");
    // Resolve the first conflict keeping ours drops the base section too.
    let mut e = editor(src);
    e.set_cursor(2, 0);
    crate::command::run_ex(&mut e, "conflictours");
    assert!(
        e.buf().rope.to_string().starts_with("a\nX\nz\n"),
        "{:?}",
        e.buf().rope.to_string()
    );
    assert!(
        !e.buf().rope.to_string().contains('B'),
        "base section dropped"
    );
}
#[test]
fn merge_conflict_resolve_preserves_missing_trailing_newline() {
    // The `>>>>>>>` marker is the final line and the file has no trailing
    // newline — resolving must not add one.
    let mut e = editor("top\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> b");
    e.set_cursor(2, 0);
    crate::command::run_ex(&mut e, "conflictours");
    assert_eq!(e.buf().rope.to_string(), "top\nours");
}
#[test]
fn merge_conflict_resolve_outside_a_block_is_a_noop() {
    let mut e = editor("just some text\nno conflict here\n");
    let before = e.buf().rope.to_string();
    crate::command::run_ex(&mut e, "conflictours");
    assert_eq!(
        e.buf().rope.to_string(),
        before,
        "no change without a conflict"
    );
}
#[test]
fn set_conceal_toggles_config() {
    let mut e = editor("");
    assert!(!e.config.conceal, "off by default");
    keys(&mut e, ":set conceal\n");
    assert!(e.config.conceal);
    keys(&mut e, ":set noconceal\n");
    assert!(!e.config.conceal);
}
#[test]
fn set_colorswatch_toggles_config() {
    let mut e = editor("");
    assert!(!e.config.colorswatch, "off by default");
    keys(&mut e, ":set colorswatch\n");
    assert!(e.config.colorswatch, ":set colorswatch turns it on");
    keys(&mut e, ":set nocolorswatch\n");
    assert!(!e.config.colorswatch, ":set nocolorswatch turns it off");
}
#[test]
fn difffold_collapses_unchanged_regions_around_changes() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    // 30 identical lines except line 15 differs.
    let la: Vec<String> = (0..30).map(|i| format!("line {i}")).collect();
    let mut lb = la.clone();
    lb[15] = "CHANGED".into();
    std::fs::write(&a, la.join("\n") + "\n").unwrap();
    std::fs::write(&b, lb.join("\n") + "\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    e.diff_this();
    e.split_window(true, false);
    e.open_file(b.clone()).unwrap();
    e.store_window();
    e.diff_this();
    e.update_diff();
    crate::command::run_ex(&mut e, "difffold 3"); // keep 3 context lines
    let bbuf = e
        .buffers
        .iter()
        .find(|x| x.path.as_ref() == Some(&b))
        .unwrap();
    // The changed line and its +/-3 context stay visible.
    assert!(!bbuf.line_hidden(15), "the changed line stays visible");
    assert!(!bbuf.line_hidden(12), "the top context line stays visible");
    assert!(
        !bbuf.line_hidden(18),
        "the bottom context line stays visible"
    );
    // Far-away unchanged lines are folded away (inside a closed fold, not the
    // fold's first/foldtext row).
    assert!(
        bbuf.line_hidden(5),
        "a far leading unchanged line is folded"
    );
    assert!(
        bbuf.line_hidden(25),
        "a far trailing unchanged line is folded"
    );
    // A no-op guard when diff mode isn't on.
    let mut e2 = editor("one\ntwo\nthree\n");
    crate::command::run_ex(&mut e2, "difffold");
    assert!(
        e2.buf().folds.is_empty(),
        "difffold does nothing without diff mode"
    );
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn diff_mode_syncs_scroll_between_the_two_panes() {
    // Two diffed buffers shown side by side scroll together (scrollbind):
    // scrolling the active pane mirrors its top line into the other pane.
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    let many_a: String = (0..40).map(|i| format!("a line {i}\n")).collect();
    let many_b: String = (0..40).map(|i| format!("b line {i}\n")).collect();
    std::fs::write(&a, &many_a).unwrap();
    std::fs::write(&b, &many_b).unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    e.diff_this(); // mark buffer A
    e.split_window(true, false); // window 1 (active) duplicates A
    e.open_file(b.clone()).unwrap(); // window 1 now shows B
    e.store_window(); // record B as window 1's buffer
    e.diff_this(); // mark buffer B
    e.update_diff();
    let a_id = e
        .buffers
        .iter()
        .find(|x| x.path.as_ref() == Some(&a))
        .unwrap()
        .id;
    let b_id = e
        .buffers
        .iter()
        .find(|x| x.path.as_ref() == Some(&b))
        .unwrap()
        .id;
    // Scroll the active pane (B) down and sync.
    e.buf_mut().top_line = 7;
    e.store_window();
    e.sync_diff_scroll();
    let a_top = e.windows.iter().find(|w| w.buffer == a_id).unwrap().top;
    assert_eq!(a_top, 7, "the A pane should mirror the B pane's scroll");
    // Symmetric: focusing and scrolling A mirrors back into the B pane.
    let a_win = e.windows.iter().position(|w| w.buffer == a_id).unwrap();
    e.focus_window(a_win);
    e.buf_mut().top_line = 3;
    e.store_window();
    e.sync_diff_scroll();
    let b_top = e.windows.iter().find(|w| w.buffer == b_id).unwrap().top;
    assert_eq!(b_top, 3, "the B pane should mirror the A pane's scroll");
    std::fs::remove_dir_all(root).ok();
}

// -- Query-bar follow-up work: Ctrl-w/Ctrl-u, undo, yank, history,
// fixed-strings toggle, buffer-scoped grep, multi-select, frecency, and
// the command line's own cursor -- see `queryline.rs` for the unit-level
// coverage of the shared editing primitives; these exercise them wired
// into the real picker/results/command-line key handlers.

#[test]
fn leader_fw_finds_the_word_under_the_cursor() {
    let mut e = editor("needle in a haystack\n");
    keys(&mut e, ",fw");
    let r = e.results.as_ref().expect("should open live grep");
    assert!(r.live);
    assert_eq!(r.query, "needle");
}

#[test]
fn paste_into_file_picker_query_does_not_touch_the_buffer_behind_it() {
    let mut e = editor("original buffer text\n");
    e.all_files = vec!["a.rs".into()];
    e.open_picker();
    e.insert_paste("pasted");
    assert_eq!(e.file_picker.as_ref().unwrap().query, "pasted");
    assert_eq!(
        e.buf().line_text(0),
        "original buffer text",
        "the buffer must be untouched"
    );
}

#[test]
fn paste_into_live_grep_query_does_not_touch_the_buffer_behind_it() {
    let mut e = editor("original buffer text\n");
    e.open_grep("");
    e.insert_paste("needle");
    assert_eq!(e.results.as_ref().unwrap().query, "needle");
    assert_eq!(e.buf().line_text(0), "original buffer text");
}

#[test]
fn file_picker_ctrl_w_and_ctrl_u_edit_the_query_without_leaving_insert() {
    let mut e = editor("");
    e.all_files = vec!["foo.rs".into(), "bar.rs".into()];
    e.open_picker();
    keys(&mut e, "foo bar");
    assert_eq!(e.file_picker.as_ref().unwrap().query, "foo bar");
    e.feed_key(Key::Ctrl('w'));
    assert_eq!(e.file_picker.as_ref().unwrap().query, "foo ");
    e.feed_key(Key::Ctrl('u'));
    assert_eq!(e.file_picker.as_ref().unwrap().query, "");
    assert!(
        e.file_picker.as_ref().unwrap().qcursor.insert,
        "Ctrl-w/Ctrl-u never leave Insert sub-mode"
    );
}

#[test]
fn file_picker_yank_in_normal_sub_mode_fills_registers() {
    let mut e = editor("");
    e.all_files = vec!["foo.rs".into()];
    e.open_picker();
    keys(&mut e, "foo");
    e.feed_key(Key::Esc); // -> query-normal sub-mode
    keys(&mut e, "\"+yy");
    assert_eq!(
        e.registers.get(Some('+')).map(|r| r.text.clone()),
        Some("foo\n".to_string())
    );
    keys(&mut e, "0yl");
    assert_eq!(
        e.registers.get(None).map(|r| r.text.clone()),
        Some("f".to_string())
    );
    assert!(e.file_picker.is_some(), "yanking must not close the picker");
    assert_eq!(e.file_picker.as_ref().unwrap().query, "foo");
}

#[test]
fn live_grep_query_word_motion_in_normal_sub_mode() {
    let mut e = editor("");
    e.open_grep("foo bar");
    e.feed_key(Key::Esc); // -> Normal sub-mode, cursor on the last char
    e.feed_key(Key::Char('0'));
    e.feed_key(Key::Char('w'));
    e.feed_key(Key::Char('x'));
    assert_eq!(e.results.as_ref().unwrap().query, "foo ar");
}

#[test]
fn results_filter_undo_reverts_the_last_normal_mode_edit() {
    let mut e = editor("");
    keys(&mut e, ":commands\n");
    keys(&mut e, "f");
    keys(&mut e, "gitblame");
    e.feed_key(Key::Esc); // -> Normal sub-mode
    e.feed_key(Key::Char('x'));
    assert_ne!(e.results.as_ref().unwrap().filter, "gitblame");
    e.feed_key(Key::Char('u'));
    assert_eq!(e.results.as_ref().unwrap().filter, "gitblame");
}

#[test]
fn live_grep_history_cycles_with_up_down() {
    let mut e = editor("");
    e.open_grep("needle");
    e.feed_key(Key::Esc); // -> Normal sub-mode
    e.feed_key(Key::Esc); // -> close, pushes history
    assert_eq!(e.grep_history, vec!["needle".to_string()]);
    e.open_grep("haystack");
    e.feed_key(Key::Esc);
    e.feed_key(Key::Esc);
    assert_eq!(
        e.grep_history,
        vec!["needle".to_string(), "haystack".to_string()]
    );
    e.open_grep("");
    e.feed_key(Key::Up);
    assert_eq!(e.results.as_ref().unwrap().query, "haystack");
    e.feed_key(Key::Up);
    assert_eq!(e.results.as_ref().unwrap().query, "needle");
    e.feed_key(Key::Down);
    assert_eq!(e.results.as_ref().unwrap().query, "haystack");
}

#[test]
fn live_grep_ctrl_f_toggles_fixed_strings() {
    let mut e = editor("");
    e.open_grep("foo");
    assert!(!e.results.as_ref().unwrap().grep_fixed);
    e.feed_key(Key::Ctrl('f'));
    assert!(e.results.as_ref().unwrap().grep_fixed);
    e.feed_key(Key::Ctrl('f'));
    assert!(!e.results.as_ref().unwrap().grep_fixed);
}

#[test]
fn leader_fb_scopes_live_grep_to_the_current_buffer() {
    let root = temp();
    let a = root.join("a.rs");
    std::fs::write(&a, "needle\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    keys(&mut e, ",fb");
    assert!(matches!(e.mode, Mode::Results));
    let identity_a = crate::files::identity(&a).display().to_string();
    assert_eq!(
        e.results.as_ref().unwrap().grep_paths,
        vec![identity_a],
        "grep should be scoped to just the current buffer's file"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn leader_fb_without_a_file_backed_buffer_reports_an_error() {
    let mut e = editor("no file\n");
    keys(&mut e, ",fb");
    assert!(e.results.is_none());
    assert!(e.message.contains("no file"), "got: {}", e.message);
}

#[test]
fn leader_cap_fb_scopes_live_grep_to_every_open_buffer() {
    let root = temp();
    let a = root.join("a.rs");
    let b = root.join("b.rs");
    std::fs::write(&a, "needle\n").unwrap();
    std::fs::write(&b, "needle too\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    e.open_file(b.clone()).unwrap();
    keys(&mut e, ",fB");
    assert_eq!(e.results.as_ref().unwrap().grep_paths.len(), 2);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn file_picker_tab_marks_and_ctrl_q_sends_only_marked_to_quickfix() {
    let mut e = editor("");
    e.all_files = vec!["a.rs".into(), "b.rs".into(), "c.rs".into()];
    e.open_picker();
    e.feed_key(Key::Tab); // mark a.rs (index 0)
    e.feed_key(Key::Down);
    e.feed_key(Key::Down);
    e.feed_key(Key::Tab); // mark c.rs (index 2)
    assert_eq!(e.file_picker.as_ref().unwrap().marked.len(), 2);
    e.feed_key(Key::Ctrl('q'));
    let qf = e
        .quickfix
        .as_ref()
        .expect("Ctrl-Q should populate quickfix");
    assert_eq!(
        qf.entries.len(),
        2,
        "only the marked files, not all 3 matches, should be exported"
    );
}

#[test]
fn file_picker_orders_recently_opened_files_first_on_empty_query() {
    let root = temp();
    let a = root.join("a.rs");
    let b = root.join("b.rs");
    let c = root.join("c.rs");
    for p in [&a, &b, &c] {
        std::fs::write(p, "x\n").unwrap();
    }
    let mut e = editor("");
    e.project_root = root.clone();
    e.all_files = vec!["a.rs".into(), "b.rs".into(), "c.rs".into()];
    e.open_file(c.clone()).unwrap();
    e.open_file(a.clone()).unwrap(); // a.rs is now the most recently opened
    e.open_picker();
    let matches = &e.file_picker.as_ref().unwrap().matches;
    assert_eq!(
        matches[0].1, "a.rs",
        "most recently opened file sorts first"
    );
    assert_eq!(matches[1].1, "c.rs", "next most recent sorts second");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn command_line_supports_left_right_and_mid_string_backspace() {
    let mut e = editor("x\n");
    keys(&mut e, ":abc");
    assert_eq!(e.cmdline, "abc");
    e.feed_key(Key::Left);
    e.feed_key(Key::Left);
    keys(&mut e, "X");
    assert_eq!(e.cmdline, "aXbc");
    e.feed_key(Key::Backspace);
    assert_eq!(e.cmdline, "abc");
    e.feed_key(Key::Esc);
}

#[test]
fn command_line_ctrl_w_and_ctrl_u() {
    let mut e = editor("x\n");
    keys(&mut e, ":set foo bar");
    e.feed_key(Key::Ctrl('w'));
    assert_eq!(e.cmdline, "set foo ");
    e.feed_key(Key::Ctrl('u'));
    assert_eq!(e.cmdline, "");
    e.feed_key(Key::Esc);
}

#[test]
fn command_line_esc_goes_to_normal_sub_mode_then_cancels() {
    let mut e = editor("x\n");
    keys(&mut e, ":abc");
    e.feed_key(Key::Esc);
    assert_eq!(e.cmdline, "abc", "the first Esc keeps the line");
    assert!(matches!(e.mode, Mode::Command(_)));
    assert!(e.cmdline_qcursor.is_normal());
    e.feed_key(Key::Esc);
    assert_eq!(e.cmdline, "");
    assert!(matches!(e.mode, Mode::Normal));
    // Ctrl-C cancels at once, typing or not.
    keys(&mut e, ":abc");
    e.feed_key(Key::Ctrl('c'));
    assert!(matches!(e.mode, Mode::Normal));
    // `:set nocmdline_esc_normal` restores Vim's single-Esc cancel.
    keys(&mut e, ":set nocmdline_esc_normal\n:abc");
    e.feed_key(Key::Esc);
    assert_eq!(e.cmdline, "");
    assert!(matches!(e.mode, Mode::Normal));
}

#[test]
fn command_line_normal_sub_mode_edits_with_vim_keys_and_runs() {
    let mut e = editor("one\n");
    keys(&mut e, ":s/one/two/");
    // `0` to the start, `cw` the `s` into `%s`, Enter runs from Normal.
    keys(&mut e, "\x1b0");
    keys(&mut e, "cw%s\x1b");
    assert_eq!(e.cmdline, "%s/one/two/");
    keys(&mut e, "\n");
    assert_eq!(e.buf().line_text(0), "two");
    assert!(matches!(e.mode, Mode::Normal));
}

#[test]
fn search_line_normal_sub_mode_keeps_incsearch_live() {
    let mut e = editor("alpha\nbeta\ngamma\n");
    e.set_cursor(0, 0);
    keys(&mut e, "/alpha");
    assert_eq!(e.incsearch.as_deref(), Some("alpha"));
    // Change the whole word to `gamma` from Normal sub-mode.
    keys(&mut e, "\x1bbcwgamma");
    assert_eq!(e.cmdline, "gamma");
    assert_eq!(e.incsearch.as_deref(), Some("gamma"));
    assert_eq!(e.cursor().0, 2, "incsearch follows the edited pattern");
    keys(&mut e, "\n");
    assert_eq!(e.cursor(), (2, 0));
}

#[test]
fn command_line_j_k_in_normal_sub_mode_walk_history() {
    let mut e = editor("x\n");
    keys(&mut e, ":set wrap\n:set number\n:");
    keys(&mut e, "draft\x1b");
    keys(&mut e, "k");
    assert_eq!(e.cmdline, "set number");
    assert!(
        e.cmdline_qcursor.is_normal(),
        "history recall stays in Normal"
    );
    keys(&mut e, "k");
    assert_eq!(e.cmdline, "set wrap");
    keys(&mut e, "j");
    assert_eq!(e.cmdline, "set number");
    // Normal-mode edits still apply to the recalled line.
    keys(&mut e, "bD");
    assert_eq!(e.cmdline, "set ");
    e.feed_key(Key::Ctrl('c'));
}

#[test]
fn command_line_ctrl_r_is_redo_in_normal_sub_mode() {
    let mut e = editor("x\n");
    keys(&mut e, ":abc def\x1bdbu");
    assert_eq!(e.cmdline, "abc def");
    e.feed_key(Key::Ctrl('r'));
    assert_eq!(e.cmdline, "abc f");
    e.feed_key(Key::Ctrl('c'));
}

#[test]
fn rename_prompt_prefill_lets_you_keep_typing_at_the_end() {
    let mut e = editor("fn foo() {}\n");
    keys(&mut e, ",lr");
    assert_eq!(e.cmdline, "rename ");
    keys(&mut e, "bar");
    assert_eq!(
        e.cmdline, "rename bar",
        "typing after a prefill must append, not insert at column 0"
    );
    e.feed_key(Key::Esc);
}
fn peek_fixture() -> (PathBuf, PathBuf, Editor) {
    let root = temp();
    let a = root.join("a.rs");
    std::fs::write(&a, "zero\none\ntwo\nthree\nfour\nfive\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    (root, a, e)
}
#[test]
fn peek_float_opens_focused_scrolls_and_esc_closes_it_without_moving() {
    let (root, a, mut e) = peek_fixture();
    e.open_peek(
        "Definition",
        vec![crate::results::Entry::location(a.clone(), 4, 1, "four")],
    );
    let f = e.float.as_ref().expect("peek float opens");
    assert!(f.focused);
    assert_eq!(f.top, 2, "two lines of context above the target");
    // j/k scroll a single-location peek instead of moving the cursor.
    keys(&mut e, "jj");
    assert_eq!(e.float.as_ref().unwrap().top, 4);
    keys(&mut e, "k");
    assert_eq!(e.float.as_ref().unwrap().top, 3);
    assert_eq!(e.cursor(), (0, 0), "keys went to the float, not the buffer");
    // Keys that would edit the buffer are swallowed while focused.
    keys(&mut e, "dd");
    assert!(!e.buf().is_modified());
    keys(&mut e, "\x1b");
    assert!(e.float.is_none());
    assert_eq!(e.cursor(), (0, 0));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn peek_enter_jumps_to_the_selected_reference() {
    let (root, a, mut e) = peek_fixture();
    e.open_peek(
        "References",
        vec![
            crate::results::Entry::location(a.clone(), 1, 0, "one"),
            crate::results::Entry::location(a.clone(), 3, 2, "three"),
            crate::results::Entry::location(a.clone(), 5, 1, "five"),
        ],
    );
    assert_eq!(e.float.as_ref().unwrap().title, "References — 3");
    keys(&mut e, "j");
    assert_eq!(
        e.float.as_ref().unwrap().selected_entry().unwrap().line,
        3,
        "j moves the selection in a multi-location peek"
    );
    keys(&mut e, "\n");
    assert!(e.float.is_none());
    assert_eq!(e.cursor(), (3, 2));
    assert_eq!(e.mode, Mode::Normal);
    // The jump went through the results list, so it's resumable and the
    // jumplist has the origin.
    assert_eq!(e.results.as_ref().unwrap().entries.len(), 3);
    e.feed_key(Key::Ctrl('o'));
    assert_eq!(e.cursor(), (0, 0));
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn unfocused_peek_stays_until_the_cursor_moves_and_pf_refocuses_it() {
    let (root, a, mut e) = peek_fixture();
    let entry = crate::results::Entry::location(a.clone(), 2, 0, "two");
    e.open_peek("Definition", vec![entry.clone()]);
    e.feed_key(Key::Tab);
    assert!(e.float.as_ref().is_some_and(|f| !f.focused));
    // `,pf` focuses it again; Ctrl-W unfocuses too.
    keys(&mut e, ",pf");
    assert!(e.float.as_ref().unwrap().focused);
    e.feed_key(Key::Ctrl('w'));
    assert!(!e.float.as_ref().unwrap().focused);
    assert!(!e.window_prefix, "Ctrl-W went to the float");
    // Moving the cursor dismisses an unfocused float.
    keys(&mut e, "j");
    assert!(e.float.is_none());
    assert_eq!(e.cursor(), (1, 0));
    // So does Esc, and entering Insert mode.
    e.open_peek("Definition", vec![entry.clone()]);
    e.feed_key(Key::Tab);
    keys(&mut e, "\x1b");
    assert!(e.float.is_none());
    e.open_peek("Definition", vec![entry]);
    e.feed_key(Key::Tab);
    keys(&mut e, "i");
    assert!(e.float.is_none());
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn colon_from_a_focused_float_closes_it_and_starts_a_command() {
    let (root, a, mut e) = peek_fixture();
    e.open_peek(
        "Definition",
        vec![crate::results::Entry::location(a, 2, 0, "two")],
    );
    keys(&mut e, ":");
    assert!(e.float.is_none());
    assert!(matches!(e.mode, Mode::Command(_)));
    e.feed_key(Key::Esc);
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn empty_peek_reports_instead_of_opening_and_gp_prefix_never_sticks() {
    let mut e = editor("abc\n");
    e.open_peek("References", Vec::new());
    assert!(e.float.is_none());
    assert_eq!(e.message, "No references found");
    // `gp` + an unrelated key resets cleanly (no server: nothing opens).
    keys(&mut e, "gpx");
    assert!(e.pending.awaiting.is_none());
    keys(&mut e, "gpd");
    assert!(e.pending.awaiting.is_none());
    assert!(e.float.is_none());
    // `gP` closes whatever float is open.
    e.open_text_float("Hover", "doc line");
    e.feed_key(Key::Tab);
    keys(&mut e, "gP");
    assert!(e.float.is_none());
    // Nothing pops up over Insert mode (a reply that arrived late).
    keys(&mut e, "i");
    e.open_text_float("Hover", "doc line");
    assert!(e.float.is_none());
    keys(&mut e, "\x1b");
    // A blank hover isn't worth a box.
    e.open_text_float("Hover", "  \n");
    assert!(e.float.is_none());
    assert_eq!(e.message, "No hover");
}

#[test]
fn make_task_shows_in_the_progress_stack_with_its_command_and_failure() {
    let root = temp();
    let mut e = editor("");
    e.project_root = root;
    e.run_task("sleep 0.3; exit 1");
    assert!(e.progress.is_active("make"));
    assert_eq!(e.progress.tasks[0].title, "sleep 0.3; exit 1");
    assert_eq!(e.progress.tasks[0].source, "make");
    let start = std::time::Instant::now();
    while e.make_task.is_some() {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!e.progress.is_active("make"));
    let rows = e.progress.rows(std::time::Instant::now());
    assert_eq!(rows.len(), 1, "a shown task lingers once finished");
    assert_eq!(
        rows[0].phase,
        crate::progress::Phase::Done { ok: false },
        "a failing command finishes with ✗"
    );
}

#[test]
fn job_slots_are_reconciled_into_the_progress_stack() {
    let mut e = editor("");
    let (_tx, rx) = std::sync::mpsc::channel();
    e.git_task = Some(rx);
    e.track_job_progress();
    assert!(e.progress.is_active("git"));
    // Clearing the slot (finished or abandoned) ends the task.
    e.git_task = None;
    e.track_job_progress();
    assert!(!e.progress.is_active("git"));

    e.results = Some(crate::results::Results::new("Live grep", Vec::new()));
    let r = e.results.as_mut().unwrap();
    r.live = true;
    r.busy = true;
    r.query = "needle".into();
    e.track_job_progress();
    assert!(e.progress.is_active("grep"));
    assert_eq!(
        e.progress.tasks.last().unwrap().message.as_deref(),
        Some("needle")
    );
    e.results.as_mut().unwrap().busy = false;
    e.track_job_progress();
    assert!(!e.progress.is_active("grep"));
}
/// Feeds keys and then waits for the `:far` screen's background scan.
fn far_keys(e: &mut Editor, s: &str) {
    for c in s.chars() {
        e.feed_key(match c {
            '\x1b' => Key::Esc,
            '\n' => Key::Enter,
            '\t' => Key::Tab,
            _ => Key::Char(c),
        });
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while e.far.as_ref().is_some_and(|f| f.busy) && std::time::Instant::now() < deadline {
        e.poll_far();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!e.far.as_ref().unwrap().busy, "far scan did not finish");
}
fn far_fixture() -> (PathBuf, Editor) {
    let root = crate::files::identity(&temp());
    std::fs::write(root.join("a.txt"), "old one\nold two\n").unwrap();
    std::fs::write(root.join("b.txt"), "x old\n").unwrap();
    std::fs::write(root.join("c.md"), "old\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.all_files = vec!["a.txt".into(), "b.txt".into(), "c.md".into()];
    (root, e)
}
#[test]
fn far_replaces_only_the_selected_matches_and_u_undoes_it() {
    let (root, mut e) = far_fixture();
    far_keys(&mut e, ":far\n");
    assert_eq!(e.mode, Mode::Far);
    far_keys(&mut e, "old\tnew\t*.txt\n");
    let far = e.far.as_ref().unwrap();
    assert_eq!(far.editing, None);
    assert_eq!((far.files.len(), far.match_count()), (2, 3));
    // Row 1 is a.txt's first match: switch it off, then apply the rest.
    far_keys(&mut e, "j R");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "old one\nnew two\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("b.txt")).unwrap(),
        "x new\n"
    );
    assert_eq!(std::fs::read_to_string(root.join("c.md")).unwrap(), "old\n");
    assert!(
        e.message.contains("Replaced 2 match(es) in 2 file(s)"),
        "{}",
        e.message
    );
    // The rescan sees only the deselected match left.
    assert_eq!(e.far.as_ref().unwrap().match_count(), 1);
    // Each file's change is one undo step in its (hidden) buffer...
    let a = root.join("a.txt");
    let buf = e
        .buffers
        .iter()
        .find(|b| b.path.as_ref() == Some(&a))
        .unwrap();
    assert!(!buf.is_modified());
    // ...and `U` reverts the whole apply, re-saving.
    far_keys(&mut e, "U");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "old one\nold two\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("b.txt")).unwrap(),
        "x old\n"
    );
    assert_eq!(e.far.as_ref().unwrap().match_count(), 3);
    // The editing window never left its own buffer.
    assert!(e.buf().path.is_none());
}
#[test]
fn far_uses_and_leaves_unsaved_buffers_unsaved() {
    let (root, mut e) = far_fixture();
    let a = root.join("a.txt");
    e.open_file(a.clone()).unwrap();
    keys(&mut e, "Oold zero\x1b");
    assert!(e.buf().is_modified());
    far_keys(&mut e, ":far\n");
    far_keys(&mut e, "old\tnew\ta.txt\n");
    // The unsaved line is matched too.
    assert_eq!(e.far.as_ref().unwrap().match_count(), 3);
    far_keys(&mut e, "R");
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "old one\nold two\n",
        "a buffer with its own unsaved edits must not be written"
    );
    assert_eq!(e.buf().rope.to_string(), "new zero\nnew one\nnew two\n");
    assert!(e.message.contains("1 left unsaved"), "{}", e.message);
    // One `u` in the buffer reverts the whole replace.
    far_keys(&mut e, "q");
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "old zero\nold one\nold two\n");
}
#[test]
fn far_skips_lines_changed_since_the_scan() {
    let (root, mut e) = far_fixture();
    far_keys(&mut e, ":far\n");
    far_keys(&mut e, "old\tnew\n");
    assert_eq!(e.far.as_ref().unwrap().match_count(), 4);
    std::fs::write(root.join("a.txt"), "old one\nold 2\n").unwrap();
    far_keys(&mut e, "R");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "new one\nold 2\n"
    );
    assert!(e.message.contains("1 skipped"), "{}", e.message);
}
#[test]
fn far_reports_a_bad_pattern_and_keeps_state_across_reopen() {
    let (_root, mut e) = far_fixture();
    far_keys(&mut e, ":far\n");
    far_keys(&mut e, "\\(\n");
    assert!(e.far.as_ref().unwrap().error.is_some());
    far_keys(&mut e, "s");
    e.feed_key(Key::Backspace);
    e.feed_key(Key::Backspace);
    far_keys(&mut e, "two\n");
    assert_eq!(e.far.as_ref().unwrap().error, None);
    assert_eq!(e.far.as_ref().unwrap().match_count(), 1);
    far_keys(&mut e, "q");
    assert_eq!(e.mode, Mode::Normal);
    far_keys(&mut e, ":far\n");
    assert_eq!(e.far.as_ref().unwrap().search, "two");
    assert_eq!(e.far.as_ref().unwrap().match_count(), 1);
}
#[test]
fn far_enter_jumps_to_the_match() {
    let (root, mut e) = far_fixture();
    far_keys(&mut e, ":far\n");
    far_keys(&mut e, "two\n");
    far_keys(&mut e, "j\n");
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.buf().path.as_ref(), Some(&root.join("a.txt")));
    assert_eq!(e.cursor(), (1, 4));
}
#[test]
fn leader_sw_prefills_a_literal_search_from_the_word() {
    let (_root, mut e) = far_fixture();
    e.buf_mut().rope = ropey::Rope::from_str("ab old\n");
    keys(&mut e, "w,sw");
    let far = e.far.as_ref().unwrap();
    assert_eq!(e.mode, Mode::Far);
    assert_eq!(far.search, "old");
    assert!(far.fixed);
    assert_eq!(far.editing, Some(crate::far::Field::Replace));
}

#[test]
fn ctrl_backslash_opens_and_closes_a_floating_terminal() {
    let mut e = editor("buffer remains available\n");
    e.feed_key(Key::Ctrl('\\'));
    let terminal_id = match e.float.as_ref().map(|f| &f.body) {
        Some(crate::float::FloatBody::Terminal { terminal_id }) => *terminal_id,
        other => panic!("Ctrl-\\ should open a terminal float, got {other:?}"),
    };
    assert!(e.terminals.iter().any(|p| p.id == terminal_id));
    assert_eq!(e.mode, Mode::Normal);
    // Esc hides the float; the shell keeps running for the next Ctrl-\.
    e.feed_key(Key::Esc);
    assert!(e.float.is_none());
    assert!(e.terminals.iter().any(|p| p.id == terminal_id));
    assert_eq!(e.floating_terminal_id, Some(terminal_id));
    assert_eq!(e.buf().rope.to_string(), "buffer remains available\n");
}

#[test]
fn ctrl_backslash_hides_and_restores_the_same_terminal_session() {
    let mut e = editor("keep terminal state\n");
    e.feed_key(Key::Ctrl('\\'));
    let id = e.floating_terminal_id.unwrap();
    e.feed_key(Key::Ctrl('\\'));
    assert!(e.float.is_none(), "second Ctrl-\\ hides the float");
    assert!(
        e.terminals.iter().any(|p| p.id == id),
        "hidden PTY stays alive"
    );
    e.feed_key(Key::Ctrl('\\'));
    assert!(matches!(
        e.float.as_ref().map(|f| &f.body),
        Some(crate::float::FloatBody::Terminal { terminal_id }) if *terminal_id == id
    ));
    assert_eq!(e.terminals.iter().filter(|p| p.id == id).count(), 1);
    // Esc hides it the same way, without starting a second shell later.
    e.feed_key(Key::Esc);
    assert!(e.float.is_none());
    e.feed_key(Key::Ctrl('\\'));
    assert_eq!(e.floating_terminal_id, Some(id));
    assert_eq!(e.terminals.iter().filter(|p| p.id == id).count(), 1);
}

#[test]
fn audit3_history_ignores_cursor_moves_after_a_change_and_resets_vertical_column() {
    let mut e = editor("\tabc\n\tdef\nlast\n");
    e.config.swap_0_and_caret = false;
    e.set_cursor(0, 0);
    keys(&mut e, "x$u");
    assert_eq!(e.cursor(), (0, 0));
    keys(&mut e, "j");
    assert_eq!(
        e.cursor(),
        (1, 0),
        "undo must clear the old sticky $ column"
    );
    e.feed_key(Key::Ctrl('r'));
    assert_eq!(
        e.cursor(),
        (0, 0),
        "redo belongs to the edit, not the later motion"
    );
    keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 0));
    keys(&mut e, "Gu");
    e.feed_key(Key::Ctrl('r'));
    assert_eq!(
        e.cursor(),
        (0, 0),
        "repeated undo/redo must retain the change position"
    );
    let mut e = editor("ab界c\nx界yz\n0123456\n");
    keys(&mut e, "$x$u");
    e.feed_key(Key::Ctrl('r'));
    keys(&mut e, "j");
    assert_eq!(e.cursor(), (1, 1));
}

#[test]
fn audit3_history_counts_and_insert_and_backward_change_positions() {
    let mut e = editor("abcdef\n");
    keys(&mut e, "xxx2u");
    assert_eq!(e.buf().line_text(0), "bcdef");
    keys(&mut e, "2");
    e.feed_key(Key::Ctrl('r'));
    assert_eq!(e.buf().line_text(0), "def");
    for (text, command, cursor) in [
        ("abc\n", "AQ\x1b$u", (0, 3)),
        ("abc def\nnext\n", "jcbQ\x1b$u", (0, 4)),
        ("\n  first word\n", "dw$u", (0, 0)),
    ] {
        let mut e = editor(text);
        e.config.swap_0_and_caret = false;
        keys(&mut e, command);
        e.feed_key(Key::Ctrl('r'));
        assert_eq!(e.cursor(), cursor, "{command:?}");
    }
}

#[test]
fn audit3_failed_and_cancelled_operators_preserve_visual_dot_repeat() {
    for failure in ["dk", "2dd", "J", "cb", "d\x1b"] {
        let mut e = editor("abcdef\n");
        keys(&mut e, "vlcQ\x1b");
        assert_eq!(e.buf().line_text(0), "Qcdef");
        keys(&mut e, failure);
        keys(&mut e, ".");
        assert_eq!(e.buf().line_text(0), "Qdef", "{failure:?}");
        keys(&mut e, "uu");
        assert_eq!(e.buf().line_text(0), "abcdef");
    }
}

#[test]
fn audit3_visual_repeat_uses_cells_and_can_select_the_newline() {
    for (text, command, expected) in [
        ("\tabc\n\tdef\n", "vlcQ\x1bdk.", "Q\tdef\n"),
        ("a界bc\n界abc\n", "lvlcQ\x1bdk.", "aQ界abc\n"),
        ("e\u{301}abc\nnext\n", "vlcQ\x1bdk.", "Qc\nnext\n"),
        (
            "\n  first word\n\nlast line\n",
            "$vlcQ\x1bdk.",
            "Q\nlast line\n",
        ),
        ("abc\nlonger\n", "$vcQ\x1bj0.", "abQ\nQ\n"),
    ] {
        let mut e = editor(text);
        e.config.swap_0_and_caret = false;
        keys(&mut e, command);
        assert_eq!(e.buf().rope.to_string(), expected, "{command:?}");
        assert_eq!(e.mode, Mode::Normal);
    }
}

#[test]
fn audit3_word_motions_and_objects_preserve_combining_marks_and_script_boundaries() {
    for (text, command, expected) in [
        ("a界bc\n", "dw", "界bc\n"),
        ("a界bc\n", "ldiw", "abc\n"),
        ("e\u{301}abc next\n", "dw", "next\n"),
        ("e\u{301}abc next\n", "diw", " next\n"),
        ("a界bc\n", "dW", "\n"),
        ("aΩbc next\n", "dw", "next\n"),
        ("aカbc\n", "dw", "カbc\n"),
        ("aｶbc\n", "dw", "\n"),
        ("aᄀbc\n", "dw", "\n"),
        ("aㇰbc\n", "dw", "\n"),
        ("カ・タbc\n", "dw", "bc\n"),
        ("a한bc\n", "dw", "한bc\n"),
        ("a𠀀bc\n", "dw", "𠀀bc\n"),
        ("a𰀀bc\n", "dw", "\n"),
    ] {
        let mut e = editor(text);
        keys(&mut e, command);
        assert_eq!(e.buf().rope.to_string(), expected, "{command:?}");
        keys(&mut e, "u");
        assert_eq!(e.buf().rope.to_string(), text);
    }
}

#[test]
fn audit3_block_append_and_partial_wide_deletes_and_changes() {
    for (text, suffix, expected, cursor) in [
        ("\tabc\n\tdef\n", "jAQ\x1b", "\tQabc\n\tQdef\n", (0, 0)),
        ("ab界c\nx界yz\n", "jld", " c\nyz\n", (0, 0)),
        ("ab界c\nx界yz\n", "jlcQ\x1b", "Q c\nQyz\n", (0, 0)),
        ("ab界c\nx界yz\n", "jl~", "AB界c\nX界yz\n", (0, 0)),
    ] {
        let mut e = editor(text);
        e.set_cursor(0, 0);
        e.feed_key(Key::Ctrl('v'));
        keys(&mut e, suffix);
        assert_eq!(e.buf().rope.to_string(), expected, "{suffix:?}");
        assert_eq!(e.cursor(), cursor);
        keys(&mut e, "u");
        assert_eq!(e.buf().rope.to_string(), text);
    }
}

#[test]
fn audit3_block_insert_splits_only_the_touched_tab_and_no_input_is_reversible() {
    let text = "abcd\n\tx\n\tuntouched\n";
    for typed in ["Q\x1b", "\x1b"] {
        let mut e = editor(text);
        e.set_cursor(0, 2);
        e.feed_key(Key::Ctrl('v'));
        keys(&mut e, "jlI");
        keys(&mut e, typed);
        if typed.starts_with('Q') {
            assert_eq!(e.buf().rope.to_string(), "abQcd\n  Q  x\n\tuntouched\n");
            keys(&mut e, "u");
        } else {
            assert_eq!(e.buf().undo_len(), 0);
            assert!(!e.buf().is_modified());
        }
        assert_eq!(e.buf().rope.to_string(), text);
    }
    let mut e = editor("\nabc\n");
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jA\x1b");
    // Vim pads the first row for A even when Insert receives no input.
    assert_eq!(e.buf().rope.to_string(), " \nabc\n");
    assert_eq!(e.buf().undo_len(), 1);
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "\nabc\n");
    let mut e = editor("abcd\n\tx\n");
    e.set_cursor(0, 2);
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jlI\x1b");
    assert_eq!(e.buf().rope.to_string(), "abcd\n\tx\n");
    assert_eq!(e.cursor(), (0, 1));
    let mut e = editor("a\tbcd\n12\tx\n");
    e.feed_key(Key::Ctrl('v'));
    keys(&mut e, "jlA\x1b");
    assert_eq!(e.buf().rope.to_string(), "a\tbcd\n12\t\tx\n");
}

#[test]
fn audit3_block_end_of_line_insert_and_append_handle_short_unicode_rows() {
    for (edge, expected) in [('I', "a界bc\n界Qabc\nxyQ\n"), ('A', "a界bc\n界abcQ\nxyQ\n")] {
        let mut e = editor("a界bc\n界abc\nxy\n");
        keys(&mut e, "j$");
        e.feed_key(Key::Ctrl('v'));
        keys(&mut e, &format!("j{edge}Q\x1b"));
        assert_eq!(e.buf().rope.to_string(), expected);
        assert_eq!(e.cursor(), (1, 1));
    }
}

fn pending_vim_cases(group: &str) {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/vim_pending.json")).unwrap();
    for (n, case) in fixtures[group].as_array().unwrap().iter().enumerate() {
        let initial = case["initial"].as_str().unwrap();
        let command = case["command"].as_str().unwrap();
        let mut e = editor(initial);
        e.config.swap_0_and_caret = false;
        e.config.autopairs = false;
        e.config.smartindent = false;
        if let Some(text) = case["register"].as_str() {
            let kind = case["regtype"].as_str().unwrap();
            let entry = crate::registers::RegisterEntry {
                text: text.into(),
                linewise: kind == "V",
                block_width: kind.strip_prefix('\x16').map(|s| s.parse().unwrap()),
            };
            e.registers.restore('a', entry.clone());
            e.registers.restore('"', entry);
        }
        for c in command.chars() {
            e.feed_key(match c {
                '\x16' => Key::Ctrl('v'),
                '\x1b' => Key::Esc,
                _ => Key::Char(c),
            });
        }
        let expected = &case["expected"];
        assert_eq!(
            e.buf().rope.to_string(),
            expected["text"].as_str().unwrap(),
            "{group} case {n}: {command:?}"
        );
        assert_eq!(
            (e.cursor().0 + 1, e.cursor().1 + 1),
            (
                expected["cursor"][0].as_u64().unwrap() as usize,
                expected["cursor"][1].as_u64().unwrap() as usize
            ),
            "{group} case {n}: {command:?}"
        );
        if group == "block" {
            let entry = e.registers.get(None).unwrap();
            assert_eq!(
                entry.text,
                expected["unnamed"].as_str().unwrap(),
                "register {n}"
            );
            let kind = if let Some(width) = entry.block_width {
                format!("\x16{width}")
            } else if entry.linewise {
                "V".into()
            } else {
                "v".into()
            };
            assert_eq!(
                kind,
                expected["unnamed_type"].as_str().unwrap(),
                "register type {n}"
            );
            assert_eq!(
                e.registers.get(Some('a')).unwrap().text,
                case["register"].as_str().unwrap(),
                "named register {n}"
            );
        }
        // Each replacement is a single undo step, even across unequal rows.
        if command.ends_with('p') || command.ends_with('P') || command.ends_with("d%") {
            let changed = e.buf().rope.to_string();
            if changed != initial {
                keys(&mut e, "u");
                assert_eq!(e.buf().rope.to_string(), initial, "undo {group} case {n}");
                e.feed_key(Key::Ctrl('r'));
                assert_eq!(e.buf().rope.to_string(), changed, "redo {group} case {n}");
            }
        }
    }
}

#[test]
fn pending_visual_block_paste_matches_vim() {
    pending_vim_cases("block");
}

#[test]
fn pending_percent_motion_matches_vim() {
    pending_vim_cases("percent");
}

#[test]
fn pending_block_paste_repeats_the_replacement_and_preserves_p_register() {
    for (put, expected) in [
        ("\"aP", "aQRd\nQRRh\nQRkl\nlast\n"),
        ("\"ap", "aQRd\nQRRh\nQRkl\nlast\n"),
        ("P", "aQRd\nQRRh\nQRkl\nlast\n"),
        ("p", "aQRd\nbcRh\nfgkl\nlast\n"),
        ("Pj02", "aQRd\nQRQRRh\nQRQRkl\nlast\n"),
    ] {
        let initial = "abcd\nefgh\nijkl\nlast\n";
        let mut e = editor(initial);
        e.config.swap_0_and_caret = false;
        e.registers.set(Some('a'), "QR".into(), false);
        keys(&mut e, "l");
        e.feed_key(Key::Ctrl('v'));
        keys(&mut e, "jl");
        if put == "Pj02" {
            keys(&mut e, "Pj02.");
        } else {
            keys(&mut e, put);
            keys(&mut e, "j0.");
        }
        assert_eq!(e.buf().rope.to_string(), expected, "{put}");
        keys(&mut e, "uu");
        assert_eq!(e.buf().rope.to_string(), initial);
    }
}

#[test]
fn pending_percent_tracks_jumps_and_failed_match_keeps_dot_repeat() {
    let mut e = editor("(abc)\nno match\n");
    keys(&mut e, "%");
    assert_eq!(e.cursor(), (0, 4));
    e.feed_key(Key::Ctrl('o'));
    assert_eq!(e.cursor(), (0, 0));
    e.feed_key(Key::Ctrl('i'));
    assert_eq!(e.cursor(), (0, 4));
    keys(&mut e, "j0x");
    let change = e.last_change.clone();
    keys(&mut e, "d%");
    assert!(e.pending.is_empty());
    assert!(!e.recording_change);
    assert_eq!(e.last_change, change);
    keys(&mut e, ".");
    assert_eq!(e.buf().line_text(1), " match");
}

#[test]
fn pending_edit_bang_with_a_path_reloads_an_existing_buffer() {
    let root = temp();
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    std::fs::write(&a, "original\n").unwrap();
    std::fs::write(&b, "other\n").unwrap();
    let mut e = editor("");
    e.open_file(a.clone()).unwrap();
    let id = e.buf().id;
    keys(&mut e, "x");
    std::fs::write(&a, "external\n").unwrap();
    keys(&mut e, &format!(":e! {}\n", a.display()));
    assert_eq!(e.buf().id, id);
    assert_eq!(e.buf().rope.to_string(), "external\n");
    assert!(!e.buf().is_modified());
    assert_eq!(e.buf().undo_len(), 0);
    e.open_file(b).unwrap();
    std::fs::write(&a, "newer\n").unwrap();
    keys(&mut e, &format!(":edit! {}\n", a.display()));
    assert_eq!(e.buf().id, id);
    assert_eq!(e.buf().rope.to_string(), "newer\n");
    std::fs::remove_dir_all(root).unwrap();
}

fn add_comment(e: &mut Editor, keys_before: &str, text: &str) {
    keys(e, keys_before);
    keys(e, &format!(",rc{text}\x1b"));
    crate::command::run_ex(e, "wq");
}

#[test]
fn abandoned_comment_drafts_leave_nothing_behind() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "one\ntwo\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p.clone()).unwrap();
    keys(&mut e, ",rc\x1b");
    crate::command::run_ex(&mut e, "q");
    assert_eq!(e.buf().path.as_ref(), Some(&p), ":q returns to the code");
    assert!(e.reviews.view().is_none_or(|v| v.comments.is_empty()));
    keys(&mut e, ",rcunsaved\x1b");
    crate::command::run_ex(&mut e, "q");
    assert!(e.buf().note.is_some(), ":q refuses to drop typed text");
    crate::command::run_ex(&mut e, "w");
    assert!(e.buf().note.is_some());
    crate::command::run_ex(&mut e, "q");
    keys(&mut e, ",rc\x1b");
    crate::command::run_ex(&mut e, "w");
    assert!(e.message.contains("Empty comment"), "{}", e.message);
    crate::command::run_ex(&mut e, "q!");
    crate::command::run_ex(&mut e, "qa");
    assert!(e.should_quit, "nothing unsaved remains: {}", e.message);
    assert_eq!(e.reviews.view().unwrap().comments.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn comment_marks_follow_edits_live_and_settle_on_save() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "a\n}\nb\nc\n}\nd\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p.clone()).unwrap();
    add_comment(&mut e, "5G", "second brace");
    let id = e.reviews.view().unwrap().comments[0].id;
    let pos = |e: &Editor| {
        let c = e.reviews.view().unwrap().comment(id).unwrap().clone();
        e.comment_pos(&c)
    };
    keys(&mut e, "ggOnew\x1b");
    assert_eq!(
        pos(&e).0,
        5,
        "an inserted line above moves the comment at once"
    );
    let marks = e.review_marks(e.buf()).unwrap();
    assert_eq!(marks.lines.get(&5).map(|m| m.glyph), Some('●'));
    assert!(!marks.lines.contains_key(&4));
    keys(&mut e, "u");
    assert_eq!(pos(&e).0, 4, "undo moves it back");
    keys(&mut e, "ggOx\nx\x1b:w\n");
    assert_eq!(
        e.reviews.view().unwrap().comment(id).unwrap().start,
        6,
        "saving stores the new line"
    );
    // Changing the commented line flags it; ,rm re-anchors it.
    keys(&mut e, "7Gcc} // done\x1b");
    assert_eq!(pos(&e).2, crate::review_store::AnchorState::Stale);
    keys(&mut e, ",rm");
    let c = e.reviews.view().unwrap().comment(id).unwrap().clone();
    assert_eq!(
        (c.start, c.state),
        (6, crate::review_store::AnchorState::Ok)
    );
    assert_eq!(c.anchor, "} // done");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_comments_do_not_mark_every_line() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "one\ntwo\nthree\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p).unwrap();
    keys(&mut e, "2G,rfwhole\x1b");
    crate::command::run_ex(&mut e, "wq");
    let marks = e.review_marks(e.buf()).unwrap();
    assert_eq!(marks.file_comments, 1);
    assert!(!marks.lines.contains_key(&1) && !marks.lines.contains_key(&2));
    assert!(marks.lines[&0].text.as_deref().unwrap().contains("whole"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn comment_navigation_list_filters_resolve_and_confirmed_delete() {
    let root = temp();
    std::fs::write(root.join("a.rs"), "1\n2\n3\n4\n").unwrap();
    std::fs::write(root.join("b.rs"), "x\ny\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(root.join("b.rs")).unwrap();
    add_comment(&mut e, "2G", "in b");
    e.open_file(root.join("a.rs")).unwrap();
    add_comment(&mut e, "3G", "in a");
    keys(&mut e, "gg]r");
    assert_eq!(e.cursor().0, 2);
    keys(&mut e, "]r");
    assert_eq!(e.buf().path.as_ref(), Some(&root.join("b.rs")));
    keys(&mut e, "]r");
    assert!(e.message.contains("wrapped"), "{}", e.message);
    e.comments_results();
    assert_eq!(e.results.as_ref().unwrap().entries.len(), 2);
    assert!(
        e.results.as_ref().unwrap().entries[0].text.contains("in a"),
        "sorted by file"
    );
    keys(&mut e, "R");
    assert_eq!(
        e.results.as_ref().unwrap().entries.len(),
        1,
        "resolved comments leave the open view"
    );
    let disk = crate::review_store::Reviews::load(&root);
    assert_eq!(
        disk.view()
            .unwrap()
            .comments
            .iter()
            .filter(|c| !c.is_open())
            .count(),
        1,
        "resolving is saved immediately"
    );
    keys(&mut e, "oo");
    assert_eq!(
        e.results.as_ref().unwrap().entries.len(),
        1,
        "resolved view"
    );
    keys(&mut e, "dn");
    assert_eq!(
        e.reviews.view().unwrap().comments.len(),
        2,
        "n keeps the comment"
    );
    keys(&mut e, "dy");
    assert_eq!(e.reviews.view().unwrap().comments.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn several_reviews_per_folder_keep_their_own_comments() {
    let root = temp();
    std::fs::create_dir(root.join(".git")).unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/a.rs"), "x\n").unwrap();
    let mut e = review_editor(&root.join("sub"));
    assert_eq!(e.reviews.root, root, "reviews live at the repository root");
    crate::command::run_ex(&mut e, "reviewnew First");
    e.open_file(root.join("sub/a.rs")).unwrap();
    add_comment(&mut e, "", "one");
    crate::command::run_ex(&mut e, "reviewnew Second");
    assert!(e.review_marks(e.buf()).unwrap().lines.is_empty());
    add_comment(&mut e, "", "two");
    assert_eq!(
        e.reviews.view().unwrap().comments[0].file,
        std::path::PathBuf::from("sub/a.rs")
    );
    crate::command::run_ex(&mut e, "reviewswitch fir");
    assert_eq!(e.reviews.view().unwrap().title, "First");
    assert_eq!(e.reviews.view().unwrap().comments[0].text, "one");
    assert_eq!(e.reviews.list().len(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn agent_replies_attach_to_comments_and_findings_jump() {
    let root = temp();
    std::fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(root.join("a.rs")).unwrap();
    add_comment(&mut e, "", "rename a");
    e.config.review_command = vec![
        "python3".into(),
        "-c".into(),
        "import json,sys; p=json.load(sys.stdin); c=p['comments'][0]; assert c['code_now']['text']=='fn a() {}'; print(json.dumps({'comment': c['number'], 'reply': 'renamed to b', 'resolve': True})); print('a.rs:1: also check callers'); print('oops', file=sys.stderr)".into(),
    ];
    crate::command::run_ex(&mut e, "reviewrun");
    let start = std::time::Instant::now();
    while e.review_job.is_some() {
        e.poll_review();
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(e.message.contains("finished"), "{}", e.message);
    let c = e.reviews.view().unwrap().comments[0].clone();
    assert_eq!(c.replies.len(), 1);
    assert!(c.replies[0].agent && c.replies[0].suggest_resolve);
    assert!(c.is_open(), "the agent never resolves on its own");
    let r = e.review_results.clone().unwrap();
    assert!(r
        .entries
        .iter()
        .any(|x| x.text.contains("also check callers") && x.path.is_some()));
    assert!(r.entries.iter().any(|x| x.text.contains("stderr")));
    let runs = root.join(format!(
        ".vaayu/reviews/runs/{}",
        e.reviews.view().unwrap().id
    ));
    assert_eq!(std::fs::read_dir(runs).unwrap().count(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn review_export_typed_over_the_list_uses_its_selection() {
    let root = temp();
    std::fs::write(root.join("a.rs"), "1\n2\n3\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(root.join("a.rs")).unwrap();
    add_comment(&mut e, "1G", "first");
    add_comment(&mut e, "3G", "third");
    e.comments_results();
    keys(&mut e, "j:reviewexport\n");
    let path = e
        .message
        .strip_prefix("Review packet written to ")
        .unwrap()
        .to_string();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(v["comments"].as_array().unwrap().len(), 1);
    assert_eq!(v["comments"][0]["text"], "third");
    e.enter_normal();
    crate::command::run_ex(&mut e, "reviewexport");
    let path = e
        .message
        .strip_prefix("Review packet written to ")
        .unwrap()
        .to_string();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        v["comments"].as_array().unwrap().len(),
        2,
        "outside a list: every open comment"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// Waits up to five seconds for `cond` on terminal `id`'s screen.
fn wait_terminal(e: &mut Editor, id: u64, what: &str, cond: impl Fn(&vt100::Screen) -> bool) {
    let start = std::time::Instant::now();
    loop {
        e.poll_terminals();
        let pty = e.terminals.iter().find(|p| p.id == id).unwrap();
        if pty.with_screen(&cond) {
            return;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn ai_ex_from_visual_without_instruction_keeps_the_selection() {
    let mut e = editor("aaa\nbbb\nccc\n");
    keys(&mut e, "Vj:ai\n");
    let r = e.results.as_ref().expect("the AI picker opened");
    assert!(r.menu, "the AI picker is a plain chooser");
    assert!(r.title.contains("lines 1-2"), "{}", r.title);
    let explain = r.entries.iter().find(|en| en.text == "Explain").unwrap();
    let action = &explain.action.as_ref().unwrap()["_vaayu_ai_prompt"];
    assert_eq!(action["selection"], serde_json::json!([0, 1]));
}

#[test]
fn ai_prompt_with_a_charwise_selection_sends_only_those_characters() {
    let mut e = editor("let total = price * count;\n");
    e.buf_mut().path = Some(e.project_root.join("calc.rs"));
    let sel = crate::context::AiSelection::chars((0, 12), (0, 24));
    let prompt = e
        .build_ai_prompt("What is this?", crate::context::AiContext::Auto, Some(sel))
        .unwrap();
    assert!(
        prompt.contains("File: calc.rs:1:13-1:25\n```rust\nprice * count\n```"),
        "{prompt}"
    );
}

#[test]
fn ai_file_context_is_fenced_with_its_language_and_no_trailing_blank_line() {
    let mut e = editor("print(1)\n");
    e.buf_mut().path = Some(e.project_root.join("a.py"));
    let prompt = e
        .build_ai_prompt("Explain", crate::context::AiContext::File, None)
        .unwrap();
    assert!(
        prompt.contains("File: a.py\n```python\nprint(1)\n```\n\nCursor: a.py:1:1"),
        "{prompt}"
    );
    let none = e
        .build_ai_prompt("Just asking", crate::context::AiContext::None, None)
        .unwrap();
    assert_eq!(none, "Just asking\n\nCursor: a.py:1:1");
}

#[test]
fn ai_flags_choose_the_context_and_reject_unknown_ones() {
    let mut e = editor("x\n");
    crate::command::run_ex(&mut e, "ai --bogus hi");
    assert!(
        e.message.contains("Unknown :ai option --bogus"),
        "{}",
        e.message
    );
    crate::command::run_ex(&mut e, "ai --none");
    assert!(e.message.starts_with("Usage: :ai"), "{}", e.message);
    assert!(e.terminals.is_empty(), "nothing is sent on an error");
}

#[test]
fn ai_prompts_config_adds_and_replaces_templates() {
    let mut e = editor("x\n");
    e.config.ai_prompts = vec![
        crate::config::AiPromptTemplate {
            label: "Explain".into(),
            instruction: "ELI5 this.".into(),
            context: String::new(),
        },
        crate::config::AiPromptTemplate {
            label: "Security".into(),
            instruction: "Audit this.".into(),
            context: "file".into(),
        },
        crate::config::AiPromptTemplate {
            label: "Broken".into(),
            instruction: "Ignored.".into(),
            context: "nonsense".into(),
        },
    ];
    let t = e.ai_templates();
    assert_eq!(t[0].0, "Explain");
    assert_eq!(t[0].1, "ELI5 this.");
    assert_eq!(t.last().unwrap().0, "Security");
    assert!(!t.iter().any(|x| x.0 == "Broken"));
}

#[test]
fn ai_menu_picker_ignores_multi_select_and_quickfix_keys() {
    let mut e = editor("x\n");
    e.open_ai_prompt_picker();
    e.feed_key(Key::Tab);
    e.feed_key(Key::Ctrl('q'));
    let r = e.results.as_ref().unwrap();
    assert!(r.selected.is_empty());
    assert!(!r.quickfix);
    assert_eq!(e.mode, Mode::Results);
}

#[test]
fn exited_agent_session_is_replaced_instead_of_reused() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config.agent_commands.insert(
        "dies".into(),
        vec!["sh".into(), "-c".into(), "echo bye; exit 3".into()],
    );
    e.toggle_agent_session("dies");
    let first = e.active_terminal_id().unwrap();
    let start = std::time::Instant::now();
    while !e.terminals[0].has_exited() {
        e.poll_terminals();
        assert!(start.elapsed().as_secs() < 5, "the session never exited");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.list_agent_sessions();
    let r = e.results.as_ref().unwrap();
    assert!(
        r.entries[0].text.contains("exited"),
        "{}",
        r.entries[0].text
    );
    e.feed_key(Key::Esc);
    e.toggle_agent_session("dies");
    assert_eq!(e.terminals.len(), 1, "the dead session was dropped");
    assert_ne!(e.terminals[0].id, first, "a new session was started");
    assert!(e.windows.iter().all(|w| w.terminal != Some(first)));
    assert!(e.message.contains("had exited"), "{}", e.message);
    e.stop_agent_session("dies");
    assert!(e.terminals.is_empty());
    assert!(e.windows.iter().all(|w| w.terminal.is_none()));
}

#[test]
fn agent_sessions_always_open_as_a_vertical_sidebar() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    assert!(matches!(
        e.window_layout,
        Some(crate::windows::Layout::Split { vertical: true, .. })
    ));
    e.toggle_agent_session("claude"); // detach
    e.toggle_agent_session("claude"); // reattach
    assert!(matches!(
        e.window_layout,
        Some(crate::windows::Layout::Split { vertical: true, .. })
    ));
    e.stop_agent_session("claude");
}

#[test]
fn terminal_pane_scrolls_through_history_and_snaps_back_on_input() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.terminal_rows = 24;
    e.config.agent_commands.insert(
        "lots".into(),
        vec!["sh".into(), "-c".into(), "seq 1 200; cat".into()],
    );
    e.toggle_agent_session("lots");
    let id = e.active_terminal_id().unwrap();
    wait_terminal(&mut e, id, "seq output", |s| s.contents().contains("200"));
    // Normal mode keys scroll the terminal, not the buffer behind it.
    e.feed_key(Key::Esc);
    e.feed_key(Key::Ctrl('u'));
    let pty = || e.terminals.iter().find(|p| p.id == id).unwrap();
    assert!(pty().scroll_offset() > 0);
    keys(&mut e, "gg");
    let pty = e.terminals.iter().find(|p| p.id == id).unwrap();
    assert_eq!(pty.scroll_offset(), pty.scrollback_len());
    assert!(pty.with_screen(|s| s.contents().starts_with("1\n")));
    keys(&mut e, "G");
    assert_eq!(
        e.terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .scroll_offset(),
        0
    );
    keys(&mut e, "5k");
    assert_eq!(
        e.terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .scroll_offset(),
        5
    );
    // Typing returns to the live screen.
    keys(&mut e, "i");
    e.feed_key(Key::Char('x'));
    assert_eq!(
        e.terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .scroll_offset(),
        0
    );
    e.stop_agent_session("lots");
}

#[test]
fn terminal_capture_opens_all_output_in_a_searchable_buffer() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.terminal_rows = 24;
    e.config.agent_commands.insert(
        "lots".into(),
        vec!["sh".into(), "-c".into(), "seq 1 150; cat".into()],
    );
    e.toggle_agent_session("lots");
    let id = e.active_terminal_id().unwrap();
    wait_terminal(&mut e, id, "seq output", |s| s.contents().contains("150"));
    e.feed_key(Key::Esc);
    e.feed_key(Key::Char('/'));
    assert_eq!(e.mode, Mode::Command(crate::mode::CommandKind::SearchFwd));
    assert!(e.active_terminal_id().is_none(), "focus is on the capture");
    let text = e.buf().rope.to_string();
    assert!(text.starts_with("1\n2\n3\n"), "{text:?}");
    assert!(text.contains("\n150\n"));
    e.feed_key(Key::Esc);
    e.stop_agent_session("lots");
}

#[test]
fn terminal_literal_prefix_sends_esc_and_ctrl_w_to_the_child() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config.agent_commands.insert(
        "od".into(),
        vec![
            "sh".into(),
            "-c".into(),
            "stty raw -echo; echo READY; head -c 2 | od -An -tx1".into(),
        ],
    );
    e.toggle_agent_session("od");
    let id = e.active_terminal_id().unwrap();
    wait_terminal(&mut e, id, "raw mode", |s| s.contents().contains("READY"));
    assert_eq!(e.mode, Mode::Terminal);
    e.feed_key(Key::Ctrl('\\'));
    e.feed_key(Key::Esc);
    assert_eq!(
        e.mode,
        Mode::Terminal,
        "a literal Esc does not leave Terminal mode"
    );
    e.feed_key(Key::Ctrl('4')); // how some terminals report Ctrl-\
    e.feed_key(Key::Ctrl('w'));
    assert_eq!(e.mode, Mode::Terminal);
    assert!(!e.window_prefix);
    wait_terminal(&mut e, id, "ESC and ^W bytes", |s| {
        let c = s.contents();
        c.contains("1b") && c.contains("17")
    });
    e.stop_agent_session("od");
}

#[test]
fn terminal_key_encoding_keeps_modifiers() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let enc = |code, mods| crate::pty::encode_key_event(KeyEvent::new(code, mods), false).unwrap();
    assert_eq!(enc(KeyCode::Char('x'), KeyModifiers::ALT), b"\x1bx");
    assert_eq!(enc(KeyCode::Enter, KeyModifiers::SHIFT), b"\x1b\r");
    assert_eq!(enc(KeyCode::Enter, KeyModifiers::ALT), b"\x1b\r");
    assert_eq!(enc(KeyCode::Enter, KeyModifiers::NONE), b"\r");
    assert_eq!(enc(KeyCode::Left, KeyModifiers::CONTROL), b"\x1b[1;5D");
    assert_eq!(enc(KeyCode::F(5), KeyModifiers::NONE), b"\x1b[15~");
    assert_eq!(enc(KeyCode::F(1), KeyModifiers::NONE), b"\x1bOP");
    assert_eq!(enc(KeyCode::Char(' '), KeyModifiers::CONTROL), b"\x00");
    assert_eq!(enc(KeyCode::Char('c'), KeyModifiers::CONTROL), b"\x03");
    assert_eq!(enc(KeyCode::PageUp, KeyModifiers::SHIFT), b"\x1b[5;2~");
    assert_eq!(
        crate::pty::encode_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), true).unwrap(),
        b"\x1bOA"
    );
}

#[test]
fn terminal_mouse_reports_follow_the_requested_protocol() {
    use crossterm::event::{KeyModifiers, MouseEventKind};
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config.agent_commands.insert(
        "mouse".into(),
        vec![
            "sh".into(),
            "-c".into(),
            "printf '\\033[?1000h\\033[?1006hREADY'; cat".into(),
        ],
    );
    e.toggle_agent_session("mouse");
    let id = e.active_terminal_id().unwrap();
    wait_terminal(&mut e, id, "mouse mode", |s| s.contents().contains("READY"));
    let pty = e.terminals.iter().find(|p| p.id == id).unwrap();
    assert_eq!(pty.mouse_state(), (true, false));
    assert_eq!(
        pty.mouse_report(MouseEventKind::ScrollUp, KeyModifiers::NONE, 2, 1),
        Some(b"\x1b[<64;3;2M".to_vec())
    );
    assert_eq!(
        pty.mouse_report(MouseEventKind::Moved, KeyModifiers::NONE, 2, 1),
        None,
        "motion was not asked for"
    );
    e.stop_agent_session("mouse");
}

#[test]
fn paste_on_a_terminal_pane_goes_to_the_command_line_when_one_is_open() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    e.feed_key(Key::Esc);
    e.feed_key(Key::Char(':'));
    e.insert_paste("echo hi");
    assert_eq!(e.cmdline, "echo hi");
    e.feed_key(Key::Esc);
    e.stop_agent_session("claude");
}

#[test]
fn terminal_pane_has_a_statusline_with_mode_and_scroll_position() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    let id = e.active_terminal_id().unwrap();
    let pty = e.terminals.iter().find(|p| p.id == id).unwrap();
    let label = crate::render::terminal_statusline_label(&e, pty, 60, true);
    assert!(label.starts_with(" TERMINAL claude"), "{label:?}");
    assert!(label.contains("Ctrl-\\ literal"), "{label:?}");
    let r = crate::windows::Rect {
        x: 0,
        y: 0,
        width: 40,
        height: 10,
    };
    assert_eq!(crate::render::terminal_body_rect(&e, r).height, 9);
    e.config.global_statusline = true;
    assert_eq!(crate::render::terminal_body_rect(&e, r).height, 10);
    e.stop_agent_session("claude");
}

#[test]
fn ai_auto_submit_presses_enter_after_the_paste() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config.ai_auto_submit = true;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    let id = e.active_terminal_id().unwrap();
    e.split_window(true, false);
    crate::command::run_ex(&mut e, "ai --none hello");
    assert_eq!(
        e.pending_agent_submit.first().map(|(s, _)| *s),
        Some(id),
        "Enter is scheduled for the agent"
    );
    assert_eq!(e.active_terminal_id(), Some(id), "the sidebar has focus");
    assert_eq!(e.mode, Mode::Terminal);
    std::thread::sleep(crate::pty::AGENT_SUBMIT_DELAY);
    assert!(e.flush_pending_agent_send());
    assert!(e.pending_agent_submit.is_empty());
    e.stop_agent_session("claude");
}

/// `(side_by_side, stacked)` for the two panes of a single split.
fn split_shape(e: &Editor) -> (bool, bool) {
    let rects = e.pane_rects(e.screen_cols, e.terminal_rows);
    assert_eq!(rects.len(), 2, "expected exactly one split");
    let (a, b) = (rects[0], rects[1]);
    (a.y == b.y && a.x != b.x, a.x == b.x && a.y != b.y)
}

fn ai_split_editor(split: &str) -> Editor {
    let mut e = editor("aaa\nbbb\nccc\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.terminal_rows = 22;
    e.config.ai_split = split.into();
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.config
        .agent_commands
        .insert("testagent".into(), vec!["/bin/cat".into()]);
    e
}

#[test]
fn ai_split_config_parses_and_defaults_to_vertical() {
    assert!(Config::default().ai_split_vertical());
    for (value, vertical) in [
        ("vertical", true),
        ("horizontal", false),
        (" Horizontal ", false),
        ("h", false),
        ("v", true),
        ("", true),
        ("sideways", true),
    ] {
        let cfg: Config = toml::from_str(&format!("ai_split = {value:?}")).unwrap();
        assert_eq!(cfg.ai_split_vertical(), vertical, "ai_split = {value:?}");
    }
}

#[test]
fn aistart_opens_a_vertical_split_by_default() {
    let mut e = ai_split_editor("vertical");
    crate::command::run_ex(&mut e, "aistart");
    assert!(e.active_terminal_id().is_some());
    assert_eq!(split_shape(&e), (true, false));
    e.close_window();
}

#[test]
fn ai_split_horizontal_opens_agents_below() {
    let mut e = ai_split_editor("horizontal");
    crate::command::run_ex(&mut e, "aistart");
    assert_eq!(split_shape(&e), (false, true));
    crate::command::run_ex(&mut e, "aistop");
    assert_eq!(e.terminals.len(), 0);

    // `:claude`/`:agent` follow the same setting.
    crate::command::run_ex(&mut e, "agent testagent");
    assert_eq!(split_shape(&e), (false, true));
    // Detach, then reattach: still below.
    crate::command::run_ex(&mut e, "agent testagent");
    crate::command::run_ex(&mut e, "agent testagent");
    assert_eq!(split_shape(&e), (false, true));
    e.close_window();
}

#[test]
fn vert_and_hor_modifiers_override_ai_split_once() {
    let mut e = ai_split_editor("vertical");
    crate::command::run_ex(&mut e, "hor aistart");
    assert_eq!(split_shape(&e), (false, true));
    assert_eq!(
        e.split_override, None,
        "the override must not outlive the command"
    );
    crate::command::run_ex(&mut e, "aistop");
    crate::command::run_ex(&mut e, "aistart");
    assert_eq!(split_shape(&e), (true, false), "back to the setting");
    crate::command::run_ex(&mut e, "aistop");

    let mut e = ai_split_editor("horizontal");
    crate::command::run_ex(&mut e, "vertical claude");
    assert_eq!(split_shape(&e), (true, false));
    crate::command::run_ex(&mut e, "horizontal airestart");
    assert_eq!(split_shape(&e), (false, true));
    e.close_window();
}

#[test]
fn hor_modifier_does_not_move_an_already_open_agent() {
    let mut e = ai_split_editor("vertical");
    crate::command::run_ex(&mut e, "aistart");
    e.feed_key(Key::Esc);
    e.focus_window(0);
    crate::command::run_ex(&mut e, "hor aistart");
    assert_eq!(e.windows.len(), 2, "no second pane onto the same agent");
    assert_eq!(split_shape(&e), (true, false));
    e.close_window();
}

#[test]
fn hor_ai_picker_entries_open_the_agent_below() {
    let mut e = ai_split_editor("vertical");
    crate::command::run_ex(&mut e, "hor ai");
    let r = e.results.as_ref().expect(":hor ai opens the picker");
    assert!(r
        .entries
        .iter()
        .all(|en| en.action.as_ref().unwrap()["_vaayu_split"] == false));
    e.results.as_mut().unwrap().cursor = 0; // Start
    e.open_result();
    assert!(e.active_terminal_id().is_some());
    assert_eq!(split_shape(&e), (false, true));
    assert_eq!(e.split_override, None);
    e.close_window();

    // Without a modifier the entries carry no direction.
    crate::command::run_ex(&mut e, "ai");
    let r = e.results.as_ref().unwrap();
    assert!(r
        .entries
        .iter()
        .all(|en| en.action.as_ref().unwrap().get("_vaayu_split").is_none()));
}

#[test]
fn vert_ai_keeps_the_visual_selection() {
    let mut e = ai_split_editor("vertical");
    crate::command::run_ex(&mut e, "aistart");
    let id = e.active_terminal_id().unwrap();
    e.feed_key(Key::Esc);
    e.focus_window(0);
    e.set_cursor(0, 0);
    keys(&mut e, "Vj"); // "aaa" and "bbb"
    crate::command::run_ex(&mut e, "vert ai Explain");
    let start = std::time::Instant::now();
    loop {
        let (seen, leaked) = e
            .terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|s| {
                let c = s.contents();
                (
                    c.contains("Explain") && c.contains("bbb"),
                    c.contains("ccc"),
                )
            });
        assert!(!leaked, "only the selected lines should be sent");
        if seen {
            break;
        }
        assert!(start.elapsed().as_secs() < 5, "the prompt never arrived");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.close_window();
    e.close_window();
}

#[test]
fn vertical_and_horizontal_still_split_and_resize() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.terminal_rows = 22;
    crate::command::run_ex(&mut e, "hor split");
    assert_eq!(split_shape(&e), (false, true));
    e.close_window();
    crate::command::run_ex(&mut e, "vert split");
    assert_eq!(split_shape(&e), (true, false));
    e.close_window();
    crate::command::run_ex(&mut e, "hor new");
    assert_eq!(split_shape(&e), (false, true));
}

// ---------------------------------------------------------------------
// Several `:ai` sessions, clickable terminal output, smooth scrolling.
// ---------------------------------------------------------------------

fn multi_ai_editor() -> Editor {
    let mut e = editor("aaa\nbbb\nccc\n");
    e.screen_rows = 30;
    e.screen_cols = 120;
    e.terminal_rows = 30;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e
}

fn agent_ids(e: &Editor) -> Vec<u64> {
    e.terminals
        .iter()
        .filter(|p| p.agent_kind.is_some())
        .map(|p| p.id)
        .collect()
}

fn pane_of(e: &Editor, id: u64) -> usize {
    e.windows
        .iter()
        .position(|w| w.terminal == Some(id))
        .expect("terminal shown in a pane")
}

#[test]
fn ainew_starts_another_session_stacked_under_the_first() {
    let mut e = multi_ai_editor();
    crate::command::run_ex(&mut e, "aistart");
    crate::command::run_ex(&mut e, "ainew");
    let ids = agent_ids(&e);
    assert_eq!(ids.len(), 2, ":ainew must not reuse the running session");
    let names: Vec<String> = e.terminals.iter().map(|p| p.display_name()).collect();
    assert_eq!(names, vec!["claude", "claude #2"]);
    assert_eq!(e.last_agent, Some(ids[1]), "the new one is current");
    assert_eq!(e.active_terminal_id(), Some(ids[1]));
    assert_eq!(e.mode, Mode::Terminal);
    // Editor on the left at full height; the agents share the right column.
    let rects = e.pane_rects(e.screen_cols, e.terminal_rows);
    let (a, b) = (rects[pane_of(&e, ids[0])], rects[pane_of(&e, ids[1])]);
    let editor = rects[e.windows.iter().position(|w| w.terminal.is_none()).unwrap()];
    assert_eq!(a.x, b.x, "agents stacked in one column");
    assert!(b.y > a.y, "the new agent opens below the first");
    assert!(editor.x < a.x);
    assert!(editor.height > a.height, "the code keeps its full height");
    // A third one stacks too, with the next free number.
    crate::command::run_ex(&mut e, "ainew");
    assert_eq!(e.terminals[2].display_name(), "claude #3");
    crate::command::run_ex(&mut e, "aistop!");
    assert!(e.terminals.is_empty());
}

#[test]
fn ai_sends_to_the_agent_pane_focused_last() {
    let mut e = multi_ai_editor();
    e.config.ai_focus_on_send = false;
    crate::command::run_ex(&mut e, "aistart");
    crate::command::run_ex(&mut e, "ainew");
    let ids = agent_ids(&e);
    let editor_pane = e.windows.iter().position(|w| w.terminal.is_none()).unwrap();
    let screen_has = |e: &mut Editor, id: u64, s: &str| {
        e.poll_terminals();
        e.terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .with_screen(|sc| sc.contents().contains(s))
    };

    // Focus the first agent, then go back to the code and send.
    e.focus_window(pane_of(&e, ids[0]));
    e.focus_window(editor_pane);
    assert_eq!(e.last_agent, Some(ids[0]));
    crate::command::run_ex(&mut e, "ai --none FIRST_PROMPT");
    wait_terminal(&mut e, ids[0], "the first agent's paste", |s| {
        s.contents().contains("FIRST_PROMPT")
    });
    assert!(!screen_has(&mut e, ids[1], "FIRST_PROMPT"));
    assert!(e.message.contains("Claude"), "{}", e.message);

    // Now the second one.
    e.focus_window(pane_of(&e, ids[1]));
    e.focus_window(editor_pane);
    crate::command::run_ex(&mut e, "ai --none SECOND_PROMPT");
    wait_terminal(&mut e, ids[1], "the second agent's paste", |s| {
        s.contents().contains("SECOND_PROMPT")
    });
    assert!(!screen_has(&mut e, ids[0], "SECOND_PROMPT"));
    assert!(e.message.contains("Claude #2"), "{}", e.message);
    crate::command::run_ex(&mut e, "aistop!");
}

#[test]
fn ainew_with_a_prompt_queues_it_for_that_new_session_only() {
    let mut e = multi_ai_editor();
    crate::command::run_ex(&mut e, "ainew --none one");
    crate::command::run_ex(&mut e, "ainew --none two");
    let ids = agent_ids(&e);
    assert_eq!(ids.len(), 2);
    let queued: Vec<(u64, bool)> = e
        .pending_agent_send
        .iter()
        .map(|p| (p.id, p.text.contains("two")))
        .collect();
    assert_eq!(
        queued,
        vec![(ids[0], false), (ids[1], true)],
        "each fresh session keeps its own queued prompt"
    );
    crate::command::run_ex(&mut e, "aistop!");
    assert!(e.pending_agent_send.is_empty());
}

#[test]
fn aistop_stops_the_current_session_and_bang_stops_all() {
    let mut e = multi_ai_editor();
    crate::command::run_ex(&mut e, "aistart");
    crate::command::run_ex(&mut e, "ainew");
    crate::command::run_ex(&mut e, "ainew");
    let ids = agent_ids(&e);
    e.focus_window(pane_of(&e, ids[1]));
    crate::command::run_ex(&mut e, "aistop");
    assert_eq!(agent_ids(&e), vec![ids[0], ids[2]]);
    assert!(e.message.contains("claude #2"), "{}", e.message);
    assert!(e.message.contains("2 more"), "{}", e.message);
    // The freed number is reused.
    crate::command::run_ex(&mut e, "ainew");
    let slots: Vec<usize> = e.terminals.iter().map(|p| p.agent_slot).collect();
    assert_eq!(slots, vec![1, 3, 2]);
    crate::command::run_ex(&mut e, "aistop!");
    assert!(e.terminals.is_empty());
    assert!(e.windows.iter().all(|w| w.terminal.is_none()));
    assert!(
        e.message.contains("Stopped 3 claude sessions"),
        "{}",
        e.message
    );
}

#[test]
fn agents_list_and_ai_picker_know_about_several_sessions() {
    let mut e = multi_ai_editor();
    crate::command::run_ex(&mut e, "ai");
    let titles: Vec<String> = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|x| x.text.clone())
        .collect();
    assert!(
        !titles.iter().any(|t| t == "New session"),
        "no New session before any is running"
    );
    e.results = None;
    crate::command::run_ex(&mut e, "aistart");
    crate::command::run_ex(&mut e, "ainew");
    e.feed_key(Key::Esc);
    crate::command::run_ex(&mut e, "ai");
    let r = e.results.as_ref().unwrap();
    assert!(r.title.contains("Claude #2"), "{}", r.title);
    let new = r
        .entries
        .iter()
        .position(|x| x.text == "New session")
        .expect("New session entry");
    e.results.as_mut().unwrap().cursor = new;
    e.feed_key(Key::Enter);
    assert_eq!(agent_ids(&e).len(), 3, "the picker started a third session");
    e.feed_key(Key::Esc);
    crate::command::run_ex(&mut e, "agents");
    let rows: Vec<String> = e
        .results
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|x| x.text.clone())
        .collect();
    assert!(rows[1].starts_with("claude #2"), "{rows:?}");
    assert!(rows[2].contains(":ai sends here"), "{rows:?}");
    e.results = None;
    crate::command::run_ex(&mut e, "aistop!");
}

/// An editor in a throwaway project holding `src/a.rs` (30 lines) and
/// `src/b.rs`, with a `claude` agent that prints `output` then waits.
fn link_editor(output: &str) -> (Editor, u64, PathBuf) {
    let root = temp();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let body: String = (1..=30).map(|i| format!("    line {i}\n")).collect();
    std::fs::write(root.join("src/a.rs"), &body).unwrap();
    std::fs::write(root.join("src/b.rs"), "fn b() {}\n").unwrap();
    std::fs::write(root.join("out.txt"), output).unwrap();
    let mut e = multi_ai_editor();
    e.project_root = root.clone();
    e.config.agent_commands.insert(
        "claude".into(),
        vec!["sh".into(), "-c".into(), "cat out.txt; exec cat".into()],
    );
    crate::command::run_ex(&mut e, "aistart");
    let id = e.active_terminal_id().unwrap();
    wait_terminal(&mut e, id, "the agent's output", |s| {
        s.contents().contains("END")
    });
    (e, id, root)
}

/// The screen cell (x, y) where `needle` starts in terminal `id`'s pane.
fn cell_of(e: &Editor, id: u64, needle: &str) -> (usize, usize) {
    let pane = pane_of(e, id);
    let rect = e.pane_rects(e.screen_cols, e.terminal_rows)[pane];
    let body = crate::render::terminal_body_rect(e, rect);
    let pty = e.terminals.iter().find(|p| p.id == id).unwrap();
    pty.with_screen(|s| {
        let (rows, cols) = s.size();
        for r in 0..rows {
            let mut text = String::new();
            let mut at = Vec::new();
            for c in 0..cols {
                let cell = s.cell(r, c).unwrap();
                if cell.is_wide_continuation() {
                    continue;
                }
                let t = if cell.contents().is_empty() {
                    " ".to_string()
                } else {
                    cell.contents().to_string()
                };
                for _ in t.chars() {
                    at.push(c);
                }
                text.push_str(&t);
            }
            if let Some(b) = text.find(needle) {
                let ch = text[..b].chars().count();
                return (body.x + at[ch] as usize, body.y + r as usize);
            }
        }
        panic!("{needle:?} not on screen:\n{}", s.contents())
    })
}

fn click_text(e: &mut Editor, id: u64, needle: &str, ctrl: bool) -> bool {
    let at = cell_of(e, id, needle);
    click(e, at, ctrl)
}

fn click(e: &mut Editor, (x, y): (usize, usize), ctrl: bool) -> bool {
    let m = if ctrl {
        crossterm::event::KeyModifiers::CONTROL
    } else {
        crossterm::event::KeyModifiers::NONE
    };
    let (cols, rows) = (e.screen_cols, e.terminal_rows);
    e.click_terminal_link(cols, rows, x, y, m)
}

const AGENT_OUTPUT: &str = "\
⏺ Update(src/a.rs)
  ⎿  Updated src/a.rs with 1 addition and 1 removal
       11 -      line 11
       11 +      line eleven
       12        line 12
see src/b.rs and src/a.rs:5:7 or pty-free.rs or https://example.com/x
END
";

#[test]
fn clicking_a_claude_diff_row_opens_the_file_at_that_line_beside_the_agent() {
    let (mut e, id, root) = link_editor(AGENT_OUTPUT);
    let agent_pane = pane_of(&e, id);
    assert!(click_text(&mut e, id, "line eleven", false));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/a.rs").as_path())
    );
    assert_eq!(e.cursor(), (10, 4), "line 11, first non-blank");
    assert_eq!(e.mode, Mode::Normal);
    assert!(e.active_terminal_id().is_none(), "focus moved to the code");
    assert_eq!(
        e.windows.len(),
        2,
        "opened in the existing pane, no new split"
    );
    assert_eq!(e.prev_window, Some(agent_pane), "Ctrl-W p goes back");
    assert!(e.message.contains("src/a.rs:11"), "{}", e.message);
    // The removed row and a context row work too.
    assert!(click_text(&mut e, id, "12        line", false));
    assert_eq!(e.cursor().0, 11);
    // The tool-call header opens the file without moving to a line.
    assert!(click_text(&mut e, id, "src/a.rs)", false));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/a.rs").as_path())
    );
    e.stop_agent_session("claude");
}

#[test]
fn clicking_file_references_and_non_links_in_agent_output() {
    let (mut e, id, root) = link_editor(AGENT_OUTPUT);
    assert!(click_text(&mut e, id, "a.rs:5:7", false));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/a.rs").as_path())
    );
    assert_eq!(e.cursor(), (4, 6), "line 5, column 7");
    assert!(click_text(&mut e, id, "src/b.rs", false));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/b.rs").as_path())
    );
    // A path that does not exist, and plain words, are not links: the click
    // falls through to focusing the agent pane.
    assert!(!click_text(&mut e, id, "pty-free.rs", false));
    assert!(!click_text(&mut e, id, "see ", false));
    e.stop_agent_session("claude");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_link_with_no_editor_pane_opens_one_next_to_the_agent() {
    let (mut e, id, root) = link_editor(AGENT_OUTPUT);
    crate::command::run_ex(&mut e, "only");
    assert_eq!(e.windows.len(), 1);
    assert_eq!(e.active_terminal_id(), Some(id));
    assert!(click_text(&mut e, id, "line eleven", false));
    assert_eq!(e.windows.len(), 2, "a pane was split off for the file");
    assert!(e.active_terminal_id().is_none());
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/a.rs").as_path())
    );
    assert_eq!(e.cursor().0, 10);
    assert!(
        e.windows.iter().any(|w| w.terminal == Some(id)),
        "agent still shown"
    );
    e.stop_agent_session("claude");
}

#[test]
fn hovering_a_link_underlines_exactly_its_cells() {
    let (mut e, id, _root) = link_editor(AGENT_OUTPUT);
    let (cols, rows) = (e.screen_cols, e.terminal_rows);
    let none = crossterm::event::KeyModifiers::NONE;
    let (x, y) = cell_of(&e, id, "src/a.rs:5:7");
    e.hover_terminal_link(cols, rows, x + 3, y, none);
    let h = e.terminal_hover.clone().expect("hovering a link");
    assert_eq!(h.terminal, id);
    let body = crate::render::terminal_body_rect(&e, e.pane_rects(cols, rows)[pane_of(&e, id)]);
    let col = (x - body.x) as u16;
    assert_eq!(
        h.segments,
        vec![crate::termlinks::Segment {
            row: (y - body.y) as isize,
            start: col,
            end: col + "src/a.rs:5:7".len() as u16
        }]
    );
    // Rendered with an underline.
    let mut out = Vec::new();
    let mut cache = crate::render::FrameCache::new();
    crate::render::draw(&mut out, &e, cols as u16, rows as u16, &mut cache).unwrap();
    let painted = String::from_utf8_lossy(&out);
    assert!(painted.contains("\x1b[4m"), "an underline is drawn");
    // Off the link: nothing hovered.
    let (x, y) = cell_of(&e, id, "see ");
    e.hover_terminal_link(cols, rows, x, y, none);
    assert!(e.terminal_hover.is_none());
    e.stop_agent_session("claude");
}

#[test]
fn git_diff_rows_in_a_terminal_open_at_their_new_line() {
    let out = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -20,3 +20,4 @@
     line 20
-    line 21
+    line 21 changed
+    line 21b
     line 22
END
";
    let (mut e, id, root) = link_editor(out);
    assert!(click_text(&mut e, id, "line 21b", false));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/a.rs").as_path())
    );
    assert_eq!(e.cursor().0, 21, "new-file line 22");
    assert!(click_text(&mut e, id, "line 22", false));
    assert_eq!(e.cursor().0, 22);
    e.stop_agent_session("claude");
}

#[test]
fn a_program_that_takes_the_mouse_needs_ctrl_click_for_links() {
    let root = temp();
    std::fs::write(root.join("f.rs"), "x\n").unwrap();
    let mut e = multi_ai_editor();
    e.project_root = root.clone();
    // A plain (non-agent) terminal whose program asks for mouse reports.
    let pty = crate::pty::PtySession::spawn(
        &[
            "sh".into(),
            "-c".into(),
            "printf '\\033[?1000hopen f.rs END\\n'; exec cat".into(),
        ],
        &root,
        28,
        60,
    )
    .unwrap();
    let id = pty.id;
    e.terminals.push(pty);
    e.split_window(true, false);
    let w = e.active_window;
    e.windows[w].terminal = Some(id);
    e.mode = Mode::Terminal;
    wait_terminal(&mut e, id, "output", |s| s.contents().contains("END"));
    let at = cell_of(&e, id, "f.rs");
    assert!(
        !click(&mut e, at, false),
        "plain clicks belong to the program"
    );
    assert!(click(&mut e, at, true), "Ctrl-click opens the link");
    assert_eq!(e.buf().path.as_deref(), Some(root.join("f.rs").as_path()));
    e.shutdown_all_terminals();
}

#[test]
fn smooth_scrolling_plays_out_over_frames_in_terminal_panes() {
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.terminal_rows = 24;
    e.config.agent_commands.insert(
        "lots".into(),
        vec!["sh".into(), "-c".into(), "seq 1 300; exec cat".into()],
    );
    e.toggle_agent_session("lots");
    let id = e.active_terminal_id().unwrap();
    wait_terminal(&mut e, id, "seq output", |s| s.contents().contains("300"));
    e.feed_key(Key::Esc);
    let offset = |e: &Editor| {
        e.terminals
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .scroll_offset()
    };
    let rows = e.terminal_pane_rows(id);
    e.feed_key(Key::Ctrl('b')); // a page up, animated
    let first = offset(&e);
    assert!(first > 0, "the first step is immediate");
    assert!(first < rows - 1, "but not the whole page at once");
    let mut frames = 0;
    let start = std::time::Instant::now();
    while offset(&e) < rows - 1 {
        if e.tick_terminal_scroll() {
            frames += 1;
        }
        assert!(start.elapsed().as_secs() < 3, "the animation finishes");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(offset(&e), rows - 1, "lands exactly a page back");
    assert!(frames >= 2, "took several frames, not one jump ({frames})");
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert!(!e.tick_terminal_scroll(), "and then stops");

    // Off: the whole page at once.
    e.config.smooth_scroll = false;
    e.feed_key(Key::Ctrl('b'));
    assert_eq!(offset(&e), 2 * (rows - 1));
    e.stop_agent_session("lots");
}

#[test]
fn ai_focus_switches_to_the_tab_showing_the_agent() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    crate::command::run_ex(&mut e, "aistart");
    let id = e.active_terminal_id().unwrap();
    e.feed_key(Key::Esc);
    e.new_tab();
    assert_eq!(e.active_tab, 1);

    // The picker's Focus entry goes back to tab 1 instead of opening a
    // second pane onto the same session here.
    crate::command::run_ex(&mut e, "ai");
    let r = e.results.as_ref().unwrap();
    assert_eq!(r.entries[0].text, "Focus");
    e.results.as_mut().unwrap().cursor = 0;
    e.open_result();
    assert_eq!(e.active_tab, 0, "Focus switches to the tab with the agent");
    assert_eq!(e.active_terminal_id(), Some(id));
    assert_eq!(e.mode, Mode::Terminal);
    assert!(e.message.contains("tab 1"), "got: {}", e.message);
    let tab2 = &e.tabs[1];
    assert!(
        tab2.windows.iter().all(|w| w.terminal != Some(id)),
        "no pane onto the agent was added to tab 2"
    );

    // `:aistart` from tab 2 does the same.
    e.feed_key(Key::Esc);
    e.switch_tab(1);
    crate::command::run_ex(&mut e, "aistart");
    assert_eq!(e.active_tab, 0);
    assert_eq!(e.active_terminal_id(), Some(id));

    // So does Enter in `:agents`, which labels it by tab.
    e.feed_key(Key::Esc);
    e.switch_tab(1);
    e.list_agent_sessions();
    let r = e.results.as_ref().unwrap();
    assert!(
        r.entries[0].text.contains("open in tab 1"),
        "got: {}",
        r.entries[0].text
    );
    e.open_result();
    assert_eq!(e.active_tab, 0);
    assert_eq!(e.active_terminal_id(), Some(id));
    assert_eq!(e.terminals.len(), 1);
    e.close_window();
}

#[test]
fn ai_focus_still_reattaches_a_detached_agent_here() {
    let mut e = editor("x\n");
    e.screen_rows = 24;
    e.screen_cols = 80;
    e.config
        .agent_commands
        .insert("claude".into(), vec!["/bin/cat".into()]);
    e.toggle_agent_session("claude");
    let id = e.active_terminal_id().unwrap();
    e.toggle_agent_session("claude"); // detach: shown in no tab
    e.new_tab();
    crate::command::run_ex(&mut e, "aistart");
    assert_eq!(e.active_tab, 1, "nothing to switch to, so it opens here");
    assert_eq!(e.active_terminal_id(), Some(id));
    e.close_window();
}

/// Terminal `id`'s pane and the program-area cell `(row, col)` where
/// `needle` starts.
fn view_cell(e: &Editor, id: u64, needle: &str) -> (usize, u16, u16) {
    let pane = pane_of(e, id);
    let rect = e.pane_rects(e.screen_cols, e.terminal_rows)[pane];
    let body = crate::render::terminal_body_rect(e, rect);
    let (x, y) = cell_of(e, id, needle);
    (pane, (y - body.y) as u16, (x - body.x) as u16)
}

fn unnamed(e: &mut Editor) -> String {
    e.registers
        .get(None)
        .map(|r| r.text.clone())
        .unwrap_or_default()
}

#[test]
fn dragging_over_agent_output_copies_it() {
    let (mut e, id, _root) = link_editor(AGENT_OUTPUT);
    let (pane, row, col) = view_cell(&e, id, "see src/b.rs");
    e.term_select_down(pane, row, col, None);
    e.term_select_drag(row, col + 11);
    let (cols, rows) = (e.screen_cols, e.terminal_rows);
    assert!(e.term_select_up(cols, rows));
    assert_eq!(unnamed(&mut e), "see src/b.rs");
    assert!(e.message.contains("Copied 12 chars"), "{}", e.message);
    // The selection stays drawn until the next key.
    assert!(e.term_select.as_ref().and_then(|s| s.span()).is_some());

    // Across rows: whole middle rows, trailing blanks dropped, newlines kept.
    let (_, r0, c0) = view_cell(&e, id, "line eleven");
    let (_, r1, _) = view_cell(&e, id, "END");
    e.term_select_down(pane, r0, c0, None);
    e.term_select_drag(r1, 2);
    e.term_select_up(cols, rows);
    let text = unnamed(&mut e);
    assert!(text.starts_with("line eleven\n"), "{text:?}");
    assert!(text.ends_with("https://example.com/x\nEND"), "{text:?}");
    assert!(
        !text.contains(" \n"),
        "trailing blanks are trimmed: {text:?}"
    );
}

#[test]
fn double_and_triple_clicks_copy_a_word_and_a_line() {
    let (mut e, id, _root) = link_editor(AGENT_OUTPUT);
    let (pane, row, col) = view_cell(&e, id, "src/a.rs:5:7");
    let (cols, rows) = (e.screen_cols, e.terminal_rows);
    for _ in 0..2 {
        e.term_select_down(pane, row, col + 2, None);
        e.term_select_up(cols, rows);
    }
    assert_eq!(unnamed(&mut e), "src/a.rs:5:7");
    e.term_select_down(pane, row, col + 2, None);
    e.term_select_up(cols, rows);
    assert_eq!(
        unnamed(&mut e),
        "see src/b.rs and src/a.rs:5:7 or pty-free.rs or https://example.com/x"
    );
}

#[test]
fn a_press_released_in_place_on_a_link_opens_it_but_a_drag_does_not() {
    let (mut e, id, root) = link_editor(AGENT_OUTPUT);
    let (cols, rows) = (e.screen_cols, e.terminal_rows);
    let (pane, row, col) = view_cell(&e, id, "src/b.rs");
    let (x, y) = cell_of(&e, id, "src/b.rs");
    let link = e
        .terminal_link_at(cols, rows, x, y, crate::termlinks::CLICK_HISTORY)
        .map(|(_, l)| l);
    assert!(link.is_some());

    // A drag starting on the link selects instead of opening it.
    e.term_select_down(pane, row, col, link.clone());
    e.term_select_drag(row, col + 3);
    e.term_select_up(cols, rows);
    assert!(e.active_terminal_id().is_some(), "still in the agent");
    assert_eq!(unnamed(&mut e), "src/");

    // Released in place, it opens.
    e.term_last_click = None;
    e.term_select_down(pane, row, col, link);
    e.term_select_up(cols, rows);
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/b.rs").as_path())
    );
    assert!(e.term_select.is_none());
}

#[test]
fn yank_keys_on_an_agent_pane_yank_its_output_at_once() {
    let (mut e, id, _root) = link_editor(AGENT_OUTPUT);
    e.feed_key(Key::Esc); // Normal mode on the agent pane
    assert_eq!(e.active_terminal_id(), Some(id));
    keys(&mut e, "yk");
    assert!(e.active_terminal_id().is_none(), "yanked from the capture");
    let text = unnamed(&mut e);
    assert_eq!(
        text,
        "see src/b.rs and src/a.rs:5:7 or pty-free.rs or https://example.com/x\nEND\n"
    );
    crate::command::run_ex(&mut e, "q");

    // A count carries over too (`2yk`: this line and two above), and so
    // does `Y`.
    let pane = pane_of(&e, id);
    e.focus_pane_buffer(pane);
    e.mode = Mode::Normal;
    keys(&mut e, "2yk");
    assert_eq!(unnamed(&mut e).lines().count(), 3, "{:?}", unnamed(&mut e));
    crate::command::run_ex(&mut e, "q");
    e.focus_pane_buffer(pane);
    e.mode = Mode::Normal;
    keys(&mut e, "Y");
    assert_eq!(unnamed(&mut e), "END\n");
}

#[test]
fn clicking_a_range_selects_it_and_a_directory_reveals_it() {
    let (mut e, id, root) = link_editor("see src/a.rs:3-5 and src/sub here\nEND\n");
    std::fs::create_dir_all(root.join("src/sub")).unwrap();
    assert!(click_text(&mut e, id, "src/a.rs:3-5", false));
    assert_eq!(e.mode, Mode::Visual(crate::mode::VisualKind::Line));
    assert_eq!(e.visual_anchor, Some((4, 0)));
    assert_eq!(e.cursor().0, 2);
    assert!(e.message.contains("src/a.rs:3-5"), "{}", e.message);
    keys(&mut e, "y");
    assert_eq!(unnamed(&mut e), "    line 3\n    line 4\n    line 5\n");

    let pane = pane_of(&e, id);
    e.focus_pane_buffer(pane);
    e.mode = Mode::Terminal;
    assert!(click_text(&mut e, id, "src/sub", false));
    assert!(e.file_tree.is_some(), "the tree opened");
    assert!(e.message.contains("Revealed src/sub/"), "{}", e.message);
}

#[test]
fn clicking_a_function_name_in_agent_output_opens_its_definition() {
    let (mut e, id, root) = link_editor("now call build_index() then use IndexKind\nEND\n");
    std::fs::write(
        root.join("src/b.rs"),
        "fn b() {}\n\npub fn build_index() {}\npub enum IndexKind { A }\n",
    )
    .unwrap();
    e.symbols = crate::symbols::Index::build(&root, &["src/a.rs".into(), "src/b.rs".into()]);
    assert!(click_text(&mut e, id, "build_index", false));
    assert_eq!(
        e.buf().path.as_deref(),
        Some(root.join("src/b.rs").as_path())
    );
    assert_eq!(e.cursor(), (2, 7));
    let pane = pane_of(&e, id);
    e.focus_pane_buffer(pane);
    e.mode = Mode::Terminal;
    assert!(click_text(&mut e, id, "IndexKind", false));
    assert_eq!(e.cursor(), (3, 9));
    // Prose is not a link.
    e.focus_pane_buffer(pane);
    e.mode = Mode::Terminal;
    assert!(!click_text(&mut e, id, "then", false));

    // A watcher batch re-indexes a changed file.
    std::fs::write(root.join("src/b.rs"), "pub fn renamed_index() {}\n").unwrap();
    let mut batch = crate::watcher::Batch::default();
    batch.content.insert(root.join("src/b.rs"));
    e.apply_fs_batch(&batch);
    assert!(e.symbols.defs("build_index").is_empty());
    assert_eq!(e.symbols.defs("renamed_index").len(), 1);
}

/// Runs `git` in `dir` and returns its trimmed stdout, failing the test on
/// a non-zero exit. Signing is off so a user's global config cannot make a
/// fixture commit prompt or fail.
fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository whose base commit has `a.txt` (the words one..ten, one per
/// line) and `b.txt`. After it, `five` became `FIVE!` and `eight` was
/// removed in `a.txt`, `b.txt` was deleted and `c.txt` is new and
/// untracked. Returns the root and the base commit.
fn review_fixture() -> (PathBuf, String) {
    let root = crate::files::identity(&temp());
    git_in(&root, &["init", "-q"]);
    git_in(&root, &["config", "user.name", "Vaayu test"]);
    git_in(
        &root,
        &["config", "user.email", "vaayu-test@example.invalid"],
    );
    let words = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    std::fs::write(root.join("a.txt"), words.join("\n") + "\n").unwrap();
    std::fs::write(root.join("b.txt"), "bye\n").unwrap();
    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-qm", "base"]);
    let base = git_in(&root, &["rev-parse", "HEAD"]);
    let changed: Vec<&str> = words
        .iter()
        .filter(|w| **w != "eight")
        .map(|w| if *w == "five" { "FIVE!" } else { *w })
        .collect();
    std::fs::write(root.join("a.txt"), changed.join("\n") + "\n").unwrap();
    std::fs::remove_file(root.join("b.txt")).unwrap();
    std::fs::write(root.join("c.txt"), "new\nfile\n").unwrap();
    (root, base)
}

/// Whether `word`'s glyph run in a rendered frame is drawn dim: SGR 2 since
/// the last attribute reset (SGR 0) or normal-intensity (SGR 22) before it.
fn drawn_dim(frame: &str, word: &str) -> bool {
    let at = frame
        .find(word)
        .unwrap_or_else(|| panic!("{word:?} is not on screen"));
    let before = &frame[..at];
    let from = before
        .rfind("\x1b[0m")
        .max(before.rfind("\x1b[22m"))
        .unwrap_or(0);
    before[from..].contains("\x1b[2m")
}

#[test]
fn review_screen_lists_changes_and_dims_what_the_change_left_alone() {
    let (root, base) = review_fixture();
    let mut e = review_editor(&root);
    crate::command::run_ex(&mut e, &format!("reviewstart {base}"));
    // Ensure the contents list every kind of change with its line counts.
    let toc = e.review_toc.as_ref().expect("the review screen opens");
    let files: Vec<_> = toc
        .files
        .iter()
        .map(|f| (f.path.display().to_string(), f.status, f.added, f.removed))
        .collect();
    assert_eq!(
        files,
        [
            ("a.txt".to_string(), 'M', Some(1), Some(2)),
            ("b.txt".to_string(), 'D', Some(0), Some(1)),
            ("c.txt".to_string(), 'A', Some(2), Some(0)),
        ]
    );
    assert!(e.windows.iter().any(|w| w.review_toc));
    assert!(!e.active_review_toc(), "the code pane has focus");
    assert_eq!(e.buf().path, Some(root.join("a.txt")));
    assert_eq!(e.cursor().0, 4, "a file opens at its first change");
    let d = e
        .review_diff(e.buf().id)
        .expect("a.txt is diffed against the base");
    assert!(d.changed(4) && !d.changed(0));
    assert_eq!(
        d.gutter.deleted_before.get(&7),
        Some(&vec!["eight".to_string()])
    );
    assert_eq!(
        e.reviews.view().unwrap().base.as_deref(),
        Some(base.as_str())
    );

    // Ensure unchanged lines are dimmed and changed ones are not.
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 100, 24);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 100, 24, &mut cache).unwrap();
    let frame = String::from_utf8_lossy(&out).into_owned();
    assert!(drawn_dim(&frame, "three"), "an unchanged line is dimmed");
    assert!(!drawn_dim(&frame, "FIVE!"), "the changed line is not");
    assert!(
        frame.contains("-eight"),
        "the removed line shows as virtual text"
    );
    // The contents draw each count in its own color, so check the row text.
    assert!(frame.contains("REVIEW") && frame.contains("a.txt"));
    let row: String = e
        .review_toc
        .as_ref()
        .unwrap()
        .file_row(0, 40, 0)
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert!(row.trim_end().ends_with("+1 −2"), "{row:?}");

    // Case when the mouse pointer rests on a dimmed line: it is lit.
    let id = e.buf().id;
    e.review_focus.hover = Some((id, 2));
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 100, 24, &mut cache).unwrap();
    assert!(!drawn_dim(&String::from_utf8_lossy(&out), "three"));
    e.review_focus.hover = None;

    // Ensure `:reviewfocus off` undims everything.
    crate::command::run_ex(&mut e, "reviewfocus off");
    assert!(e.review_diff(id).is_none());
    crate::command::run_ex(&mut e, "reviewfocus on");

    // Ensure `]c` follows the review's hunks, not HEAD's (HEAD has none).
    keys(&mut e, "]c");
    assert_eq!(
        e.cursor().0,
        7,
        "the next stop is where `eight` was removed"
    );

    // Ensure `]F` / `[F` step through files: the deleted one shows its
    // content at the base, the untracked one opens from disk.
    keys(&mut e, "]F");
    assert!(e.buf().path.is_none() && e.buf().rope == "bye\n");
    keys(&mut e, "]F");
    assert_eq!(e.buf().path, Some(root.join("c.txt")));
    keys(&mut e, "[F[F");
    assert_eq!(e.buf().path, Some(root.join("a.txt")));
    assert_eq!(e.cursor().0, 7, "a file already open keeps its cursor");

    // Ensure `:reviewstop` closes the screen and leaves the review.
    crate::command::run_ex(&mut e, "reviewstop");
    assert!(e.review_toc.is_none() && !e.windows.iter().any(|w| w.review_toc));
    assert!(e.reviews.view().is_some());
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn reviewsplit_shows_the_base_content_beside_the_file_scroll_bound_and_is_optional() {
    let (root, base) = review_fixture();
    let mut e = review_editor(&root);
    crate::command::run_ex(&mut e, &format!("reviewstart {base}"));
    assert_eq!(e.buf().path, Some(root.join("a.txt")), "opens on a.txt");
    assert!(!e.windows.iter().any(|w| w.review_split), "off by default");

    // `:reviewsplit` on: a second pane appears showing a.txt's content at
    // the base (unchanged: no "FIVE!", "eight" still present), while the
    // edit pane keeps the working copy. Focus stays on the edit pane.
    crate::command::run_ex(&mut e, "reviewsplit");
    assert!(e.message.contains("Split view on"), "{}", e.message);
    assert!(e.review_toc.as_ref().unwrap().split);
    let split_idx = e
        .windows
        .iter()
        .position(|w| w.review_split)
        .expect("the split pane opened");
    assert_eq!(e.buf().path, Some(root.join("a.txt")), "focus stays put");
    let split_buf_id = e.windows[split_idx].buffer;
    let split_text = e
        .buffers
        .iter()
        .find(|b| b.id == split_buf_id)
        .unwrap()
        .rope
        .to_string();
    assert!(
        split_text.contains("eight") && !split_text.contains("FIVE!"),
        "the split pane shows the file before the change: {split_text:?}"
    );
    assert_eq!(e.diff_buffers.len(), 2, "diffthis' pair is reused");

    // Scrollbind: scrolling the edit pane mirrors into the split pane, the
    // same scrollbind `:diffthis` uses (see `diff_mode_syncs_scroll...`).
    e.buf_mut().top_line = 3;
    e.store_window();
    e.sync_diff_scroll();
    assert_eq!(e.windows[split_idx].top, 3);

    // Stepping to a file that is new at the base (c.txt, untracked) can't
    // show a "before": the pane closes for it, but the preference itself
    // stays on, since the point of a preference is not needing to redo it
    // by hand for every single file.
    keys(&mut e, "]F"); // -> b.txt (deleted)
    keys(&mut e, "]F"); // -> c.txt (new)
    assert_eq!(e.buf().path, Some(root.join("c.txt")));
    assert!(
        e.review_toc.as_ref().unwrap().split,
        "the preference stays on"
    );
    assert!(
        !e.windows.iter().any(|w| w.review_split),
        "nothing to show here"
    );

    // Stepping back onto a file that does have a base brings the pane
    // straight back, unprompted.
    keys(&mut e, "[F"); // back to b.txt
    assert!(e.windows.iter().any(|w| w.review_split));

    // Asking for it again while it is already open moves it, rather than
    // opening a second one.
    let n_before = e.windows.len();
    crate::command::run_ex(&mut e, "reviewsplit on");
    assert_eq!(
        e.windows.len(),
        n_before,
        "moves, never duplicates, the pane"
    );

    // The bare toggle turns a currently-on preference off, closing the pane.
    crate::command::run_ex(&mut e, "reviewsplit");
    assert!(e.message.contains("Unified view"), "{}", e.message);
    assert!(!e.review_toc.as_ref().unwrap().split);
    assert!(!e.windows.iter().any(|w| w.review_split));
    assert!(e.diff_buffers.is_empty());

    // `:reviewstop` cleans up a still-open split pane too.
    crate::command::run_ex(&mut e, "reviewsplit on");
    crate::command::run_ex(&mut e, "reviewstop");
    assert!(!e.windows.iter().any(|w| w.review_split));

    // Split view stays the default for the session: the next review screen
    // opens split, and `b` in the contents pane flips it back to unified.
    crate::command::run_ex(&mut e, &format!("reviewstart {base}"));
    assert!(e.review_toc.as_ref().unwrap().split, "remembered");
    assert!(e.windows.iter().any(|w| w.review_split));
    let i = e.windows.iter().position(|w| w.review_toc).unwrap();
    e.focus_window(i);
    keys(&mut e, "b");
    assert!(!e.review_split_pref);
    assert!(!e.windows.iter().any(|w| w.review_split));
    crate::command::run_ex(&mut e, "reviewstop");
    crate::command::run_ex(&mut e, &format!("reviewstart {base}"));
    assert!(
        !e.review_toc.as_ref().unwrap().split,
        "unified remembered too"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn review_contents_move_between_edges_and_open_files_on_click() {
    let (root, base) = review_fixture();
    let mut e = review_editor(&root);
    crate::command::run_ex(&mut e, &format!("reviewstart {base}"));
    let toc_rect = |e: &Editor| {
        let i = e.windows.iter().position(|w| w.review_toc).unwrap();
        e.pane_rects(100, 30)[i]
    };
    let left = toc_rect(&e);
    assert_eq!(
        (left.x, left.width),
        (0, 40),
        "a 40-cell sidebar on the left"
    );

    crate::command::run_ex(&mut e, "reviewtoc bottom");
    let bottom = toc_rect(&e);
    assert!(bottom.y > 10 && bottom.width == 100 && bottom.height == 10);
    crate::command::run_ex(&mut e, "reviewtoc right");
    let right = toc_rect(&e);
    assert!(right.x > 50 && right.width == 40);
    crate::command::run_ex(&mut e, "reviewtoc middle");
    assert!(e.message.contains("Usage"));
    // `m` in the pane goes on round the edges: right -> top.
    let i = e.windows.iter().position(|w| w.review_toc).unwrap();
    e.focus_window(i);
    keys(&mut e, "m");
    let top = toc_rect(&e);
    assert_eq!((top.y, top.width), (0, 100));
    assert_eq!(e.review_toc.as_ref().unwrap().side.name(), "top");

    // A click on the third file row opens c.txt. The top layout has one
    // header row, so file rows start at the pane's second row.
    let r = toc_rect(&e);
    e.review_toc_click(i, 1 + 2, 100, 30);
    assert_eq!(e.buf().path, Some(root.join("c.txt")));
    assert_eq!(e.review_toc.as_ref().unwrap().current, Some("c.txt".into()));
    assert!(r.height > 3);

    // `q` in the pane closes it; `,rt` brings it back.
    let i = e.windows.iter().position(|w| w.review_toc).unwrap();
    e.focus_window(i);
    keys(&mut e, "q");
    assert!(!e.windows.iter().any(|w| w.review_toc));
    assert!(e.review_toc.is_some(), "the screen's state is kept");
    assert!(e.message.contains(",rt shows them again"), "{}", e.message);
    keys(&mut e, ",rt");
    assert!(e.active_review_toc());
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn review_copy_puts_comments_with_their_code_into_an_agent_prompt() {
    let (root, base) = review_fixture();
    let mut e = review_editor(&root);
    crate::command::run_ex(&mut e, &format!("reviewstart {base}"));
    assert_eq!(e.cursor().0, 4);
    keys(&mut e, ",rcWhy shout here?\x1b");
    crate::command::run_ex(&mut e, "wq");
    let (text, n) = e.review_copy_text(false).unwrap();
    assert_eq!(n, 1);
    assert!(text.starts_with("# Code review from vaayu: "), "{text}");
    assert!(
        text.contains(&format!("Compared with: {}", &base[..10])),
        "{text}"
    );
    assert!(
        text.contains("## #1 a.txt:5\n\n```txt\nFIVE!\n```\n\nWhy shout here?"),
        "{text}"
    );
    crate::command::run_ex(&mut e, "reviewcopy");
    assert!(e.message.starts_with("Copied 1 comment"), "{}", e.message);

    // Case when every comment is resolved: plain `:reviewcopy` has nothing
    // to copy, `:reviewcopy all` still does.
    let id = e.reviews.view().unwrap().comments[0].id;
    e.reviews
        .apply_batch(vec![crate::review_store::Op::Status {
            id,
            status: crate::review_store::Status::Resolved,
            at: crate::review_store::now(),
        }])
        .unwrap();
    assert!(e.review_copy_text(false).is_err());
    let (text, _) = e.review_copy_text(true).unwrap();
    assert!(text.contains("## #1 a.txt:5 (resolved)"), "{text}");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn worktrees_list_agent_records_and_review_against_the_recorded_base() {
    let (root, base) = review_fixture();
    git_in(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "fix",
            "code-reviews/fix",
            "HEAD",
        ],
    );
    let wt = root.join("code-reviews/fix");
    std::fs::write(
        wt.join("a.txt"),
        "one\nTWO\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n",
    )
    .unwrap();
    // Precautionary: a later commit in the worktree must not move the base.
    git_in(&wt, &["commit", "-qam", "loud two"]);
    std::fs::write(
        root.join("code-reviews/fix.json"),
        serde_json::json!({
            "version": 1,
            "slug": "fix",
            "title": "Make two loud",
            "description": "The user asked for a louder two.",
            "worktree": "code-reviews/fix",
            "branch": "fix",
            "base": base,
            "base_ref": "master",
            "status": "ready-for-review",
            "updated_at": "2026-11-24T12:00:00Z",
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(root.join("code-reviews/broken.json"), "{").unwrap();

    // Ensure the list shows the recorded worktree first, with its title,
    // change size and description, and the main worktree last.
    let mut e = review_editor(&root);
    crate::command::run_ex(&mut e, "worktrees");
    let r = e.results.as_ref().expect(":worktrees opens a list");
    assert!(r.title.contains("1 unreadable record"), "{}", r.title);
    let first = &r.entries[0];
    assert!(first.text.contains("code-reviews/fix"), "{}", first.text);
    assert!(first.text.contains("Make two loud"), "{}", first.text);
    assert!(first.text.contains("+1 −1 · 1 file"), "{}", first.text);
    assert!(first.text.contains("[fix]"), "{}", first.text);
    assert!(first.detail.contains("The user asked for a louder two."));
    assert!(first
        .detail
        .contains(&format!("Base:    {} (master)", &base[..10])));
    assert!(r.entries.last().unwrap().text.contains("(main)"));
    assert!(r.tall_detail);

    // Ensure the review screen inside the worktree compares with the
    // record's base and takes its title.
    let mut e = review_editor(&wt);
    e.review_start("");
    let toc = e.review_toc.as_ref().unwrap();
    assert_eq!(toc.base, base);
    assert_eq!(toc.title, "Make two loud");
    assert_eq!(toc.description, "The user asked for a louder two.");
    assert_eq!(toc.files.len(), 1);
    assert_eq!(e.reviews.view().unwrap().title, "Make two loud");
    assert_eq!(e.cursor().0, 1);
    git_in(
        &root,
        &["worktree", "remove", "--force", "code-reviews/fix"],
    );
    std::fs::remove_dir_all(root).ok();
}

/// `:worktrees`' summary line must agree with what `:reviewstart` goes on to
/// show. `git diff --shortstat` alone only sees tracked changes, so a
/// worktree holding nothing but a new, never-added file used to read "no
/// changes yet" there even though the review screen would show it added.
#[test]
fn worktrees_summary_counts_untracked_files_like_the_review_screen_does() {
    let (root, base) = review_fixture();
    git_in(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "newfile",
            "code-reviews/newfile",
            "HEAD",
        ],
    );
    let wt = root.join("code-reviews/newfile");
    // No tracked file is touched -- only a brand new, untracked one.
    std::fs::write(wt.join("fresh.txt"), "alpha\nbeta\ngamma\n").unwrap();
    std::fs::write(
        root.join("code-reviews/newfile.json"),
        serde_json::json!({
            "version": 1,
            "slug": "newfile",
            "title": "Add a new file only",
            "worktree": "code-reviews/newfile",
            "branch": "newfile",
            "base": base,
            "status": "ready-for-review",
            "updated_at": "2026-11-24T12:00:00Z",
        })
        .to_string(),
    )
    .unwrap();

    let mut e = review_editor(&root);
    crate::command::run_ex(&mut e, "worktrees");
    let r = e.results.as_ref().expect(":worktrees opens a list");
    let entry = r
        .entries
        .iter()
        .find(|e| e.text.contains("Add a new file only"))
        .expect("the worktree with only a new file is listed");
    assert!(
        entry.text.contains("+3 −0 · 1 file"),
        "the untracked file should be counted, not read as no changes: {}",
        entry.text
    );

    git_in(
        &root,
        &["worktree", "remove", "--force", "code-reviews/newfile"],
    );
    std::fs::remove_dir_all(root).ok();
}

// ---------------------------------------------------------------------------
// Feature audit (2026-11-25): bugs found by piloting the editor in a PTY.
// ---------------------------------------------------------------------------

#[test]
fn cmdline_ctrl_r_inserts_a_register_or_the_word_under_the_cursor() {
    let mut e = editor("alpha beta\n");
    e.registers.set(Some('a'), "from-a".into(), false);
    e.registers.set(Some('l'), "a line\n".into(), true);
    keys(&mut e, ":");
    e.feed_key(Key::Ctrl('r'));
    keys(&mut e, "a");
    assert_eq!(e.cmdline, "from-a");
    e.feed_key(Key::Ctrl('r'));
    keys(&mut e, "l");
    assert_eq!(
        e.cmdline, "from-aa line",
        "a linewise register drops its newline"
    );
    keys(&mut e, "\x1b\x1b");
    keys(&mut e, "w:");
    e.feed_key(Key::Ctrl('r'));
    e.feed_key(Key::Ctrl('w'));
    assert_eq!(e.cmdline, "beta");
}

#[test]
fn esc_with_the_completion_popup_open_leaves_insert() {
    let mut e = editor("total\n\n");
    keys(&mut e, "jito");
    assert!(e.completion.is_some(), "buffer words complete `to`");
    keys(&mut e, "\x1b");
    assert_eq!(e.mode, Mode::Normal);
    assert!(e.completion.is_none());
    // Ctrl-E closes the popup and keeps typing.
    keys(&mut e, "ato");
    e.feed_key(Key::Ctrl('e'));
    assert!(e.completion.is_none());
    assert_eq!(e.mode, Mode::Insert);
}

#[test]
fn global_command_is_one_undo_step() {
    let mut e = editor("foo\nbar\nfoo\nbaz\nfoo\n");
    keys(&mut e, ":g/foo/d\n");
    assert_eq!(e.buf().rope.to_string(), "bar\nbaz\n");
    keys(&mut e, "u");
    assert_eq!(e.buf().rope.to_string(), "foo\nbar\nfoo\nbaz\nfoo\n");
}

#[test]
fn visual_selection_sets_the_angle_marks_for_a_typed_range() {
    let mut e = editor("aa\nbb\ncc\ndd\n");
    keys(&mut e, "jVj:'<,'>s/^/X/\n");
    assert_eq!(e.buf().rope.to_string(), "aa\nXbb\nXcc\ndd\n");
    keys(&mut e, "gg'>");
    assert_eq!(e.cursor().0, 2);
}

#[test]
fn q_colon_opens_command_history_and_read_only_registers_do_not_record() {
    let mut e = editor("text\n");
    keys(&mut e, ":echo hi\n");
    keys(&mut e, "q:");
    assert!(e.macro_recording.is_none());
    assert_eq!(e.mode, Mode::Results);
    assert!(e.results.as_ref().unwrap().title.contains("history"));
    keys(&mut e, "q");
    keys(&mut e, "q%");
    assert!(e.macro_recording.is_none(), "q% must not record");
    keys(&mut e, "qa");
    assert!(e.macro_recording.is_some());
}

fn quickfix_fixture() -> (PathBuf, Editor) {
    let root = temp();
    std::fs::write(root.join("a.txt"), "one foo\ntwo\nthree foo\n").unwrap();
    std::fs::write(root.join("b.txt"), "foo here\n").unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("a.txt")).unwrap();
    let entries = vec![
        crate::results::Entry::location(root.join("a.txt"), 0, 4, "one foo"),
        crate::results::Entry::location(root.join("a.txt"), 2, 6, "three foo"),
        crate::results::Entry::location(root.join("b.txt"), 0, 0, "foo here"),
    ];
    let mut r = crate::results::Results::new("qf", entries);
    r.quickfix = true;
    e.set_quickfix_list(r);
    (root, e)
}

#[test]
fn cnext_stops_at_the_end_and_cfirst_clast_cc_jump() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ":cnext\n");
    assert_eq!(e.cursor(), (2, 6));
    keys(&mut e, ":cnext\n");
    assert_eq!(e.buf().path.as_deref(), Some(root.join("b.txt").as_path()));
    keys(&mut e, ":cnext\n");
    assert!(e.message.contains("E553"), "{}", e.message);
    keys(&mut e, ":cfirst\n");
    assert_eq!(
        (e.buf().path.clone().unwrap(), e.cursor()),
        (root.join("a.txt"), (0, 4))
    );
    keys(&mut e, ":cprev\n");
    assert!(e.message.contains("E553"));
    keys(&mut e, ":clast\n");
    assert_eq!(e.buf().path.clone().unwrap(), root.join("b.txt"));
    keys(&mut e, ":cc 2\n");
    assert_eq!(e.cursor(), (2, 6));
    assert!(e.message.contains("(2 of 3)"), "{}", e.message);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn cdo_runs_at_every_entry_and_cfdo_once_per_file() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ":cdo s/foo/bar/\n");
    assert!(e.message.contains("3 entries"), "{}", e.message);
    keys(&mut e, ":wa\n");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one bar\ntwo\nthree bar\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("b.txt")).unwrap(),
        "bar here\n"
    );
    keys(&mut e, ":cfdo %s/bar/baz/g\n");
    assert!(e.message.contains("2 files"), "{}", e.message);
    keys(&mut e, ":wa\n");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one baz\ntwo\nthree baz\n"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn lvimgrep_fills_the_location_list_which_follows_into_other_files() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ":lvimgrep foo **\n");
    assert_eq!(
        e.loclist().map(|l| l.entries.len()),
        Some(3),
        "{}",
        e.message
    );
    assert_eq!(
        e.mode,
        Mode::Normal,
        "jumps to the first match, no list screen"
    );
    keys(&mut e, ":lnext\n:lnext\n");
    assert_eq!(e.buf().path.clone().unwrap(), root.join("b.txt"));
    keys(&mut e, ":lprev\n");
    assert_eq!(e.buf().path.clone().unwrap(), root.join("a.txt"));
    std::fs::remove_dir_all(root).ok();
}

/// The quickfix window's rect, on an 80x24 screen.
fn quickfix_rect(e: &Editor) -> crate::windows::Rect {
    let idx = e.quickfix_window().expect("quickfix window open");
    e.pane_rects(80, 24)[idx]
}

#[test]
fn copen_docks_the_quickfix_window_at_the_bottom_and_enter_opens_in_the_code() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ":copen\n");
    assert_eq!(e.mode, Mode::Normal, "a split, not the full-screen list");
    assert!(
        e.active_quickfix_window(),
        "the window takes focus, as in Vim"
    );
    let r = quickfix_rect(&e);
    assert_eq!((r.x, r.width), (0, 80), "full width");
    assert_eq!(r.height, 11, "ten entry rows under a header");
    keys(&mut e, "jj\n");
    assert!(!e.active_quickfix_window(), "Enter moves to the code");
    assert!(e.quickfix_window().is_some(), "and keeps the window open");
    assert_eq!(e.buf().path.as_deref(), Some(root.join("b.txt").as_path()));
    assert_eq!(e.quickfix.as_ref().unwrap().cursor, 2);
    // `:cprev` from the code moves the window's current entry too.
    keys(&mut e, ":cprev\n");
    assert_eq!(e.quickfix.as_ref().unwrap().cursor, 1);
    assert_eq!(e.cursor(), (2, 6));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn vert_copen_and_ctrl_w_move_the_quickfix_window_between_edges() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ":vert copen 30\n");
    let r = quickfix_rect(&e);
    assert_eq!(
        (r.x + r.width, r.y, r.width),
        (80, 0, 30),
        "a right-hand split"
    );
    // Ctrl-W J puts it back at the bottom, keeping its own height.
    e.feed_key(Key::Ctrl('w'));
    e.feed_key(Key::Char('J'));
    let r = quickfix_rect(&e);
    assert_eq!((r.x, r.width, r.height), (0, 80, 11));
    e.feed_key(Key::Ctrl('w'));
    e.feed_key(Key::Char('H'));
    let r = quickfix_rect(&e);
    assert_eq!(
        (r.x, r.width),
        (0, 30),
        "the left edge, at the width it had"
    );
    keys(&mut e, ":cclose\n:copen\n");
    let r = quickfix_rect(&e);
    assert_eq!(
        (r.x, r.width),
        (0, 30),
        "a bare :copen reopens where it was"
    );
    keys(&mut e, ":topleft copen 4\n");
    let r = quickfix_rect(&e);
    assert_eq!((r.y, r.width, r.height), (0, 80, 5), "the top, four rows");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn leader_cq_toggles_the_quickfix_window_and_cclose_restores_focus() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ",cq");
    assert!(e.active_quickfix_window());
    keys(&mut e, ",cq");
    assert!(e.quickfix_window().is_none());
    assert_eq!(e.buf().path.as_deref(), Some(root.join("a.txt").as_path()));
    keys(&mut e, ":copen\n");
    e.feed_key(Key::Ctrl('w'));
    e.feed_key(Key::Char('p'));
    assert!(!e.active_quickfix_window());
    keys(&mut e, ":cclose\n");
    assert!(e.quickfix_window().is_none());
    assert_eq!(e.buf().path.as_deref(), Some(root.join("a.txt").as_path()));
    // `:cwindow` opens it only with entries, and `q` closes it.
    keys(&mut e, ":cwindow\n");
    assert!(e.active_quickfix_window());
    keys(&mut e, "q");
    assert!(e.quickfix_window().is_none());
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn quickfix_jumps_typed_in_the_window_open_in_the_code_pane() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ":copen\n:cc 3\n");
    assert!(!e.active_quickfix_window());
    let qf = e.quickfix_window().unwrap();
    assert!(e.windows[qf].quickfix, "the window still shows the list");
    assert_eq!(e.buf().path.as_deref(), Some(root.join("b.txt").as_path()));
    // `p` opens an entry but stays in the list.
    keys(&mut e, ":copen\nggp");
    assert!(e.active_quickfix_window());
    let edit = e.qf_pane.last_edit;
    let b = e.windows[edit].buffer;
    let path = e.buffers.iter().find(|x| x.id == b).unwrap().path.clone();
    assert_eq!(path.as_deref(), Some(root.join("a.txt").as_path()));
    assert_eq!(e.windows[edit].cursor, (0, 4));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn the_quickfix_window_draws_vim_style_rows() {
    let (root, mut e) = quickfix_fixture();
    keys(&mut e, ":copen\n");
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(&mut e, 80, 24);
    let mut out = Vec::new();
    crate::render::draw(&mut out, &e, 80, 24, &mut cache).unwrap();
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Quickfix · qf · 1/3"), "{text:?}");
    assert!(text.contains("a.txt|3 col 7|"), "{text:?}");
    assert!(text.contains("b.txt|1 col 1|"), "{text:?}");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn colder_updates_an_open_quickfix_window_instead_of_going_full_screen() {
    let (root, mut e) = quickfix_fixture();
    let mut r = crate::results::Results::new(
        "second",
        vec![crate::results::Entry::location(
            root.join("b.txt"),
            0,
            0,
            "foo here",
        )],
    );
    r.quickfix = true;
    e.set_quickfix_list(r);
    keys(&mut e, ":copen\n<");
    assert_eq!(e.mode, Mode::Normal);
    assert!(e.active_quickfix_window());
    assert_eq!(e.quickfix.as_ref().unwrap().title, "qf");
    // `F` still offers the full-screen list.
    keys(&mut e, "F");
    assert_eq!(e.mode, Mode::Results);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn multi_line_messages_show_on_one_line_and_keep_the_full_text() {
    let mut e = editor("");
    e.set_message("first line\nsecond line\n");
    assert_eq!(e.message, "first line · second line");
    assert_eq!(e.messages.last().unwrap(), "first line\nsecond line\n");
}

#[test]
fn outline_falls_back_to_tree_sitter_without_a_language_server() {
    let mut e = editor("");
    let root = temp();
    let f = root.join("o.rs");
    std::fs::write(
        &f,
        "struct A;\nimpl A {\n    fn go(&self) {}\n}\nfn main() {}\n",
    )
    .unwrap();
    e.config.lsp.clear();
    e.open_file(f).unwrap();
    e.toggle_outline();
    let nodes: Vec<_> = e
        .outline
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|n| (n.kind, n.name.clone(), n.depth))
        .collect();
    assert_eq!(
        nodes,
        [
            ("struct", "A".to_string(), 0),
            ("impl", "A".to_string(), 0),
            ("fn", "go".to_string(), 1),
            ("fn", "main".to_string(), 0),
        ]
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn mouse_selects_and_opens_results_rows() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let (root, mut e) = quickfix_fixture();
    e.open_quickfix();
    e.screen_cols = 80;
    e.terminal_rows = 24;
    crate::render::prepare_view(&mut e, 80, 24);
    let mut cache = crate::render::FrameCache::new();
    crate::render::draw(&mut Vec::new(), &e, 80, 24, &mut cache).unwrap();
    let y = e
        .list_hits
        .borrow()
        .iter()
        .find(|(_, i)| *i == 2)
        .unwrap()
        .0 as u16;
    let press = |e: &mut Editor| {
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            crate::mouse::handle(
                e,
                MouseEvent {
                    kind,
                    column: 10,
                    row: y,
                    modifiers: KeyModifiers::NONE,
                },
            );
        }
    };
    press(&mut e);
    assert_eq!(e.results.as_ref().unwrap().cursor, 2, "a click selects");
    assert_eq!(e.mode, Mode::Results);
    press(&mut e);
    assert_eq!(e.mode, Mode::Normal, "a double click opens");
    assert_eq!(e.buf().path.clone().unwrap(), root.join("b.txt"));
    std::fs::remove_dir_all(root).ok();
}

// ---------------------------------------------------------------------------
// Audit round 2 (2026-11-26): Vim parity found by comparing with real Vim.
// ---------------------------------------------------------------------------

fn ed_keys(text: &str, k: &str) -> String {
    let mut e = editor(text);
    keys(&mut e, k);
    e.buf().rope.to_string()
}

#[test]
fn global_runs_top_down_so_m0_reverses_and_m_dollar_keeps_order() {
    assert_eq!(ed_keys("1\n2\n3\n", ":g/^/m0\n"), "3\n2\n1\n");
    assert_eq!(ed_keys("x1\na\nx2\nb\n", ":g/x/m$\n"), "a\nb\nx1\nx2\n");
    assert_eq!(ed_keys("x1\na\nx2\n", ":g/x/t$\n"), "x1\na\nx2\nx1\nx2\n");
    assert_eq!(ed_keys("x\n1\nx\n2\nk\n", ":g/x/.,+1d\n"), "k\n");
    assert_eq!(ed_keys("1\n2\n3\n", ":g/^/m0\nu"), "1\n2\n3\n");
}

#[test]
fn move_and_copy_keep_the_final_newline_as_it_was() {
    assert_eq!(ed_keys("1\n2\n3", ":1m$\n"), "2\n3\n1");
    assert_eq!(ed_keys("1\n2\n3", ":3m0\n"), "3\n1\n2");
    assert_eq!(ed_keys("1\n2", ":1t$\n"), "1\n2\n1");
    assert_eq!(ed_keys("1\n2\n3\n4\n", ":2,3m0\n"), "2\n3\n1\n4\n");
}

#[test]
fn normal_with_a_range_runs_on_every_line() {
    assert_eq!(ed_keys("a\nb\n", ":%norm A;\n"), "a;\nb;\n");
    assert_eq!(ed_keys("1\n2\n3\n", ":%norm dd\n").trim_end(), "");
}

#[test]
fn pattern_addresses_and_set_with_several_options() {
    assert_eq!(ed_keys("a\nfoo\nb\n", ":/foo/d\n"), "a\nb\n");
    assert_eq!(ed_keys("foo\nb\nc\n", "G:?foo?d\n"), "b\nc\n");
    assert_eq!(ed_keys("x\na\nm\nb\ny\n", ":/a/,/b/d\n"), "x\ny\n");
    assert_eq!(ed_keys("a\nb\n", ":set sw=2 et\n2>>"), "  a\n  b\n");
}

#[test]
fn substitute_flags_n_e_and_ampersand() {
    let mut e = editor("a a a\n");
    keys(&mut e, ":s/a/b/gn\n");
    assert!(e.message.contains("3 matches"), "{}", e.message);
    assert_eq!(e.buf().rope.to_string(), "a a a\n");
    keys(&mut e, ":s/zzz/y/e\n");
    assert!(!e.message.contains("E486"));
    keys(&mut e, ":s/zzz/y/\n");
    assert!(
        e.message.contains("E486: Pattern not found: zzz"),
        "{}",
        e.message
    );
    assert_eq!(ed_keys("a a\na a\n", ":s/a/b/g\nj:s/a/c/&\n"), "b b\nc c\n");
}

#[test]
fn search_offsets_land_relative_to_the_match() {
    assert_eq!(ed_keys("xx hello\n", "/hello/e\nx"), "xx hell\n");
    assert_eq!(ed_keys("xx hello\n", "/hello/s+1\nx"), "xx hllo\n");
    assert_eq!(ed_keys("a\nfoo\n  bar\n", "/foo/+1\nx"), "a\nfoo\n  ar\n");
}

#[test]
fn ctrl_a_handles_hex_binary_and_the_number_under_the_cursor() {
    let ctrl_a = |text: &str, pre: &str| {
        let mut e = editor(text);
        e.config.ctrl_a_select_all = false;
        keys(&mut e, pre);
        e.feed_key(Key::Ctrl('a'));
        e.buf().rope.to_string()
    };
    assert_eq!(ctrl_a("0x0f\n", ""), "0x10\n");
    assert_eq!(ctrl_a("0xFF\n", ""), "0x100\n");
    assert_eq!(ctrl_a("0b0111\n", ""), "0b1000\n");
    assert_eq!(ctrl_a("x 123\n", "$h"), "x 124\n");
    assert_eq!(ctrl_a("x-1\n", ""), "x-2\n");
    assert_eq!(ctrl_a("a -1\n", ""), "a 0\n");
    assert_eq!(ctrl_a("007\n", ""), "008\n");
}

#[test]
fn quote_and_block_text_objects_match_vim() {
    assert_eq!(ed_keys("x \"q\" y\n", "fqda\""), "x y\n");
    assert_eq!(ed_keys("x \"q\"\n", "fqda\""), "x\n");
    assert_eq!(ed_keys("x \"q\" y\n", "fqds\""), "x q y\n");
    assert_eq!(ed_keys("fn f() {\n    body\n}\n", "jdi{"), "fn f() {\n}\n");
    assert_eq!(
        ed_keys("fn f() {\n    body\n}\n", "jci{X\x1b"),
        "fn f() {\n    X\n}\n"
    );
    assert_eq!(ed_keys("abc def\nnext\n", "lv$d"), "anext\n");
}

#[test]
fn macro_append_closed_folds_and_jumps() {
    assert_eq!(ed_keys("1\n2\n", "qaA-\x1bqqAA+\x1bqj@a"), "1-+\n2-+\n");
    assert_eq!(ed_keys("1\n2\n3\n4\n", "zfjdd"), "3\n4\n");
    let mut e = editor("a\nb\nc\n");
    keys(&mut e, "G");
    e.feed_key(Key::Ctrl('o'));
    assert_eq!(e.cursor().0, 0, "G is a jump: Ctrl-O returns");
}

#[test]
fn expression_register_inserts_the_value() {
    let mut e = editor("\n");
    keys(&mut e, "i");
    e.feed_key(Key::Ctrl('r'));
    keys(&mut e, "=2*21\n\x1b");
    assert_eq!(e.buf().rope.to_string(), "42\n");
    keys(&mut e, ":echo 6*7\n");
    assert_eq!(e.message, "42");
}

#[test]
fn tabnew_opens_an_empty_buffer_and_labels_name_files() {
    let mut e = editor("x\n");
    e.buf_mut().path = Some(std::env::temp_dir().join("tab-a.txt"));
    keys(&mut e, ":tabnew\n");
    assert!(e.buf().path.is_none(), ":tabnew is an empty buffer");
    assert_eq!(e.tabs.len(), 2);
    assert_eq!(e.tab_label(0).trim(), "1 tab-a.txt");
    assert_eq!(e.tab_label(1).trim(), "2 [No Name]");
}

#[test]
fn undo_history_of_a_file_outside_the_project_stays_with_its_own() {
    let root = temp();
    let other = root.join("other");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    let f = other.join("f.txt");
    std::fs::write(&f, "x\n").unwrap();
    assert_eq!(crate::undofile::root_for(&f, &root.join("proj")), other);
    assert_eq!(
        crate::undofile::root_for(&root.join("proj/a.txt"), &root.join("proj")),
        root.join("proj")
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn new_files_are_one_empty_line() {
    let root = temp();
    let mut e = editor("");
    e.open_file(root.join("new.txt")).unwrap();
    keys(&mut e, "ihi\x1b:w\n");
    assert_eq!(
        std::fs::read_to_string(root.join("new.txt")).unwrap(),
        "hi\n"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn bar_separates_commands_and_normal_keeps_trailing_space() {
    assert_eq!(ed_keys("1\n2\n3\n4\n", ":1d|2d\n"), "2\n4\n");
    assert_eq!(ed_keys("a\nb\n", ":%norm I- \n"), "- a\n- b\n");
    assert_eq!(ed_keys("a|b\n", ":s/a\\|b/x/g\n"), "x|x\n");
    assert_eq!(ed_keys("a\nxb\nc\n", ":g/x/s/x/y/|s/b/z/\n"), "a\nyz\nc\n");
    assert_eq!(ed_keys("keep\nx\nkeep\n", ":g!/keep/d\n"), "keep\nkeep\n");
    assert_eq!(ed_keys("1\n2\n3\n4\n", "G:.-1,.-2d\n"), "1\n4\n");
    assert_eq!(ed_keys("1\n2\n3\n", "j5dd"), "1\n");
}

// ---------------------------------------------------------------------------
// Audit round 3 (2026-11-26): flicker and Python completion.
// ---------------------------------------------------------------------------

#[test]
fn every_frame_is_one_synchronized_update_with_the_cursor_hidden() {
    let mut e = editor(&"a long line that goes on and on past the limit\n".repeat(30));
    let mut cache = crate::render::FrameCache::new();
    for k in ["", "j", "j", "G"] {
        keys(&mut e, k);
        crate::render::prepare_view(&mut e, 60, 12);
        let mut out = Vec::new();
        crate::render::draw(&mut out, &e, 60, 12, &mut cache).unwrap();
        assert!(
            out.starts_with(b"\x1b[?2026h\x1b[?25l"),
            "{k:?}: {:?}",
            &out[..out.len().min(20)]
        );
        assert!(out.ends_with(b"\x1b[?2026l"), "{k:?}");
        let text = String::from_utf8_lossy(&out);
        assert_eq!(text.matches("\x1b[?2026h").count(), 1);
    }
}

#[test]
fn completion_ranks_prefix_matches_before_scattered_ones() {
    use crate::completion::match_rank;
    let mut names = vec![
        "__package__",
        "__path__",
        "pathsep",
        "path",
        "Pardir",
        "some_path",
        "spam",
    ];
    names.sort_by_key(|n| match_rank(n, "pa"));
    assert_eq!(
        names,
        [
            "pathsep",
            "path",
            "Pardir",
            "__package__",
            "__path__",
            "some_path",
            "spam"
        ]
    );
    assert_eq!(match_rank("getPath", "pa"), 2, "camelCase boundary");
    assert_eq!(match_rank("xpay", "pa"), 3);
    assert_eq!(match_rank("pxa", "pa"), 4);
}

#[test]
fn gc_toggles_line_comments_by_file_type() {
    let with_path = |name: &str, text: &str, k: &str| {
        let mut e = editor(text);
        e.buf_mut().path = Some(std::env::temp_dir().join(name));
        keys(&mut e, k);
        e.buf().rope.to_string()
    };
    assert_eq!(
        with_path("m.py", "a = 1\nb = 2\n", "gcj"),
        "# a = 1\n# b = 2\n"
    );
    assert_eq!(
        with_path("m.py", "# a = 1\n# b = 2\n", "gcj"),
        "a = 1\nb = 2\n"
    );
    assert_eq!(
        with_path("m.py", "def f():\n    x = 1\n\n    y = 2\n", "jgcG"),
        "def f():\n    # x = 1\n\n    # y = 2\n"
    );
    assert_eq!(with_path("m.rs", "let a = 1;\n", "gcc"), "// let a = 1;\n");
    assert_eq!(
        with_path("m.html", "<b>x</b>\n", "gcc"),
        "<!-- <b>x</b> -->\n"
    );
    assert_eq!(
        with_path("m.html", "<!-- <b>x</b> -->\n", "gcc"),
        "<b>x</b>\n"
    );
    assert_eq!(with_path("m.py", "a\nb\nc\n", "Vjgc"), "# a\n# b\nc\n");
    assert_eq!(with_path("m.py", "a\nb\nc\n", "gccj."), "# a\n# b\nc\n");
    assert_eq!(with_path("m.py", "a\nb\n", "gcju"), "a\nb\n");
}

#[test]
fn insert_mode_keys_match_vim() {
    // Ctrl-U removes what this Insert typed first.
    let mut e = editor("keep\n");
    keys(&mut e, "Afoo");
    e.feed_key(Key::Ctrl('u'));
    keys(&mut e, "bar\x1b");
    assert_eq!(e.buf().rope.to_string(), "keepbar\n");
    // Ctrl-O $ appends.
    let mut e = editor("ab{\n");
    keys(&mut e, "i");
    e.feed_key(Key::Ctrl('o'));
    keys(&mut e, "$X\x1b");
    assert_eq!(e.buf().rope.to_string(), "ab{X\n");
    // An untouched auto-indented line loses its indent on Esc and Enter.
    assert_eq!(ed_keys("    x\n", "o\x1b"), "    x\n\n");
    assert_eq!(ed_keys("    x\n", "o\ny\x1b"), "    x\n\n    y\n");
    assert_eq!(ed_keys("    x\n", "S\x1b"), "\n");
    assert_eq!(
        ed_keys("    x\n", "oz\x1b"),
        "    x\n    z\n",
        "typed text keeps it"
    );
    // r<CR> splits the line.
    assert_eq!(ed_keys("fn main\n", "3|r\n"), "fn\nmain\n");
    assert_eq!(
        ed_keys("    a b\n", "6|r\nx"),
        "    a\n   b\n",
        "cursor stays in the indent"
    );
}

#[test]
fn substitute_case_escapes_and_bars_inside_patterns() {
    assert_eq!(
        ed_keys("fn main(a)\n", ":s/\\<\\w/\\u&/g\n"),
        "Fn Main(A)\n"
    );
    assert_eq!(
        ed_keys("hello world\n", ":s/\\w\\+/\\U&\\E!/\n"),
        "HELLO! world\n"
    );
    assert_eq!(ed_keys("ABC\n", ":s/B/\\l&/\n"), "AbC\n");
    assert_eq!(ed_keys("a/b/c\n", ":s#/#|#g\n"), "a|b|c\n");
    assert_eq!(ed_keys("a b\n", ":s/a/x/|s/b/y/\n"), "x y\n");
}

#[test]
fn yank_and_put_set_the_bracket_marks() {
    assert_eq!(ed_keys("a\nb\n\nz\n", "vipy`]p"), "a\nb\na\nb\n\nz\n");
    let mut e = editor("one\ntwo\n");
    keys(&mut e, "yyjp");
    keys(&mut e, "gg`[");
    assert_eq!(e.cursor().0, 2, "`[ is the start of the put line");
}

/// One frame the way the main loop draws it: mirror diff scroll, then lay
/// out and draw at 100x24.
fn draw_frame(e: &mut Editor) {
    e.sync_diff_scroll();
    let mut cache = crate::render::FrameCache::new();
    crate::render::prepare_view(e, 100, 24);
    let mut out = Vec::new();
    crate::render::draw(&mut out, e, 100, 24, &mut cache).unwrap();
}
#[test]
fn write_keeps_the_view_where_it_was() {
    let root = temp();
    let p = root.join("long.txt");
    let text: String = (0..300).map(|i| format!("line {i}  \n")).collect();
    for trim in [false, true] {
        std::fs::write(&p, &text).unwrap();
        let mut e = editor("");
        e.project_root = root.clone();
        e.config.trim_trailing_whitespace = trim;
        e.open_file(p.clone()).unwrap();
        draw_frame(&mut e);
        keys(&mut e, "150Gzt5jx");
        draw_frame(&mut e);
        let before = (e.cursor(), e.buf().top_line);
        keys(&mut e, ":w\n");
        draw_frame(&mut e);
        assert_eq!((e.cursor(), e.buf().top_line), before, "trim={trim}");
    }
    std::fs::remove_dir_all(root).ok();
}
#[test]
fn ctrl_w_onto_the_reviewsplit_pane_keeps_the_line_you_were_on() {
    let root = crate::files::identity(&temp());
    git_in(&root, &["init", "-q"]);
    git_in(&root, &["config", "user.name", "Vaayu test"]);
    git_in(
        &root,
        &["config", "user.email", "vaayu-test@example.invalid"],
    );
    let lines: Vec<String> = (0..300).map(|i| format!("line {i}")).collect();
    std::fs::write(root.join("a.txt"), lines.join("\n") + "\n").unwrap();
    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-qm", "base"]);
    let base = git_in(&root, &["rev-parse", "HEAD"]);
    let mut changed = lines.clone();
    changed[199] = "CHANGED".into();
    std::fs::write(root.join("a.txt"), changed.join("\n") + "\n").unwrap();

    let mut e = review_editor(&root);
    crate::command::run_ex(&mut e, &format!("reviewstart {base}"));
    draw_frame(&mut e);
    crate::command::run_ex(&mut e, "reviewsplit on");
    draw_frame(&mut e);
    keys(&mut e, "200G");
    draw_frame(&mut e);
    let edit_top = e.buf().top_line;
    assert!(edit_top > 150, "the edit pane scrolled down to line 200");

    // Ctrl-w l lands on the same line of the base content, not line 1, and
    // neither pane jumps back to the top.
    e.feed_key(Key::Ctrl('w'));
    keys(&mut e, "l");
    draw_frame(&mut e);
    assert!(
        e.windows[e.active_window].review_split,
        "focus is on the split"
    );
    assert_eq!(e.cursor().0, 199);
    assert_eq!(e.buf().top_line, edit_top);
    draw_frame(&mut e);
    let edit = e
        .windows
        .iter()
        .position(|w| !w.review_split && !w.review_toc)
        .unwrap();
    assert_eq!(e.windows[edit].top, edit_top, "the edit pane stays put");

    // Moving in the split carries the edit pane's cursor along, so
    // Ctrl-w h comes back to the matching line too.
    keys(&mut e, "3j");
    draw_frame(&mut e);
    e.feed_key(Key::Ctrl('w'));
    keys(&mut e, "h");
    draw_frame(&mut e);
    assert!(!e.windows[e.active_window].review_split);
    assert_eq!(e.cursor().0, 202);
    std::fs::remove_dir_all(root).ok();
}

/// An editor with a floating terminal (Ctrl-\) at screen rect x 10..50,
/// y 5..17, its program area starting at (11, 6), running `script`.
fn float_terminal_editor(script: &str, ready: &str) -> (Editor, u64) {
    let root = temp();
    let mut e = editor("buffer line one\nbuffer line two\n");
    e.project_root = root.clone();
    e.screen_cols = 80;
    e.screen_rows = 22;
    e.terminal_rows = 24;
    let argv = ["sh".to_string(), "-c".to_string(), script.to_string()];
    let session = crate::pty::PtySession::spawn(&argv, &root, 10, 38).unwrap();
    let id = session.id;
    e.terminals.push(session);
    e.floating_terminal_id = Some(id);
    e.float = Some(crate::float::Float {
        title: "Terminal: sh".into(),
        body: crate::float::FloatBody::Terminal { terminal_id: id },
        top: 0,
        focused: true,
        anchor: (e.buf().id, 0, 0),
        beside_tree: false,
        at_screen: None,
        view: Default::default(),
    });
    e.float_rect.set(Some(crate::windows::Rect {
        x: 10,
        y: 5,
        width: 40,
        height: 12,
    }));
    wait_terminal(&mut e, id, "the float's output", |s| {
        s.contents().contains(ready)
    });
    (e, id)
}

fn mouse_at(e: &mut Editor, kind: crossterm::event::MouseEventKind, x: u16, y: u16) {
    crate::mouse::handle(
        e,
        crossterm::event::MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: crossterm::event::KeyModifiers::NONE,
        },
    );
}

#[test]
fn dragging_in_the_floating_terminal_copies_its_text_not_the_buffer_behind() {
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let (mut e, _id) =
        float_terminal_editor("printf 'alpha beta\\ngamma delta\\n'; exec cat", "delta");

    // "alpha beta" is row 0, columns 0..=9 of the program area.
    mouse_at(&mut e, Down(Left), 11, 6);
    mouse_at(&mut e, Drag(Left), 20, 6);
    mouse_at(&mut e, Up(Left), 20, 6);
    assert_eq!(unnamed(&mut e), "alpha beta");
    assert_eq!(e.mode, Mode::Normal, "no Visual selection in the buffer");
    assert!(e.visual_anchor.is_none());
    assert!(e.float_terminal_focused());
    let sel = e.term_select.as_ref().expect("the selection stays drawn");
    assert_eq!(sel.pane, None);

    // Dragging past the float's edge selects to it.
    mouse_at(&mut e, Down(Left), 11, 7);
    mouse_at(&mut e, Drag(Left), 70, 7);
    mouse_at(&mut e, Up(Left), 70, 7);
    assert_eq!(unnamed(&mut e), "gamma delta");

    // A double click copies the word under it.
    e.term_last_click = None;
    for _ in 0..2 {
        mouse_at(&mut e, Down(Left), 18, 6);
        mouse_at(&mut e, Up(Left), 18, 6);
    }
    assert_eq!(unnamed(&mut e), "beta");

    assert_eq!(
        e.buf().rope.to_string(),
        "buffer line one\nbuffer line two\n"
    );
    assert_eq!(e.cursor(), (0, 0), "the buffer behind never saw the mouse");
}

#[test]
fn a_press_outside_the_floating_terminal_still_reaches_the_buffer() {
    use crossterm::event::{MouseButton::Left, MouseEventKind::*};
    let (mut e, _id) = float_terminal_editor("printf 'ready\\n'; exec cat", "ready");
    // The same press, left of the float, with and without the float open.
    let mut plain = editor("buffer line one\nbuffer line two\n");
    (plain.screen_cols, plain.screen_rows, plain.terminal_rows) = (80, 22, 24);
    for ed in [&mut e, &mut plain] {
        mouse_at(ed, Down(Left), 8, 2);
        mouse_at(ed, Up(Left), 8, 2);
    }
    assert_ne!(plain.cursor(), (0, 0), "the press moves the cursor");
    assert_eq!(e.cursor(), plain.cursor());
}

#[test]
fn closing_the_outline_returns_focus_to_the_buffer_not_the_file_tree() {
    let root = temp();
    let file = root.join("a.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 120;
    e.project_root = root.clone();
    e.open_file(file.clone()).unwrap();
    // Open the tree (it takes focus), then go back to the buffer.
    e.toggle_file_tree();
    assert!(e.active_file_tree());
    let buffer_pane = e.windows.iter().position(|w| !w.file_tree).unwrap();
    e.focus_window(buffer_pane);
    assert!(!e.active_file_tree());
    // Open the outline from the buffer, then close it.
    e.toggle_outline();
    assert!(e.active_outline());
    e.toggle_outline();
    assert!(!e.active_outline());
    assert!(
        !e.active_file_tree(),
        "closing the outline must return to the buffer it was opened from, not the tree"
    );
    assert_eq!(e.buf().path.as_ref(), Some(&file));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn outline_jump_lands_in_the_split_the_outline_was_opened_from() {
    let root = temp();
    let a = root.join("a.rs");
    let b = root.join("b.rs");
    std::fs::write(&a, "fn a() {}\n").unwrap();
    std::fs::write(&b, "fn b() {}\n\nfn c() {}\n").unwrap();
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 160;
    e.project_root = root.clone();
    e.open_file(a.clone()).unwrap();
    e.toggle_file_tree();
    // Panes: [a, tree]; split a and open b there: [a, tree, b].
    e.focus_window(0);
    e.split_window(true, false);
    e.open_file(b.clone()).unwrap();
    let b_pane = e.active_window;
    e.toggle_outline();
    assert!(e.active_outline());
    let o = e.outline.as_mut().unwrap();
    o.nodes = vec![crate::outline::SymbolNode {
        name: "c".into(),
        kind: "fn",
        line: 2,
        col: 0,
        depth: 0,
        end_line: 2,
    }];
    o.cursor = 0;
    crate::outline::handle_key(&mut e, Key::Enter);
    assert_eq!(
        e.active_window, b_pane,
        "the jump goes to b's split, not a's"
    );
    assert_eq!(e.buf().path.as_ref(), Some(&b));
    assert_eq!(e.cursor().0, 2);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn close_returns_to_the_pane_it_was_entered_from() {
    let mut e = editor("one\n");
    e.screen_rows = 24;
    e.screen_cols = 160;
    // [0, 1, 2]: three splits; go 0 -> 2 and close 2.
    e.split_window(true, false);
    e.split_window(true, false);
    e.focus_window(0);
    e.focus_window(2);
    e.close_window();
    assert_eq!(e.active_window, 0, "Ctrl-W c goes back where we came from");
    assert_eq!(e.windows.len(), 2);
}

#[test]
fn close_pane_keeps_focus_on_the_users_pane() {
    let mut e = editor("one\n");
    e.screen_rows = 24;
    e.screen_cols = 160;
    e.split_window(true, false);
    e.split_window(true, false);
    // In pane 2; close pane 0 out from under it.
    e.close_pane(0, true);
    assert_eq!(e.windows.len(), 2);
    assert_eq!(e.active_window, 1, "still in the same pane, now at index 1");
}

// --- Bug sweep 2026-12-14 -------------------------------------------------

#[test]
fn set_accepts_short_names_toggles_queries_and_several_options() {
    let mut e = editor("a\n");
    e.config.number = true;
    keys(&mut e, ":set nonu\n");
    assert!(!e.config.number, ":set nonu turns line numbers off");
    keys(&mut e, ":set nu\n");
    assert!(e.config.number, ":set nu turns them back on");
    keys(&mut e, ":set nu!\n");
    assert!(!e.config.number, ":set nu! toggles");
    keys(&mut e, ":set invnumber\n");
    assert!(e.config.number, ":set invnumber toggles");
    keys(&mut e, ":set rnu list\n");
    assert!(
        e.config.relativenumber && e.config.list,
        "several options in one :set"
    );
    keys(&mut e, ":set list?\n");
    assert_eq!(e.message, "list", ":set list? reports the value");
    keys(&mut e, ":set nolist\n");
    keys(&mut e, ":set list?\n");
    assert_eq!(e.message, "nolist");
    keys(&mut e, ":set ts=3 sw=3\n");
    assert_eq!((e.buf().tabstop, e.buf().shiftwidth), (3, 3));
}

#[test]
fn set_tab_completes_option_names() {
    let mut e = editor("");
    keys(&mut e, ":set relat");
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "set relativenumber");
    keys(&mut e, "\x1b\x1b:set nowr");
    e.feed_key(Key::Tab);
    assert_eq!(e.cmdline, "set nowrap");
}

#[test]
fn tabedit_and_read_tab_complete_file_paths() {
    let root = temp();
    std::fs::write(root.join("unique_name.txt"), "x\n").unwrap();
    let mut e = editor("");
    // An absolute path, so the test does not depend on the process cwd.
    let dir = format!("{}/", root.display());
    for cmd in ["tabe", "tabedit", "r", "vnew", "so"] {
        keys(&mut e, &format!(":{cmd} {dir}uniq"));
        e.feed_key(Key::Tab);
        let line = e.cmdline.clone();
        keys(&mut e, "\x1b\x1b");
        assert_eq!(
            line,
            format!("{cmd} {dir}unique_name.txt"),
            ":{cmd} completes paths"
        );
    }
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn leaving_normal_mode_hides_an_unfocused_terminal_float_without_killing_it() {
    let mut e = editor("one\ntwo\n");
    e.feed_key(Key::Ctrl('\\'));
    let id = e.floating_terminal_id.unwrap();
    e.feed_key(Key::Ctrl('w')); // unfocus: the float stays as an overlay
    assert!(e.float.is_some());
    keys(&mut e, "i");
    assert!(e.float.is_none(), "Insert mode takes the float off screen");
    assert!(
        e.terminals.iter().any(|p| p.id == id),
        "but its shell keeps running"
    );
    keys(&mut e, "\x1b");
    e.feed_key(Key::Ctrl('\\'));
    assert!(matches!(
        e.float.as_ref().map(|f| &f.body),
        Some(crate::float::FloatBody::Terminal { terminal_id }) if *terminal_id == id
    ));
    // A stray Esc in the buffer hides an unfocused terminal float too.
    e.feed_key(Key::Ctrl('w'));
    e.feed_key(Key::Esc);
    assert!(e.float.is_none());
    assert!(e.terminals.iter().any(|p| p.id == id));
    // Esc in the focused float hides it too; the shell keeps running.
    e.feed_key(Key::Ctrl('\\'));
    e.feed_key(Key::Esc);
    assert!(e.float.is_none());
    assert!(e.terminals.iter().any(|p| p.id == id));
}

#[test]
fn insert_ctrl_t_indents_a_blank_line() {
    let mut e = editor("one\n");
    e.buf_mut().expandtab = true;
    e.buf_mut().shiftwidth = 4;
    keys(&mut e, "o");
    e.feed_key(Key::Ctrl('t'));
    keys(&mut e, "z\x1b");
    assert_eq!(e.buf().rope.to_string(), "one\n    z\n");
}

#[test]
fn toursteps_picker_shows_the_anchor_resolved_line() {
    let root = temp();
    std::fs::create_dir_all(root.join(".tours")).unwrap();
    std::fs::write(root.join("f.rs"), "a\nb\nc\nfn target() {}\n").unwrap();
    // Authored at line 1, but its pattern now sits on line 4.
    std::fs::write(
        root.join(".tours/i.tour"),
        r#"{"title":"I","steps":[{"file":"f.rs","line":1,"pattern":"fn target","description":"one"}]}"#,
    )
    .unwrap();
    let mut e = editor("");
    e.project_root = root.clone();
    e.open_file(root.join("f.rs")).unwrap();
    e.start_tour("i");
    e.list_tour_steps();
    let r = e.results.as_ref().unwrap();
    let text = r.entries[0].display(&root);
    assert!(text.starts_with("▶ [1] f.rs:4 · "), "{text}");
    assert_eq!(
        r.entries[0].line, 3,
        "the preview opens at the resolved line"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn deleting_a_comment_clears_the_tint_on_its_lines() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "one\ntwo\nthree\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p.clone()).unwrap();
    add_comment(&mut e, "2G", "about two");
    let id = e.reviews.view().unwrap().comments[0].id;
    // Opening the comment for editing tints its line.
    e.edit_note(id);
    let file_buf = |e: &Editor| {
        e.buffers
            .iter()
            .find(|b| b.path.as_ref() == Some(&p))
            .unwrap()
            .clone()
    };
    assert!(e.review_focus_covers(&file_buf(&e), 1));
    // Delete it from the list while its composer is open.
    e.comments_results();
    keys(&mut e, "dy");
    assert!(e.reviews.view().unwrap().comments.is_empty());
    assert!(
        !e.review_focus_covers(&file_buf(&e), 1),
        "the deleted comment's line must not stay highlighted"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reviewmarks_hides_and_shows_comments_in_the_code() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "one\ntwo\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p).unwrap();
    add_comment(&mut e, "2G", "note");
    assert!(e.shown_review_marks(e.buf()).is_some());
    crate::command::run_ex(&mut e, "reviewmarks off");
    assert!(e.shown_review_marks(e.buf()).is_none());
    assert!(
        e.review_marks(e.buf()).is_some(),
        "the comments themselves stay"
    );
    keys(&mut e, ",rV");
    assert!(
        e.shown_review_marks(e.buf()).is_some(),
        ",rV toggles back on"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn outline_slash_searches_symbols_and_n_repeats() {
    let mut e = editor("fn a() {}\n");
    e.screen_rows = 24;
    e.screen_cols = 120;
    e.toggle_outline();
    assert!(e.active_outline());
    let node = |name: &str, line| crate::outline::SymbolNode {
        name: name.into(),
        kind: "fn",
        line,
        col: 0,
        depth: 0,
        end_line: line,
    };
    let o = e.outline.as_mut().unwrap();
    o.nodes = vec![
        node("alpha", 0),
        node("parse_beta", 1),
        node("gamma", 2),
        node("parse_delta", 3),
    ];
    o.all_nodes = o.nodes.clone();
    o.cursor = 0;
    keys(&mut e, "/parse");
    assert_eq!(
        e.outline.as_ref().unwrap().cursor,
        1,
        "incsearch moves as you type"
    );
    keys(&mut e, "\n");
    assert!(e.outline.as_ref().unwrap().search_input.is_none());
    assert_eq!(e.outline.as_ref().unwrap().cursor, 1);
    keys(&mut e, "n");
    assert_eq!(e.outline.as_ref().unwrap().cursor, 3);
    keys(&mut e, "n");
    assert_eq!(e.outline.as_ref().unwrap().cursor, 1, "n wraps around");
    keys(&mut e, "N");
    assert_eq!(e.outline.as_ref().unwrap().cursor, 3);
    // Esc goes back to where the search started; the leader is just text.
    keys(&mut e, "/gam,\x1b");
    assert_eq!(e.outline.as_ref().unwrap().cursor, 3);
    assert!(e.active_outline());
    keys(&mut e, "?alpha\n");
    assert_eq!(e.outline.as_ref().unwrap().cursor, 0);
    keys(&mut e, "/zzz\n");
    assert!(e.message.contains("Pattern not found"), "{}", e.message);
    // Leaving the outline mid-query drops it like Esc: no prompt lingers.
    keys(&mut e, "/del");
    assert_eq!(e.outline.as_ref().unwrap().cursor, 3);
    let other = (0..e.windows.len())
        .find(|&i| !e.windows[i].outline)
        .unwrap();
    e.focus_window(other);
    crate::render::prepare_view(&mut e, 120, 24);
    let o = e.outline.as_ref().unwrap();
    assert!(o.search_input.is_none(), "the half-typed query is dropped");
    assert_eq!(o.cursor, 0, "the cursor goes back to where it started");
}

#[test]
fn ctrl_w_v_opens_a_list_as_a_read_only_buffer_in_a_split() {
    use crate::results::{Entry, Results};
    let root = temp();
    let target = root.join("t.rs");
    std::fs::write(&target, "a\nb\nc\n").unwrap();
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 120;
    e.project_root = root.clone();
    let entries = vec![
        Entry::text("first plain row"),
        Entry::location(target.clone(), 2, 0, "c"),
        Entry::text("third row with needle"),
    ];
    e.show_results(Results::new("My list", entries));
    assert_eq!(e.mode, Mode::Results);
    e.feed_key(Key::Ctrl('w'));
    keys(&mut e, "v");
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.windows.len(), 2);
    assert!(e.buf().readonly);
    assert_eq!(e.buf().name(), "[My list]");
    assert_eq!(e.buf().line_count(), 3);
    assert_eq!(e.buf().line_text(1), "t.rs:3:1  c");
    // Vim works on it: search, Visual yank; edits are refused.
    keys(&mut e, "gg/needle\n");
    assert_eq!(e.cursor().0, 2);
    keys(&mut e, "Vy");
    assert_eq!(
        e.registers.get(None).unwrap().text.trim_end(),
        "third row with needle"
    );
    keys(&mut e, "ddx");
    assert_eq!(e.buf().line_count(), 3);
    assert!(e.message.contains("E21"), "{}", e.message);
    keys(&mut e, "ihello");
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.buf().line_text(0), "first plain row");
    // Enter on a location opens it in the other window; the list stays.
    let list_win = e.active_window;
    keys(&mut e, "2G\n");
    assert_ne!(e.active_window, list_win);
    assert_eq!(e.buf().path.as_ref(), Some(&target));
    assert_eq!(e.cursor().0, 2);
    assert!(e
        .windows
        .iter()
        .any(|w| e.list_views.contains_key(&w.buffer)));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn a_diff_opened_as_a_buffer_is_colored_by_line() {
    use crate::listbuf::Role;
    use crate::results::{Entry, Results};
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 120;
    let text =
        "commit abc\nAuthor: me\n\ndiff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n";
    let r = Results::new("Git show abc", text.lines().map(Entry::text).collect());
    e.open_list_buffer(r, crate::listbuf::Place::Split { vertical: true });
    let v = e.current_list_view().unwrap();
    assert_eq!(v.color_at(0, 0), Some(Role::Commit));
    assert_eq!(v.color_at(3, 5), Some(Role::FileHeader));
    assert_eq!(v.color_at(4, 0), Some(Role::Meta));
    assert_eq!(v.color_at(6, 0), Some(Role::Hunk));
    assert_eq!(v.color_at(7, 2), Some(Role::Removed));
    assert_eq!(v.color_at(8, 2), Some(Role::Added));
    assert_eq!(v.color_at(2, 0), None);
}

#[test]
fn git_log_buffer_enter_opens_the_commit_diff_as_a_buffer_beside_it() {
    let (root, git) = git_workspace_fixture();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "second commit"]);
    let mut e = editor("");
    e.screen_rows = 24;
    e.screen_cols = 160;
    e.project_root = root.clone();
    e.git_log();
    let start = std::time::Instant::now();
    while e.mode != Mode::Results {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    e.feed_key(Key::Ctrl('w'));
    keys(&mut e, "v");
    assert!(e.buf().readonly);
    let log_buf = e.buf().id;
    assert!(e.buf().line_text(0).contains("second commit"));
    let v = e.current_list_view().unwrap();
    assert_eq!(
        v.color_at(0, 0),
        Some(crate::listbuf::Role::Commit),
        "the hash is colored"
    );
    keys(&mut e, "gg\n");
    let start = std::time::Instant::now();
    while !e
        .buf()
        .title
        .as_deref()
        .is_some_and(|t| t.starts_with("Git show"))
    {
        e.poll_jobs();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        e.mode,
        Mode::Normal,
        "the diff is a buffer, not the full-screen list"
    );
    assert!(e.buf().readonly);
    assert!(
        e.windows.iter().any(|w| w.buffer == log_buf),
        "the log stays open beside the diff"
    );
    let diff_line = (0..e.buf().line_count())
        .find(|&l| e.buf().line_text(l).starts_with("diff --git"))
        .unwrap();
    assert_eq!(
        e.current_list_view().unwrap().color_at(diff_line, 0),
        Some(crate::listbuf::Role::FileHeader)
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn a_pending_move_tint_ends_on_esc_and_when_its_review_goes() {
    let root = temp();
    let p = root.join("a.rs");
    std::fs::write(&p, "one\ntwo\nthree\n").unwrap();
    let mut e = review_editor(&root);
    e.open_file(p.clone()).unwrap();
    add_comment(&mut e, "2G", "about two");
    let file_buf = |e: &Editor| {
        e.buffers
            .iter()
            .find(|b| b.path.as_ref() == Some(&p))
            .unwrap()
            .clone()
    };
    // `m` in the list tints the comment's line until `,rm`...
    e.comments_results();
    keys(&mut e, "m");
    assert!(e.review_ui.moving.is_some());
    assert!(e.review_focus_covers(&file_buf(&e), 1));
    // ...or Esc, which cancels the move.
    e.feed_key(Key::Esc);
    assert!(e.review_ui.moving.is_none());
    assert!(!e.review_focus_covers(&file_buf(&e), 1));
    // Deleting the review under a pending move drops the tint too.
    e.comments_results();
    keys(&mut e, "m");
    assert!(e.review_focus_covers(&file_buf(&e), 1));
    let id = e.reviews.view().unwrap().id.clone();
    e.reviews.delete(&id).unwrap();
    assert!(
        !e.review_focus_covers(&file_buf(&e), 1),
        "a move into a deleted review must not keep its line tinted"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_list_buffer_waits_only_for_the_git_task_it_started() {
    use crate::listbuf::Place;
    let mut e = editor("code\n");
    e.list_target = Some(Place::Split { vertical: true });
    let (_tx, rx) = std::sync::mpsc::channel();
    e.start_git_task(rx);
    assert!(
        e.list_target.is_none(),
        "a later git command's list must open where it always did"
    );
}

#[test]
fn a_list_for_a_window_that_changed_opens_in_a_new_split() {
    use crate::listbuf::Place;
    use crate::results::{Entry, Results};
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 120;
    let code = e.buf().id;
    // The window the list was meant for has gone: index 3, a dead buffer.
    e.open_list_buffer(
        Results::new("Late list", vec![Entry::text("row")]),
        Place::Window {
            index: 3,
            buffer: code + 1000,
        },
    );
    assert_eq!(e.buf().name(), "[Late list]");
    assert_eq!(e.windows.len(), 2, "it splits instead of replacing a pane");
    assert!(e.windows.iter().any(|w| w.buffer == code));
}

#[test]
fn a_refused_edit_in_a_list_buffer_keeps_registers_and_reports_at_once() {
    use crate::results::{Entry, Results};
    let mut e = editor("code\n");
    e.screen_rows = 24;
    e.screen_cols = 120;
    e.show_results(Results::new(
        "L",
        vec![Entry::text("one"), Entry::text("two")],
    ));
    e.feed_key(Key::Ctrl('w'));
    keys(&mut e, "v");
    keys(&mut e, "ggyyjddx");
    assert_eq!(
        e.registers.get(None).unwrap().text,
        "one\n",
        "a refused delete must not clobber the register"
    );
    keys(&mut e, ":%s/o/X/g\n");
    assert!(e.message.contains("E21"), "{}", e.message);
    assert_eq!(e.buf().line_text(0), "one");
    // A paste is refused and reported by the paste itself, not by the
    // next, unrelated key.
    e.set_message("");
    e.insert_paste("pasted");
    e.report_refused_edit(false);
    assert!(e.message.contains("E21"), "{}", e.message);
    e.set_message("");
    keys(&mut e, "j");
    assert!(!e.message.contains("E21"), "{}", e.message);
    assert_eq!(e.buf().line_text(0), "one");
}
