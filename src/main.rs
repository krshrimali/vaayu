mod actions;
mod align;
mod autopairs;
mod breadcrumbs;
mod buffer;
mod cli;
mod clipboard;
mod command;
mod completion;
mod config;
mod conflict;
mod context;
mod diaglines;
mod diff;
mod display;
mod editor;
mod events;
mod expr;
mod far;
mod files;
mod filetree;
mod float;
mod frontend;
mod git_tools;
mod gitdiff;
mod github;
mod gitworkspace;
mod grapheme;
mod graphics;
mod indent;
mod insert;
mod jobs;
mod key;
mod keymap;
mod language;
mod listbuf;
mod log;
mod lsp;
mod markdown;
mod markdown_images;
mod menu;
mod mermaid;
mod minimap;
mod mode;
mod motion;
mod mouse;
mod multicursor;
mod navigation;
mod normal;
mod notes;
mod operator;
mod outline;
mod picker;
mod preview;
mod profile;
mod progress;
mod projects;
mod pty;
mod queryline;
mod quickfix_pane;
mod recovery;
mod registers;
mod render;
mod resources;
mod results;
mod review;
mod review_store;
mod review_toc;
mod schemastore;
mod search;
mod session;
mod shada;
mod snippet;
mod spell;
mod surround;
mod symbols;
mod syntax;
mod task;
mod task_tracker;
mod termlinks;
mod termselect;
mod testrun;
mod textobject;
mod theme;
mod tools;
mod tour;
mod tour_ui;
mod tour_visuals;
mod undofile;
mod vimregex;
mod visual;
mod watcher;
mod web;
mod windows;
mod worktrees;

use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

use crate::config::Config;
use crate::editor::Editor;
use crate::frontend::{Frontend, TerminalFrontend};
use crate::key::Key;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        // Not `print!`, which panics when the reader has gone (`| head`).
        let _ = std::io::Write::write_all(&mut std::io::stdout(), cli::HELP.as_bytes());
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("vaayu {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut web_options = web::Options::parse(&args)?;
    // A directory argument (`vy .`, `vy /abs/project`) becomes the working
    // directory before the editor exists, so the project root, reviews,
    // shada, the web session and language servers all start from it.
    let start = cli::Start::from_arg(match &web_options {
        Some(options) => options.file.as_deref(),
        None => args.first().map(String::as_str),
    });
    start.enter()?;
    if let (cli::Start::Dir(_), Some(options)) = (&start, web_options.as_mut()) {
        // Not a file to hand to a running session or to open.
        options.file = None;
    }

    // A config file that does not parse is reported in the editor (an
    // eprintln here would be wiped by the alternate screen) and the
    // defaults are used.
    let (config, config_error) = match Config::load_checked() {
        Ok(config) => (config, None),
        Err(e) => (Config::default(), Some(e)),
    };
    let mut ed = Editor::new(config);
    // Opened here, not in `Editor::new`, so test fixtures never write to
    // the real user's log.
    ed.open_logger();
    // Panics (any thread) go to the log while it is open; installed before
    // the terminal hook so the terminal is restored first.
    log::install_panic_hook();
    if let Some(options) = &web_options {
        // One browser session per project: hand the file to a running one.
        if web::launch::reuse_running(&ed.project_root, options)? {
            return Ok(());
        }
    }
    if let Err(e) = task_tracker::rollover_overdue(chrono::Local::now().date_naive()) {
        ed.set_message(format!("task rollover: {e}"));
    }
    if let Some(e) = &config_error {
        ed.set_message(format!("{e} — using defaults; fix it and :configreload"));
    }
    // Recorded here, not inside `Editor::new` itself, so every one of
    // the hundreds of `editor("")` test fixtures across the test suite
    // doesn't also litter the real user's recent-projects file with
    // throwaway temp directories.
    projects::record_recent_project(&ed.project_root);
    // Restore persisted registers/history/positions before opening the first
    // file so its cursor is restored and `q:`/`@` see prior state.
    ed.load_shada();
    match start {
        cli::Start::File(path) => ed.open_file(path)?,
        cli::Start::Dir(_) => ed.toggle_file_tree(),
        cli::Start::Empty => {}
    }
    // Every file named on the command line forms the argument list
    // (`:args`, `:next`, `:prev`); the first is opened above. A directory
    // is not a file to step through.
    if web_options.is_none() {
        ed.arglist = args
            .iter()
            .filter(|a| !a.starts_with('-'))
            .map(PathBuf::from)
            .filter(|p| !p.is_dir())
            .collect();
    }

    profile::init();
    if let Some(options) = web_options {
        let mut frontend = web::WebFrontend::start(&mut ed, options)?;
        let result = run(&mut ed, &mut frontend);
        frontend.finish();
        // A signal can stop the session with edits unsaved: their recovery
        // snapshots must outlive it.
        if result.is_ok() && !frontend.interrupted() {
            ed.recovery.cleanup();
        }
        ed.close_logger(&result);
        return result;
    }

    install_panic_hook();
    render::setup_terminal()?;
    let result = run(&mut ed, &mut TerminalFrontend::new());
    render::teardown_terminal()?;
    if result.is_ok() {
        ed.recovery.cleanup();
    }
    ed.close_logger(&result);
    // `:cq` asks for a failing exit status.
    if let (Ok(()), Some(code)) = (&result, ed.exit_code) {
        std::process::exit(code);
    }
    result
}

fn install_panic_hook() {
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = render::teardown_terminal();
        original(info);
    }));
}

fn run<F: Frontend>(ed: &mut Editor, frontend: &mut F) -> anyhow::Result<()> {
    let mut frame_cache = render::FrameCache::new();
    let mut terminal_size = frontend.size()?;

    loop {
        // Trust the OS for the real terminal size each frame rather than only
        // Resize events: over SSH (and some tmux/terminal combinations) a
        // font-zoom's window-change can be dropped or arrive late, which would
        // otherwise leave the UI painted at the stale grid width -- a status bar
        // that no longer spans the screen. TIOCGWINSZ is a cheap ioctl; a
        // transient 0x0 report during a resize is ignored.
        if let Ok(sz) = frontend.size() {
            if sz.0 > 0 && sz.1 > 0 {
                terminal_size = sz;
            }
        }
        if frontend.take_repaint() {
            frame_cache = render::FrameCache::new();
        }
        let (cols, rows) = terminal_size;
        render::prepare_view(ed, cols as usize, rows as usize);
        ed.mermaid.borrow_mut().poll();
        ed.mermaid.borrow_mut().begin_frame();
        ed.markdown_images.borrow_mut().poll();
        ed.markdown_images.borrow_mut().begin_frame();
        profile::mark("adjust_viewport");
        ed.ensure_syntax();
        profile::mark("ensure_syntax");
        ed.update_spell_spans();
        profile::mark("update_spell_spans");
        ed.update_todo_spans();
        profile::mark("update_todo_spans");
        ed.update_injections();
        profile::mark("update_injections");
        ed.update_ghost();
        profile::mark("update_ghost");
        ed.update_diff();
        profile::mark("update_diff");
        ed.sync_diff_scroll();
        profile::mark("sync_diff_scroll");
        ed.ensure_git();
        profile::mark("ensure_git");
        ed.sync_lsp();
        profile::mark("sync_lsp");
        ed.poll_lsp_events();
        profile::mark("poll_lsp_events");
        ed.ensure_markdown_preview(cols as usize);
        profile::mark("ensure_markdown_preview");
        ed.ensure_outline_follow();
        profile::mark("ensure_outline_follow");
        ed.ensure_review_focus();
        profile::mark("ensure_review_focus");
        ed.ensure_sticky_symbols();
        profile::mark("ensure_sticky_symbols");
        render::draw(frontend.output(), ed, cols, rows, &mut frame_cache)?;
        ed.mermaid.borrow_mut().end_frame();
        ed.markdown_images.borrow_mut().end_frame();
        ed.clamp_preview_views();
        profile::mark("draw");
        ed.start_file_scan();
        frontend.service(ed);

        if ed.should_quit {
            frame_cache.cleanup_graphics(frontend.output())?;
            ed.save_shada();
            ed.shutdown_all_terminals();
            break;
        }

        if let Some(since) = ed.pending_jk {
            let full = Duration::from_millis(ed.config.timeoutlen_ms.max(1));
            let elapsed = since.elapsed();
            if elapsed >= full {
                ed.flush_pending_jk();
                continue;
            }
            if frontend.poll(full - elapsed)? {
                let ev = frontend.read()?;
                profile::frame_start();
                if let Some(size) = dispatch_event(ed, ev) {
                    terminal_size = size;
                }
                profile::mark("feed_key");
            } else {
                ed.flush_pending_jk();
            }
            continue;
        }

        if let Some(normal::Awaiting::Leader { since, .. }) = &ed.pending.awaiting {
            let delay = Duration::from_millis(ed.config.whichkey_delay_ms.max(1));
            let elapsed = since.elapsed();
            if elapsed < delay {
                if frontend.poll(delay - elapsed)? {
                    let ev = frontend.read()?;
                    profile::frame_start();
                    if let Some(size) = dispatch_event(ed, ev) {
                        terminal_size = size;
                    }
                    profile::mark("feed_key");
                }
                // Loop back to redraw either way: a handled key may have left
                // Normal mode entirely, and an elapsed wait needs one more
                // frame to actually paint the which-key popup before the
                // plain blocking read below takes over.
                continue;
            }
        }

        // Same shape as the which-key wait above: a pending completion
        // popup whose reveal delay (completion_delay_ms) hasn't elapsed
        // yet needs one more wake-up once it does, purely to redraw --
        // candidates are already computed, this is only what paints. A
        // completion_delay_ms of 0 (the default) makes `elapsed < delay`
        // false immediately, so this is a no-op for anyone who hasn't
        // configured a delay.
        if let Some(since) = ed.completion_since {
            let delay = Duration::from_millis(ed.config.completion_delay_ms);
            let elapsed = since.elapsed();
            if elapsed < delay {
                if frontend.poll(delay - elapsed)? {
                    let ev = frontend.read()?;
                    profile::frame_start();
                    if let Some(size) = dispatch_event(ed, ev) {
                        terminal_size = size;
                    }
                    profile::mark("feed_key");
                }
                continue;
            }
        }

        // No key pending: block on real input, but wake periodically (without
        // redrawing) to check whether a language server sent something on its
        // own. Only actually loop back to the top -- and pay for a redraw --
        // once a key arrives or poll_lsp_events() reports real work; an idle
        // server produces no output here, matching the pre-LSP behavior of
        // blocking quietly for input.
        loop {
            if frontend.poll(IDLE_POLL_INTERVAL)? {
                let ev = frontend.read()?;
                profile::frame_start();
                if let Some(size) = dispatch_event(ed, ev) {
                    terminal_size = size;
                }
                profile::mark("feed_key");
                break;
            }
            // Evaluate every poll (no `||` short-circuit): a continuously
            // outputting terminal / chatty LSP / live job would otherwise
            // starve flush_pending_agent_send, so a queued AI prompt (and its
            // 3s timeout) would never be delivered.
            let mut work = ed.poll_jobs();
            let deferred = ed.graphics.borrow_mut().expired_input();
            for event in deferred {
                if let Some(size) = dispatch_editor_event(ed, event) {
                    terminal_size = size;
                }
                work = true;
            }
            work |= ed.poll_lsp_events();
            work |= ed.poll_terminals();
            work |= ed.tick_terminal_scroll();
            work |= ed.flush_pending_agent_send();
            work |= frontend.service(ed);
            if work {
                break;
            }
            // Wake to redraw if the terminal was resized without a delivered
            // Resize event (see the top-of-loop note) -- otherwise an idle
            // editor would stay painted at the old size until the next key.
            if frontend
                .size()
                .is_ok_and(|sz| sz.0 > 0 && sz.1 > 0 && sz != terminal_size)
            {
                break;
            }
            if ed.syntax_catch_up_due() {
                ed.ensure_syntax();
                profile::mark("idle_syntax_catch_up");
                break;
            }
            // CursorHold: once the cursor has rested, fire the event and (if
            // enabled) illuminate the symbol under it. Only redraws when it
            // actually changed something.
            ed.tick_mouse_hover();
            if ed.poll_cursor_hold() {
                profile::mark("idle_cursor_hold");
                break;
            }
            // A toast just expired: prune it and redraw once so it fades even
            // with no other activity.
            if ed.has_expired_toast() {
                ed.prune_toasts();
                break;
            }
            // The progress stack's spinner advanced, or a task appeared,
            // faded or went.
            if ed.tick_progress() {
                break;
            }
        }
    }

    Ok(())
}

/// How often the main loop wakes up with no key pressed, purely to check
/// whether a language server sent something (diagnostics, a hover/definition
/// reply) with no keystroke to trigger a redraw on its own. A wake-up that
/// finds nothing costs an mpsc try_recv per active client and produces zero
/// output -- only a wake-up that finds real work leads to a redraw.
// Language-server replies otherwise wait for this polling tick before they
// can reach the screen. Ten milliseconds keeps the simple crossterm loop
// responsive without redrawing on empty polls.
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(10);

fn dispatch_event(ed: &mut Editor, ev: Event) -> Option<(u16, u16)> {
    let events = ed.graphics.borrow_mut().filter(ev);
    let mut resized = None;
    for event in events {
        if let Some(size) = dispatch_editor_event(ed, event) {
            resized = Some(size);
        }
    }
    // Before the frame is drawn: a cursor that left the highlighted symbol
    // drops its word highlights now, not one frame later (the old line
    // flashed on every move).
    ed.poll_cursor_hold();
    resized
}

fn dispatch_editor_event(ed: &mut Editor, ev: Event) -> Option<(u16, u16)> {
    ed.note_input_activity();
    if let Event::Resize(cols, rows) = ev {
        return Some((cols, rows));
    }
    if let Event::FocusGained = ev {
        ed.on_focus_gained();
        return None;
    }
    if let Event::Paste(text) = &ev {
        ed.insert_paste(text);
        ed.report_refused_edit(false);
        return None;
    }
    if let Event::Mouse(m) = ev {
        mouse::handle(ed, m);
        ed.report_refused_edit(false);
        return None;
    }
    if let Event::Key(k) = ev {
        ed.chrome_select = None;
        ed.term_select = None;
        // A key between two clicks makes them two single clicks.
        ed.text_last_click = None;
        if k.kind == KeyEventKind::Press || k.kind == KeyEventKind::Repeat {
            // Esc followed quickly by a key arrives as Alt+key (the terminal
            // sends both as one `ESC x` sequence). Outside a terminal pane,
            // which forwards real Alt keys to its program, it means what was
            // typed: Esc, then the key, as in terminal Vim. Otherwise
            // `<Esc>:w` typed fast inserted ":w" and stayed in Insert.
            let mut k = k;
            if k.modifiers.contains(KeyModifiers::ALT)
                && !k.modifiers.contains(KeyModifiers::CONTROL)
                && ed.mode != crate::mode::Mode::Terminal
                && !ed.float_terminal_focused()
                && matches!(
                    k.code,
                    KeyCode::Char(_) | KeyCode::Enter | KeyCode::Backspace
                )
            {
                ed.raw_key = None;
                ed.feed_key(Key::Esc);
                k.modifiers.remove(KeyModifiers::ALT);
            }
            if let Some(key) = Key::from_event(k) {
                ed.raw_key = Some(k);
                ed.feed_key(key);
                ed.raw_key = None;
            } else {
                // Keys the editor has no `Key` for (F-keys, Insert) still
                // belong to a focused terminal.
                ed.forward_unmodeled_terminal_key(k);
            }
        }
    }
    None
}

#[cfg(test)]
mod regression;
#[cfg(test)]
mod vim_parity_tests;
