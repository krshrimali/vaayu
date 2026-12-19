//! System clipboard integration, matching the two-path approach this
//! machine's ~/.config/nvim already uses: local sessions shell out to the
//! desktop clipboard tool (`wl-copy`/`wl-paste` on Wayland, `xclip` on X11);
//! SSH sessions tunnel a *copy* through the terminal via OSC 52 instead,
//! since the remote host has no access to the local machine's clipboard.
//!
//! Paste is never attempted over OSC 52: querying the terminal for its
//! clipboard contents blocks waiting for a reply that most terminals and
//! multiplexers never send (the same reason the nvim config's OSC52 setup
//! only wires up copy and reads paste from its own unnamed register).

use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

/// The browser tab's clipboard, when the web frontend owns the display. The
/// mirror holds the newest text known to be on it, so a machine without a
/// clipboard tool (or one reached through an SSH tunnel) can still paste.
struct WebClipboard {
    send: Box<dyn Fn(&str) + Send + Sync>,
    mirror: Mutex<Option<String>>,
}

static WEB: OnceLock<WebClipboard> = OnceLock::new();

pub fn use_web(send: impl Fn(&str) + Send + Sync + 'static) {
    let _ = WEB.set(WebClipboard {
        send: Box::new(send),
        mirror: Mutex::new(None),
    });
}

pub fn set_web_mirror(text: String) {
    if let Some(web) = WEB.get() {
        *web.mirror.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    }
}

fn is_ssh() -> bool {
    std::env::var_os("SSH_TTY").is_some() || std::env::var_os("SSH_CONNECTION").is_some()
}

/// The first clipboard tool that is installed for the display in use:
/// `wl-copy`/`wl-paste` on Wayland, then `xclip`, then `xsel` on X11 (an
/// XWayland session can use the X11 tools when the Wayland ones are
/// missing). Looked up once.
fn tools() -> Option<&'static Tools> {
    static TOOLS: OnceLock<Option<Tools>> = OnceLock::new();
    TOOLS
        .get_or_init(|| {
            let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
            let x11 = std::env::var_os("DISPLAY").is_some();
            let on = crate::tools::on_path;
            if wayland && on("wl-copy") {
                Some(Tools {
                    copy: ("wl-copy", &[]),
                    paste: ("wl-paste", &["-n"]),
                })
            } else if x11 && on("xclip") {
                Some(Tools {
                    copy: ("xclip", &["-selection", "clipboard"]),
                    paste: ("xclip", &["-selection", "clipboard", "-o"]),
                })
            } else if x11 && on("xsel") {
                Some(Tools {
                    copy: ("xsel", &["--clipboard", "--input"]),
                    paste: ("xsel", &["--clipboard", "--output"]),
                })
            } else if cfg!(target_os = "macos") && on("pbcopy") {
                Some(Tools {
                    copy: ("pbcopy", &[]),
                    paste: ("pbpaste", &[]),
                })
            } else {
                None
            }
        })
        .as_ref()
}

type Cmd = (&'static str, &'static [&'static str]);

struct Tools {
    copy: Cmd,
    paste: Cmd,
}

fn local_copy_cmd() -> Option<Cmd> {
    tools().map(|t| t.copy)
}

fn local_paste_cmd() -> Option<Cmd> {
    tools().map(|t| t.paste)
}

/// Copies `text` to the system clipboard. Never blocks the caller waiting on
/// an external process: over SSH this writes an escape sequence directly and
/// returns; locally it spawns the clipboard tool and detaches (`wl-copy` in
/// particular needs to keep running in the background to *serve* the
/// selection to other apps, so we deliberately don't wait for it to exit).
pub fn copy(text: &str) {
    if cfg!(test) {
        return;
    }
    if let Some(web) = WEB.get() {
        (web.send)(text);
        set_web_mirror(text.to_string());
    } else if is_ssh() {
        copy_osc52(text);
        return;
    }
    if is_ssh() {
        return;
    }
    let Some((cmd, args)) = local_copy_cmd() else {
        // No clipboard tool (a bare console, a container, a missing
        // xclip): the terminal may still take the text over OSC 52.
        if WEB.get().is_none() {
            copy_osc52(text);
        }
        return;
    };
    let text = text.to_string();
    std::thread::spawn(move || {
        if let Ok(mut child) = Command::new(cmd)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    });
}

/// Reads the system clipboard, local sessions only (see module docs for why
/// SSH always returns `None` here). Runs a subprocess synchronously -- fine
/// for an explicit, infrequent user action like `p`, unlike anything on the
/// per-keystroke path.
pub fn paste() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    let local = if is_ssh() { None } else { local_paste() };
    let text = local.or_else(|| {
        WEB.get()
            .and_then(|web| web.mirror.lock().unwrap_or_else(|e| e.into_inner()).clone())
    })?;
    // The source app's own line endings (CRLF, or a lone CR) must become
    // `\n` before a `p`/`P` paste reaches the buffer, which holds `\n`-only
    // text everywhere else.
    Some(crate::buffer::normalize_pasted_eol(&text))
}

/// The primary selection (the text last selected anywhere), for
/// middle-click paste; `None` where there is none (macOS, SSH, no tool).
pub fn paste_primary() -> Option<String> {
    if cfg!(test) || is_ssh() {
        return None;
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let x11 = std::env::var_os("DISPLAY").is_some();
    let on = crate::tools::on_path;
    let (cmd, args): Cmd = if wayland && on("wl-paste") {
        ("wl-paste", &["--primary", "-n"])
    } else if x11 && on("xclip") {
        ("xclip", &["-selection", "primary", "-o"])
    } else if x11 && on("xsel") {
        ("xsel", &["--primary", "--output"])
    } else {
        return None;
    };
    let output = Command::new(cmd)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    (output.status.success() && !text.is_empty())
        .then(|| crate::buffer::normalize_pasted_eol(&text))
}

fn local_paste() -> Option<String> {
    let (cmd, args) = local_paste_cmd()?;
    let output = Command::new(cmd)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn copy_osc52(text: &str) {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    // Cap payload size: most terminals silently ignore an OSC52 sequence
    // past some limit (commonly ~100KB) rather than erroring, so a huge
    // yank would otherwise fail invisibly. Better to skip it with a visible
    // reason than send a truncated/corrupt sequence.
    if encoded.len() > 100_000 {
        return;
    }
    let osc = format!("\x1b]52;c;{}\x07", encoded);
    // Inside tmux a bare OSC 52 is swallowed unless it's wrapped in tmux's
    // passthrough form: `ESC Ptmux; <payload, each ESC doubled> ESC \`.
    // Detect tmux via $TMUX and wrap so the copy actually reaches the
    // outer terminal rather than being dropped by the multiplexer.
    let seq = if std::env::var_os("TMUX").is_some() {
        format!("\x1bPtmux;{}\x1b\\", osc.replace('\x1b', "\x1b\x1b"))
    } else {
        osc
    };
    let _ = write_direct(&seq);
}

fn write_direct(s: &str) -> io::Result<()> {
    let mut out = io::stdout();
    out.write_all(s.as_bytes())?;
    out.flush()
}
