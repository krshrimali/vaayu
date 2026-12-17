//! Cell-aware pane composition with cached terminal rows.
use crate::{
    buffer::Buffer,
    editor::Editor,
    mode::{CommandKind, Mode, VisualKind},
    windows::{Rect, Window},
};
use crossterm::{
    cursor::{Hide, MoveTo, SetCursorStyle, Show},
    execute, queue,
    style::{
        Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
    },
    terminal::{Clear, ClearType},
};
use std::io::{self, Write};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
#[derive(Clone, Debug)]
struct Glyph {
    cell: usize,
    text: String,
    col: usize,
    width: usize,
}
/// Maps an LSP semantic token type name to a palette index, or `None` to leave
/// the base (tree-sitter) color (e.g. variables/parameters we don't recolor).
pub(crate) fn semantic_index(name: &str) -> Option<u8> {
    Some(match name {
        "keyword" | "modifier" => 0,
        "type" | "class" | "struct" | "enum" | "interface" | "typeParameter" | "namespace" => 1,
        "function" | "method" | "macro" | "decorator" => 2,
        "string" => 3,
        "comment" => 4,
        "number" => 5,
        _ => return None,
    })
}

/// Resolves a semantic-token palette index to a color (theme-aware).
fn semantic_color(ed: &Editor, index: u8) -> Color {
    match index {
        0 => ed.theme.keyword,
        1 => ed.theme.type_,
        2 => ed.theme.function,
        3 => ed.theme.string,
        4 => ed.theme.comment,
        5 => ed.theme.number,
        _ => Color::Reset,
    }
}

/// Node kinds shown in the sticky-scroll header (functions, classes/impls).
pub(crate) const STICKY_KINDS: &[&str] = &[
    "function_item",
    "function_declaration",
    "function_definition",
    "method_declaration",
    "method_definition",
    "impl_item",
    "struct_item",
    "enum_item",
    "trait_item",
    "mod_item",
    "class_declaration",
    "class_definition",
    "interface_declaration",
];
/// Foreground palette for rainbow brackets, cycled by nesting depth.
const RAINBOW: &[Color] = &[
    Color::Yellow,
    Color::Magenta,
    Color::Cyan,
    Color::Green,
    Color::Blue,
    Color::Red,
    Color::DarkYellow,
];

fn rainbow_color(theme: &crate::theme::Theme, depth: usize) -> Color {
    if theme.bg == Color::Reset {
        return RAINBOW[depth % RAINBOW.len()];
    }
    let colors = [
        theme.warning,
        theme.special,
        theme.accent,
        theme.success,
        theme.info,
        theme.error,
        theme.type_,
    ];
    colors[depth % colors.len()]
}

/// Bracket positions `(line, col, depth-palette-index)` for the whole buffer,
/// colored so a matching `(`/`)` pair shares a depth. Cached per `(buffer,
/// edit_seq)`; commas/strings are not skipped (a simple raw scan).
pub(crate) fn rainbow_brackets(ed: &Editor, b: &Buffer) -> std::rc::Rc<Vec<(usize, usize, u8)>> {
    if let Some((bid, seq, v)) = ed.rainbow_cache.borrow().as_ref() {
        if *bid == b.id && *seq == b.edit_seq {
            return v.clone();
        }
    }
    let n = RAINBOW.len() as i32;
    let mut out = Vec::new();
    let mut depth: i32 = 0;
    let (mut line, mut col) = (0usize, 0usize);
    // Brackets inside strings and comments aren't delimiters: skip them (and
    // don't let them affect nesting depth). Only the current buffer has a live
    // tree here, so filtering applies there; other panes color all brackets.
    let skip_ranges: Vec<(usize, usize)> = if b.id == ed.buf().id {
        ed.syntax
            .as_ref()
            .map(|syn| {
                syn.spans_in(0, b.rope.len_bytes())
                    .filter(|(_, _, c)| {
                        matches!(
                            c,
                            crate::syntax::HlClass::Comment | crate::syntax::HlClass::String
                        )
                    })
                    .map(|(s, e, _)| (s, e))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let in_skip = |bpos: usize| skip_ranges.iter().any(|&(s, e)| bpos >= s && bpos < e);
    let mut bytepos = 0usize;
    for ch in b.rope.chars() {
        let blen = ch.len_utf8();
        match ch {
            '\n' => {
                line += 1;
                col = 0;
                bytepos += blen;
                continue;
            }
            '(' | '[' | '{' if !in_skip(bytepos) => {
                out.push((line, col, depth.rem_euclid(n) as u8));
                depth += 1;
            }
            ')' | ']' | '}' if !in_skip(bytepos) => {
                depth = (depth - 1).max(0);
                out.push((line, col, depth.rem_euclid(n) as u8));
            }
            _ => {}
        }
        col += 1;
        bytepos += blen;
    }
    let rc = std::rc::Rc::new(out);
    *ed.rainbow_cache.borrow_mut() = Some((b.id, b.edit_seq, rc.clone()));
    rc
}
#[derive(Clone)]
struct DisplayRow {
    line: usize,
    text: std::rc::Rc<str>,
    glyphs: std::rc::Rc<Vec<Glyph>>,
    start: usize,
    content: u64,
    /// A diagnostic line drawn under `line` (`diagnostics_virtual_lines`)
    /// rather than a row of its text; `glyphs` is then empty.
    virt: Option<std::rc::Rc<crate::diaglines::VirtRow>>,
}

#[derive(Clone, PartialEq, Eq)]
struct LayoutKey {
    buffer: u64,
    revision: u64,
    top: usize,
    wrap_row: usize,
    width: usize,
    rows: usize,
    wrap: bool,
    left: usize,
    tab: usize,
    insert: bool,
    /// Hash of the closed folds, so toggling a fold invalidates the cache.
    folds: u64,
    /// Hash of the diagnostics drawn as lines under the code, 0 when
    /// `diagnostics_virtual_lines` is off.
    virt: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct ViewportRow {
    buffer: u64,
    line: usize,
    start: usize,
    content: u64,
}

type Parts = std::rc::Rc<Vec<(usize, std::rc::Rc<Vec<Glyph>>)>>;
struct CachedViewport {
    key: LayoutKey,
    display: std::rc::Rc<Vec<DisplayRow>>,
    cursor_at: (usize, usize),
    cursor: Option<(usize, usize)>,
}
struct CachedLine {
    revision: u64,
    text: std::rc::Rc<str>,
    parts: Parts,
    content: u64,
}
#[derive(Default)]
pub struct LayoutCache {
    entries: std::collections::HashMap<(u64, usize, usize, bool, usize, usize), CachedLine>,
    next_content: u64,
    viewport: Option<CachedViewport>,
}
impl LayoutCache {
    fn line(
        &mut self,
        b: &Buffer,
        line: usize,
        width: usize,
        wrap: bool,
        left: usize,
        tab: usize,
    ) -> (u64, std::rc::Rc<str>, Parts) {
        let key = (b.id, line, width, wrap, left, tab);
        if let Some(c) = self.entries.get(&key) {
            if c.revision == b.edit_seq {
                return (c.content, c.text.clone(), c.parts.clone());
            }
        }
        let text = b.line_text(line);
        if let Some(c) = self.entries.get_mut(&key) {
            if c.text.as_ref() == text {
                c.revision = b.edit_seq;
                return (c.content, c.text.clone(), c.parts.clone());
            }
        }
        let parts: Parts = std::rc::Rc::new(
            row_parts(&text, width, tab, wrap, left)
                .into_iter()
                .map(|(start, gs)| (start, std::rc::Rc::new(gs)))
                .collect(),
        );
        if self.entries.len() > 2000 {
            self.entries.clear();
        }
        self.next_content = self.next_content.wrapping_add(1);
        let content = self.next_content;
        let text: std::rc::Rc<str> = text.into();
        self.entries.insert(
            key,
            CachedLine {
                revision: b.edit_seq,
                text: text.clone(),
                parts: parts.clone(),
                content,
            },
        );
        (content, text, parts)
    }
}

fn glyphs(text: &str, tabstop: usize) -> Vec<Glyph> {
    let mut out = Vec::new();
    let mut col = 0;
    let mut cells = 0;
    for g in text.graphemes(true) {
        if g == "\t" {
            let width = tabstop.max(1) - cells % tabstop.max(1);
            for offset in 0..width {
                out.push(Glyph {
                    cell: cells + offset,
                    text: " ".into(),
                    col,
                    width: 1,
                });
            }
            cells += width;
        } else {
            let text: String = g
                .chars()
                .map(|c| if c.is_control() { '�' } else { c })
                .collect();
            // Genuinely zero-width graphemes (lone combining marks, ZWJ,
            // ZWSP) must stay width 0 -- forcing them to 1 causes premature
            // wrap and cursor drift. A base char + combining mark grapheme
            // still measures the base's width here, and control chars were
            // already remapped to a width-1 replacement above, so nothing
            // that needs a cell ends up at width 0.
            let width = UnicodeWidthStr::width(text.as_str());
            out.push(Glyph {
                cell: cells,
                text,
                col,
                width,
            });
            cells += width;
        }
        col += g.chars().count();
    }
    out
}
pub fn clip(text: &str, width: usize) -> String {
    clip_tab(text, width, 4)
}
/// `clip` with an explicit tab width, so buffer-derived rows expand tabs at
/// the buffer's own tabstop instead of a hardcoded 4.
fn clip_tab(text: &str, width: usize, tab: usize) -> String {
    let mut s = String::new();
    let mut cells = 0;
    for g in glyphs(text, tab) {
        if cells + g.width > width {
            break;
        }
        s.push_str(&g.text);
        cells += g.width;
    }
    s
}
/// Wraps each line of `text` to `width` cells at spaces (mid-word only
/// when a word is wider than the line), keeping blank lines and leading
/// indentation; continuation rows get a two-space indent.
fn wrap_detail(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        let mut first = true;
        loop {
            let indent = if first { "" } else { "  " };
            let avail = width - indent.len();
            let mut cells = 0;
            let mut cut = rest.len();
            let mut last_space = None;
            for (i, c) in rest.char_indices() {
                let w = UnicodeWidthChar::width(c).unwrap_or(0);
                if cells + w > avail {
                    cut = i;
                    break;
                }
                if c == ' ' && i > 0 {
                    last_space = Some(i);
                }
                cells += w;
            }
            if cut == rest.len() {
                out.push(format!("{indent}{rest}"));
                break;
            }
            let at = last_space
                .filter(|&s| s > 0)
                .unwrap_or(cut.max(rest.chars().next().map_or(1, char::len_utf8)));
            out.push(format!("{indent}{}", rest[..at].trim_end()));
            rest = rest[at..].trim_start();
            first = false;
            if rest.is_empty() {
                break;
            }
        }
    }
    out
}

fn pad(text: &str, width: usize) -> String {
    pad_tab(text, width, 4)
}
fn pad_tab(text: &str, width: usize, tab: usize) -> String {
    let s = clip_tab(text, width, tab);
    let n = UnicodeWidthStr::width(s.as_str());
    format!("{}{}", s, " ".repeat(width.saturating_sub(n)))
}
fn number_width(ed: &Editor, b: &Buffer) -> usize {
    if ed.config.number {
        (b.line_count().to_string().len() + 1).max(4)
    } else {
        0
    }
}
/// Parse a Vim-style `listchars` string (`tab:xy,trail:z`) into
/// `(tab_lead, tab_fill, trail)`, falling back to `>`,`-`,`·` for anything
/// missing or malformed.
pub(crate) fn parse_listchars(s: &str) -> (char, char, char) {
    let (mut lead, mut fill, mut trail) = ('>', '-', '·');
    for item in s.split(',') {
        let Some((key, val)) = item.split_once(':') else {
            continue;
        };
        let mut chars = val.chars();
        match key.trim() {
            "tab" => {
                if let Some(a) = chars.next() {
                    lead = a;
                    fill = chars.next().unwrap_or(a);
                }
            }
            "trail" => {
                if let Some(a) = chars.next() {
                    trail = a;
                }
            }
            _ => {}
        }
    }
    (lead, fill, trail)
}
/// Parse a Vim-style `fillchars` string (`eob:x,vert:y`) into
/// `(end_of_buffer, vertical_separator)`, defaulting to `~` and `│`.
/// The enclosing declaration lines to pin as sticky-scroll context for a pane
/// whose top visible line is `top`. Uses tree-sitter when a grammar is present,
/// else the LSP `documentSymbol` fallback (`Editor::sticky_symbols`), so a
/// grammarless-but-served buffer still gets a context header. Outermost first.
pub(crate) fn sticky_context_lines(ed: &Editor, b: &Buffer, top: usize) -> Vec<usize> {
    let mut lines: Vec<usize> = if let Some(syn) = &ed.syntax {
        let total = b.rope.len_bytes();
        let top_byte = b.line_byte_range(top).0.min(total);
        syn.context_starts(top_byte, STICKY_KINDS)
            .into_iter()
            .map(|sb| {
                let ci = b.rope.byte_to_char(sb.min(total));
                b.pos_from_char_idx(ci).0
            })
            .filter(|&l| l < top)
            .collect()
    } else if ed.sticky_symbols_buffer == Some(b.id) {
        let mut ls: Vec<usize> = ed
            .sticky_symbols
            .iter()
            .filter(|(s, e)| *s < top && *e >= top)
            .map(|(s, _)| *s)
            .collect();
        ls.sort_unstable(); // outermost (smallest start) first
        ls
    } else {
        Vec::new()
    };
    lines.dedup();
    lines
}

/// Conceal spans for one line: for each compiled rule, every match becomes a
/// `(start_col, end_col, cchar)` char-column range (`cchar` = `None` to hide,
/// `Some` to replace the whole match with that one char). Sorted by start.
pub(crate) fn conceal_line_ranges(
    rules: &[(regex::Regex, Option<char>)],
    text: &str,
) -> Vec<(usize, usize, Option<char>)> {
    let mut out = Vec::new();
    for (re, cchar) in rules {
        for m in re.find_iter(text) {
            let a = text[..m.start()].chars().count();
            let z = text[..m.end()].chars().count();
            if z > a {
                out.push((a, z, *cchar));
            }
        }
    }
    out.sort_by_key(|(a, _, _)| *a);
    out
}

/// The 256-color palette index of `color`, or `None` for `Reset` and RGB.
fn ansi_index(color: Color) -> Option<u8> {
    Some(match color {
        Color::Reset | Color::Rgb { .. } => return None,
        Color::Black => 0,
        Color::DarkRed => 1,
        Color::DarkGreen => 2,
        Color::DarkYellow => 3,
        Color::DarkBlue => 4,
        Color::DarkMagenta => 5,
        Color::DarkCyan => 6,
        Color::Grey => 7,
        Color::DarkGrey => 8,
        Color::Red => 9,
        Color::Green => 10,
        Color::Yellow => 11,
        Color::Blue => 12,
        Color::Magenta => 13,
        Color::Cyan => 14,
        Color::White => 15,
        Color::AnsiValue(n) => n,
    })
}

/// Whether the terminal vaayu runs in is known to understand SGR 58
/// (underline color). No form of 58 is safe elsewhere: a terminal without it
/// reads `58;5;N` as separate parameters and takes the 5 as "slow blink", and
/// some parsers (pyte, which the PTY tests use) end the sequence at a `:` and
/// print the rest of `58:5:N` as text. So unknown terminals get a plain
/// underline. tmux parses 58 itself, so it is safe whatever runs outside it.
pub(crate) fn terminal_supports_underline_color() -> bool {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let term = var("TERM");
    let program = var("TERM_PROGRAM");
    set("TMUX")
        || set("KITTY_WINDOW_ID")
        || set("WEZTERM_PANE")
        || set("ALACRITTY_WINDOW_ID")
        || set("GHOSTTY_RESOURCES_DIR")
        || set("WT_SESSION")
        // VTE 0.51.2 (GNOME Terminal, Tilix, ...) added underline colors.
        || var("VTE_VERSION").parse::<u32>().is_ok_and(|v| v >= 5102)
        || ["WezTerm", "ghostty", "iTerm.app", "vscode", "tmux"]
            .iter()
            .any(|p| program.eq_ignore_ascii_case(p))
        || ["kitty", "foot", "alacritty", "wezterm", "ghostty", "contour", "tmux"]
            .iter()
            .any(|t| term.contains(t))
}

/// Sets the underline color with colon-separated sub-parameters
/// (`58:5:N`, `58:2::R:G:B`), the ITU T.416 form every terminal in
/// `terminal_supports_underline_color` accepts, rather than crossterm's
/// `58;5;N`, whose 5 a terminal that skips 58 would read as blink.
struct UnderlineColor(Color);

impl crossterm::Command for UnderlineColor {
    fn write_ansi(&self, f: &mut impl std::fmt::Write) -> std::fmt::Result {
        match (self.0, ansi_index(self.0)) {
            (Color::Rgb { r, g, b }, _) => write!(f, "\x1b[58:2::{r}:{g}:{b}m"),
            (_, Some(n)) => write!(f, "\x1b[58:5:{n}m"),
            _ => f.write_str("\x1b[59m"),
        }
    }

    #[cfg(windows)]
    fn execute_winapi(&self) -> io::Result<()> {
        Ok(())
    }
}

/// Resolve an app-owned highlight background to a stable RGB color. The first
/// sixteen terminal colors are user-remappable, so pairing ANSI white with a
/// named background cannot guarantee contrast (both may be pale).
fn fixed_bg(bg: Color) -> Color {
    let Some(index) = ansi_index(bg) else {
        return bg;
    };
    let (r, g, b) = match index {
        0..=15 => {
            const ANSI: [(u8, u8, u8); 16] = [
                (0, 0, 0),
                (128, 0, 0),
                (0, 128, 0),
                (128, 128, 0),
                (0, 0, 128),
                (128, 0, 128),
                (0, 128, 128),
                (192, 192, 192),
                (128, 128, 128),
                (255, 0, 0),
                (0, 255, 0),
                (255, 255, 0),
                (0, 0, 255),
                (255, 0, 255),
                (0, 255, 255),
                (255, 255, 255),
            ];
            ANSI[index as usize]
        }
        16..=231 => {
            let n = index - 16;
            let level = |v| if v == 0 { 0 } else { 55 + 40 * v };
            (level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        _ => {
            let v = 8 + 10 * (index - 232);
            (v, v, v)
        }
    };
    Color::Rgb { r, g, b }
}

/// Choose the higher-contrast black/white foreground using sRGB relative
/// luminance. Both colors are explicit RGB, independent of terminal remapping.
/// A default background keeps the terminal's default foreground too.
fn contrast_on(bg: Color) -> Color {
    let Color::Rgb { r, g, b } = fixed_bg(bg) else {
        return Color::Reset;
    };
    let linear = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let v = if (luminance + 0.05) / 0.05 >= 1.05 / (luminance + 0.05) {
        0
    } else {
        255
    };
    Color::Rgb { r: v, g: v, b: v }
}

/// Blends `fg` toward `bg` by `pct` percent (0 leaves it alone, 100 makes it
/// `bg`) for the review screen's dimmed, unchanged lines (`:set
/// reviewdim=N`). The SGR "faint" attribute alone renders too close to
/// normal text in several terminals to read as dimmed; an actual color
/// blend reads the same everywhere. A color that cannot be resolved to RGB
/// (`Color::Reset`) is returned unchanged -- the attribute still applies.
fn dim_toward(fg: Color, bg: Color, pct: u8) -> Color {
    let (
        Color::Rgb {
            r: fr,
            g: fgg,
            b: fb,
        },
        Color::Rgb {
            r: br,
            g: bgg,
            b: bb,
        },
    ) = (fixed_bg(fg), fixed_bg(bg))
    else {
        return fg;
    };
    let pct = u32::from(pct.min(100));
    let lerp =
        |f: u8, b: u8| -> u8 { ((u32::from(f) * (100 - pct) + u32::from(b) * pct) / 100) as u8 };
    Color::Rgb {
        r: lerp(fr, br),
        g: lerp(fgg, bgg),
        b: lerp(fb, bb),
    }
}

pub(crate) fn parse_fillchars(s: &str) -> (char, char) {
    let (mut eob, mut vert) = ('~', '│');
    for item in s.split(',') {
        let Some((key, val)) = item.split_once(':') else {
            continue;
        };
        let Some(c) = val.chars().next() else {
            continue;
        };
        match key.trim() {
            "eob" => eob = c,
            "vert" => vert = c,
            _ => {}
        }
    }
    (eob, vert)
}
/// A gutter component, for `statuscolumn` ordering.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GutterComp {
    Fold,
    Diag,
    Git,
    Num,
}
/// Parse `statuscolumn` (space-separated `fold`/`diag`/`git`/`num`) into an
/// ordered component list. Empty → the default order; `Fold` is included only
/// when `foldcolumn` is on (it owns no cell otherwise).
fn parse_statuscolumn(s: &str, foldcolumn: bool) -> Vec<GutterComp> {
    if s.trim().is_empty() {
        let mut v = Vec::new();
        if foldcolumn {
            v.push(GutterComp::Fold);
        }
        v.extend([GutterComp::Diag, GutterComp::Git, GutterComp::Num]);
        return v;
    }
    let mut v = Vec::new();
    for tok in s.split_whitespace() {
        match tok {
            "fold" if foldcolumn => v.push(GutterComp::Fold),
            "fold" => {}
            "diag" | "sign" => v.push(GutterComp::Diag),
            "git" => v.push(GutterComp::Git),
            "num" | "number" => v.push(GutterComp::Num),
            _ => {}
        }
    }
    v
}
fn gutter(ed: &Editor, b: &Buffer, width: usize) -> usize {
    if ed.zen {
        return 0; // focus mode: no line-number/sign gutter
    }
    let foldcol = if ed.config.foldcolumn { 1 } else { 0 };
    (number_width(ed, b) + 2 + foldcol).min(width.saturating_sub(1))
}
fn row_parts(
    text: &str,
    width: usize,
    tab: usize,
    wrap: bool,
    left: usize,
) -> Vec<(usize, Vec<Glyph>)> {
    let width = width.max(1);
    let all = glyphs(text, tab);
    if !wrap {
        let mut cells = 0;
        let mut used = 0;
        let mut out = Vec::new();
        for g in all {
            let end = cells + g.width;
            if cells >= left {
                // Once a glyph doesn't fit at the right margin, stop adding
                // glyphs entirely -- continuing would let a later narrower
                // glyph slip into the gap a skipped wide glyph left, which
                // breaks the cell-to-source-column correspondence (e.g.
                // "AB你C" in width 3 must clip to "AB", not "ABC").
                if used + g.width > width {
                    break;
                }
                used += g.width;
                out.push(g);
            }
            cells = end;
        }
        return vec![(left, out)];
    }
    let mut rows = vec![(0, Vec::new())];
    let mut used = 0;
    let mut total = 0;
    for mut g in all {
        if g.width > width {
            g.text = "�".into();
            g.width = 1;
        }
        if used + g.width > width {
            rows.push((total, Vec::new()));
            used = 0;
        }
        used += g.width;
        total += g.width;
        rows.last_mut().unwrap().1.push(g);
    }
    rows
}
fn layout(
    ed: &Editor,
    b: &Buffer,
    w: &Window,
    width: usize,
    rows: usize,
) -> (std::rc::Rc<Vec<DisplayRow>>, Option<(usize, usize)>) {
    if rows == 0 {
        return (std::rc::Rc::new(Vec::new()), None);
    }
    let key = LayoutKey {
        buffer: b.id,
        revision: b.edit_seq,
        top: w.top,
        wrap_row: w.wrap_row,
        width,
        rows,
        wrap: ed.config.wrap,
        left: w.left,
        tab: b.tabstop,
        insert: matches!(ed.mode, Mode::Insert) && w.cursor.0 >= b.line_count(),
        folds: b.folds_stamp(),
        virt: diag_lines_stamp(ed, b),
    };
    {
        let mut cache = ed.layout_cache.borrow_mut();
        if let Some(cached) = cache.viewport.as_mut().filter(|cached| cached.key == key) {
            if cached.cursor_at != w.cursor {
                cached.cursor_at = w.cursor;
                cached.cursor = display_cursor(&cached.display, w, width);
            }
            return (cached.display.clone(), cached.cursor);
        }
    }
    let mut display = Vec::new();
    let diag_lines = diag_lines_by_line(ed, b);
    // The empty line after a final newline is drawn only while the Insert
    // cursor is on it (just after Enter at the end of the file); otherwise
    // Insert mode would number a line that does not exist.
    let end_line = b
        .line_count()
        .max(if key.insert { b.rope.len_lines() } else { 0 });
    'lines: for line in w.top..end_line {
        // Skip lines hidden inside a closed fold (all but the fold's first row).
        if b.line_hidden(line) {
            continue;
        }
        let (content, text, parts) =
            ed.layout_cache
                .borrow_mut()
                .line(b, line, width, ed.config.wrap, w.left, b.tabstop);
        for (i, (start, gs)) in parts.iter().enumerate() {
            if line == w.top && i < w.wrap_row {
                continue;
            }
            display.push(DisplayRow {
                line,
                text: text.clone(),
                glyphs: gs.clone(),
                start: *start,
                content,
                virt: None,
            });
            if display.len() >= rows {
                break 'lines;
            }
        }
        if let Some(diags) = diag_lines.get(&line) {
            let items = diags
                .iter()
                .map(|d| crate::diaglines::Item {
                    cell: diag_cell(&parts, d.col),
                    severity: d.severity,
                    message: format!(
                        "{:?}{}: {}",
                        d.severity,
                        crate::lsp::code_source_label(d),
                        d.message
                    ),
                    col: d.col,
                })
                .collect();
            for (i, row) in crate::diaglines::rows(items, width).into_iter().enumerate() {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (line, i, &row).hash(&mut h);
                display.push(DisplayRow {
                    line,
                    text: text.clone(),
                    glyphs: std::rc::Rc::new(Vec::new()),
                    start: 0,
                    content: h.finish() | 1 << 63,
                    virt: Some(std::rc::Rc::new(row)),
                });
                if display.len() >= rows {
                    break 'lines;
                }
            }
        }
    }
    let display = std::rc::Rc::new(display);
    let cursor = display_cursor(&display, w, width);
    ed.layout_cache.borrow_mut().viewport = Some(CachedViewport {
        key,
        display: display.clone(),
        cursor_at: w.cursor,
        cursor,
    });
    (display, cursor)
}

/// The diagnostics drawn as lines under the code for `b`, by line: empty
/// unless `diagnostics_virtual_lines` is on.
fn diag_lines_by_line<'a>(
    ed: &'a Editor,
    b: &Buffer,
) -> std::collections::HashMap<usize, Vec<&'a crate::lsp::Diagnostic>> {
    let mut by_line: std::collections::HashMap<usize, Vec<_>> = Default::default();
    if !ed.config.diagnostics_virtual_lines || ed.zen {
        return by_line;
    }
    for d in b
        .path
        .as_ref()
        .and_then(|p| ed.diagnostics.get(p))
        .into_iter()
        .flatten()
    {
        by_line.entry(d.line).or_default().push(d);
    }
    by_line
}

/// Hash of what `diag_lines_by_line` would draw, for the layout cache key.
fn diag_lines_stamp(ed: &Editor, b: &Buffer) -> u64 {
    use std::hash::{Hash, Hasher};
    if !ed.config.diagnostics_virtual_lines || ed.zen {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for d in b
        .path
        .as_ref()
        .and_then(|p| ed.diagnostics.get(p))
        .into_iter()
        .flatten()
    {
        (d.line, d.col, d.severity, &d.message).hash(&mut h);
        d.raw["source"].as_str().hash(&mut h);
        d.raw["code"].to_string().hash(&mut h);
    }
    h.finish() | 1
}

/// The screen cell, within its own row, that char column `col` of a line
/// laid out as `parts` is drawn at; past the end, the cell after the last
/// glyph.
fn diag_cell(parts: &[(usize, std::rc::Rc<Vec<Glyph>>)], col: usize) -> usize {
    for (start, gs) in parts {
        if let Some(g) = gs.iter().find(|g| g.col >= col) {
            return g.cell.saturating_sub(*start);
        }
    }
    parts
        .last()
        .map_or(0, |(_, gs)| gs.iter().map(|g| g.width).sum())
}

fn display_cursor(display: &[DisplayRow], w: &Window, width: usize) -> Option<(usize, usize)> {
    let first = display.iter().position(|row| row.line == w.cursor.0)?;
    let (screen_row, row) = display
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, row)| row.line == w.cursor.0)
        .filter(|(_, row)| row.virt.is_none())
        .filter(|(_, row)| {
            row.glyphs
                .first()
                .is_none_or(|glyph| glyph.col <= w.cursor.1)
        })
        .last()
        .unwrap_or((first, &display[first]));
    let x = row
        .glyphs
        .iter()
        .filter(|glyph| glyph.col < w.cursor.1)
        .map(|glyph| glyph.width)
        .sum::<usize>();
    Some((screen_row, x.min(width.saturating_sub(1))))
}

/// Keeps the cursor within the current viewport after a mouse scroll. Use the
/// drawn rows: wrapped lines can take several rows, and folds can hide lines.
/// Moving the cursor to the visible edge prevents `prepare_view` from undoing
/// the scroll to bring an off-screen cursor back into view.
pub fn clamp_cursor_to_view(ed: &mut Editor) {
    let rects = ed.pane_rects(ed.screen_cols, ed.terminal_rows);
    let rect = rects[ed.active_window.min(rects.len() - 1)];
    let dims = pane_dims(ed, ed.buf(), rect);
    let w = ed.capture_window();
    let (display, _) = layout(ed, ed.buf(), &w, dims.width, dims.rows);
    let (Some(first), Some(last)) = (display.first(), display.last()) else {
        return;
    };
    let line = w.cursor.0.clamp(first.line, last.line);
    let mut line_rows = display
        .iter()
        .filter(|row| row.line == line && row.virt.is_none());
    let Some(first) = line_rows.next() else {
        return;
    };
    let last = line_rows.next_back().unwrap_or(first);
    let mut col = w.cursor.1;
    if ed.config.wrap {
        let start = first.glyphs.first().map_or(0, |g| g.col);
        let end = last.glyphs.last().map_or(0, |g| {
            if g.col + g.text.chars().count() >= ed.buf().line_len(line) {
                ed.buf().line_len(line)
            } else {
                g.col
            }
        });
        // The last visible line may itself be cut off partway through a wrap.
        col = col.clamp(start, end);
    }
    if (line, col) != w.cursor {
        if matches!(ed.mode, Mode::Insert) {
            ed.set_cursor_insert(line, col);
        } else {
            ed.set_cursor(line, col);
        }
    }
}

pub fn prepare_view(ed: &mut Editor, cols: usize, rows: usize) {
    ed.screen_cols = cols;
    ed.terminal_rows = rows;
    ed.sync_tour_layout(cols, rows);
    // A cursor left inside a closed fold (by any motion that isn't fold-aware)
    // snaps to the fold's first, visible line before the viewport is captured.
    ed.clamp_cursor_folds();
    ed.store_window();
    ed.sync_file_tree();
    let rects = ed.pane_rects(cols, rows);
    // Keep the sidebar viewports following their cursors (the panes scroll
    // independently of the buffer). Each sidebar knows only its own cursor;
    // the pane height lives here in the render pipeline.
    let tree_h = ed
        .windows
        .iter()
        .zip(&rects)
        .find_map(|(w, r)| w.file_tree.then_some(r.height));
    if let (Some(h), Some(t)) = (tree_h, ed.file_tree.as_mut()) {
        t.ensure_visible(h.saturating_sub(crate::filetree::HEADER_ROWS));
    }
    let outline_h = ed
        .windows
        .iter()
        .zip(&rects)
        .find_map(|(w, r)| w.outline.then_some(r.height));
    // A `/` query is typed only while the outline has focus: a click or a
    // command that moved focus elsewhere drops it the way Esc does, so its
    // prompt doesn't linger in the sidebar.
    let outline_focused = ed.active_outline();
    if let Some(o) = ed.outline.as_mut().filter(|o| o.search_input.is_some()) {
        if !outline_focused {
            o.search_input = None;
            o.cursor = o.search_origin;
        }
    }
    if let (Some(h), Some(o)) = (outline_h, ed.outline.as_mut()) {
        // A `/` prompt covers the last row.
        let h = if o.search_input.is_some() && h > 1 {
            h - 1
        } else {
            h
        };
        o.ensure_visible(h);
    }
    ed.sync_quickfix_window();
    let qf_h = ed
        .windows
        .iter()
        .zip(&rects)
        .find_map(|(w, r)| w.quickfix.then_some(r.height));
    if let Some(h) = qf_h {
        let (cursor, len) = ed
            .quickfix
            .as_ref()
            .map_or((0, 0), |r| (r.cursor, r.entries.len()));
        ed.qf_pane.ensure_visible(
            cursor,
            len,
            h.saturating_sub(crate::quickfix_pane::HEADER_ROWS),
        );
    }
    let toc_rect = ed
        .windows
        .iter()
        .zip(&rects)
        .find_map(|(w, r)| w.review_toc.then_some(*r));
    if let (Some(r), Some(t)) = (toc_rect, ed.review_toc.as_mut()) {
        let body = t.layout(r.width, r.height).body;
        t.ensure_visible(body);
    }
    let terminal_rects: Vec<(u64, usize, usize)> = ed
        .windows
        .iter()
        .zip(rects.iter())
        .filter_map(|(w, r)| {
            let body = terminal_body_rect(ed, *r);
            w.terminal.map(|id| (id, body.height, body.width))
        })
        .collect();
    for (id, height, width) in terminal_rects {
        if let Some(pty) = ed.terminals.iter_mut().find(|p| p.id == id) {
            pty.resize(height as u16, width as u16);
        }
    }
    if let Some(crate::float::Float {
        body: crate::float::FloatBody::Terminal { terminal_id },
        ..
    }) = &ed.float
    {
        let h = ((rows * 2 / 3)
            .clamp(6, 24)
            .min(rows.saturating_sub(5).max(1))) as u16;
        let w = crate::float::outer_width(cols).saturating_sub(2).max(1) as u16;
        if let Some(pty) = ed.terminals.iter_mut().find(|p| p.id == *terminal_id) {
            pty.resize(h, w);
        }
    }
    let rect = rects[ed.active_window.min(rects.len() - 1)];
    // Use the same content geometry as rendering and mouse hit-testing.
    let dims = pane_dims(ed, ed.buf(), rect);
    let count = dims.rows.max(1);
    ed.screen_rows = count;
    let width = dims.width;
    ed.view_width = width;
    let mut w = ed.capture_window();
    if !ed.config.wrap {
        let cells = glyphs(&ed.buf().line_text(w.cursor.0), ed.buf().tabstop)
            .iter()
            .filter(|g| g.col < w.cursor.1)
            .map(|g| g.width)
            .sum::<usize>();
        if cells < w.left {
            w.left = cells;
        } else if cells >= w.left + width {
            w.left = cells - width + 1;
        }
        w.wrap_row = 0;
    }
    if w.cursor.0 < w.top {
        w.top = w.cursor.0;
        w.wrap_row = 0;
    }
    if layout(ed, ed.buf(), &w, width, count).1.is_none() {
        if w.cursor.0 >= w.top && w.cursor.0 - w.top < count {
            w.top = w.cursor.0;
        } else {
            w.top = w.cursor.0.saturating_sub(count / 2);
        }
        w.wrap_row = 0;
        if layout(ed, ed.buf(), &w, width, count).1.is_none() {
            w.top = w.cursor.0;
            let text = ed.buf().line_text(w.cursor.0);
            let cells = glyphs(&text, ed.buf().tabstop)
                .iter()
                .filter(|g| g.col < w.cursor.1)
                .map(|g| g.width)
                .sum::<usize>();
            w.wrap_row = (cells / width).saturating_sub(count / 2);
        }
    }
    let b = ed.buf_mut();
    b.top_line = w.top;
    b.top_wrap = w.wrap_row;
    b.left_col = w.left;
    ed.store_window();
    // Mirror the view and cursor just settled here into the other diff pane
    // now, not on the next frame, so a `Ctrl-w` right after a motion lands
    // on the matching line (the main loop's earlier call saw the old cursor).
    ed.sync_diff_scroll();
}
type Selection = Option<((usize, usize), (usize, usize), VisualKind)>;
/// (selected, searched, doc-highlighted, foreground color, diagnostic
/// underline color) for one glyph run in a rendered row.
type GlyphStyle = (
    bool,
    bool,
    bool,
    bool,
    Color,
    Option<Color>,
    bool,
    bool,
    Option<Color>,
    bool,
);
#[derive(Clone, PartialEq, Eq, Hash)]
struct RowSignature {
    buffer: u64,
    /// Identity of the immutable glyph vector for this exact rendered line.
    /// Unchanged lines keep their Rc when another line advances the global
    /// revision, so a one-line edit does not invalidate the whole viewport.
    content: u64,
    syntax: u64,
    line: usize,
    start: usize,
    width: usize,
    gutter: usize,
    current: bool,
    /// The active window's cursor line with `cursorline` on — this row gets a
    /// tinted background. Part of the cache key so it repaints as the cursor
    /// moves and differs between an active and an inactive split.
    cursorline: bool,
    /// This row is a differing line in diff mode (row-level highlight).
    diff_line: bool,
    /// This row is within the active code tour's highlighted step range.
    tour_hl: bool,
    tour_annotation_hl: bool,
    tour_label: Option<String>,
    tour_diff: i8,
    /// Review comment text after this line, the mark's kind (0 = none) and
    /// whether the line belongs to the comment being written or viewed.
    review_text: Option<String>,
    review_kind: u8,
    review_hl: bool,
    /// Dimmed by the review screen's focus mode (`crate::review_toc`).
    review_dim: bool,
    /// The `colorcolumn` ruler column (0 = off). In the key so toggling or
    /// moving the ruler repaints cached rows.
    colorcolumn: usize,
    /// `list` (listchars) state — in the key so toggling repaints cached rows.
    list: bool,
    relative: Option<usize>,
    selection: Selection,
    search: Option<(String, bool, bool)>,
    /// Char-column ranges on this exact line from `document_highlights`
    /// (see `draw_pane`'s `doc_highlighted` gate and range-clipping
    /// comment), so the row cache invalidates when they change.
    doc_ranges: Vec<(usize, usize)>,
    /// Document-color literal spans on this row with their RGB, so a color
    /// change (or new documentColor response) repaints the row.
    color_ranges: Vec<(usize, usize, (u8, u8, u8))>,
    /// Whether `colorswatch` is on (paints color literals as background chips),
    /// so toggling `:set colorswatch` repaints rows that carry color literals.
    color_swatch: bool,
    /// Rainbow bracket `(col, depth)` on this row (empty when disabled).
    rainbow: Vec<(usize, u8)>,
    /// Semantic-token `(start, end, palette)` spans on this row.
    sem_ranges: Vec<(usize, usize, u8, bool, bool)>,
    /// Misspelled-word char ranges on this row (for the spell underline).
    spell_ranges: Vec<(usize, usize)>,
    /// TODO/FIXME/etc. keyword ranges on this row `(start, end, color index)`.
    todo_ranges: Vec<(usize, usize, u8)>,
    /// Injected-language syntax spans on this row `(start, end, class)`, so a
    /// fence-marker edit that recolors an otherwise-unchanged line repaints it.
    inject_ranges: Vec<(usize, usize, crate::syntax::HlClass)>,
    /// Conceal spans on this row `(start_col, end_col, cchar)` — empty on the
    /// revealed cursor line, so moving onto/off a line repaints it.
    conceal: Vec<(usize, usize, Option<char>)>,
    /// Inline ghost-text suggestion drawn after this row's content, or `None`.
    ghost: Option<String>,
    /// The line-blame virtual text for this exact row, when `blame_toggle`
    /// is on and this is the buffer's current line -- `None` otherwise,
    /// so the cache invalidates correctly across toggling, cursor moves,
    /// and the async blame data first arriving.
    blame: Option<String>,
    /// This row's code-lens virtual text (titles of every lens whose range
    /// starts on this line, joined), or `None` -- see the `code_lens`
    /// local in `draw_pane` for why it's computed once per row rather
    /// than filtered out of `ed.code_lenses` at paint time.
    code_lens: Option<String>,
    /// `(col, label)` inlay hints on this exact row, sorted by `col` --
    /// see the `line_hints` local in `draw_pane` for where these get
    /// spliced into the glyph run instead of appended after it.
    inlay_hints: Vec<(usize, String)>,
    /// Char-column ranges on this exact row carrying a diagnostic, with
    /// its severity (for the underline color) -- see `diag_ranges` in
    /// `draw_pane`, built the same clip-to-this-line way `doc_ranges`
    /// already is.
    diag_ranges: Vec<(usize, usize, crate::lsp::Severity)>,
    /// This row's own diagnostic message as virtual text (current line
    /// only, and only when `diagnostics_virtual_text` and the
    /// Insert-mode update policy both allow it right now) -- `None`
    /// otherwise.
    diag_text: Option<String>,
    marker: char,
    sign: char,
    /// Foldcolumn marker for this row (`+`/`-`/space, or `\0` when off) -- in
    /// the key so toggling a fold repaints its start row's gutter marker.
    fold_marker: char,
    /// `,gd` diff overlay: this row's changed-word char-column ranges
    /// and any HEAD line(s) removed immediately before it -- see the
    /// `word_diff_ranges`/`deleted_before` locals in `draw_pane`.
    word_diff_ranges: Vec<(usize, usize)>,
    deleted_before: Vec<String>,
    /// Columns of secondary cursors (multiple cursors) on this row.
    cursors: Vec<usize>,
}
pub struct FrameCache {
    uploads: crate::graphics::Uploads,
    rows: Vec<Vec<u8>>,
    scratch: Vec<Vec<u8>>,
    dims: (u16, u16),
    /// Rendered row bodies keyed by semantic content rather than screen
    /// position. Scrolling can then move a line to another terminal row
    /// without rebuilding all of its styling and glyph runs.
    composed: std::collections::HashMap<RowSignature, Vec<u8>>,
    logical: Vec<Option<RowSignature>>,
    viewport: Vec<ViewportRow>,
    /// A Results-list or file-picker preview pane's source lines, keyed by
    /// path and validated against the file's own mtime -- without this,
    /// `cached_preview_source` would re-read and re-split the whole file
    /// from disk on every single frame the preview stays open on it (a
    /// cursor move within the *same* file, an unrelated redraw elsewhere
    /// on screen, scrolling the preview itself), not just when the
    /// selection actually moves to a different file. Cleared outright
    /// once it grows past a small bound rather than tracked as an LRU --
    /// the same simple "clear when it gets too big" policy `LayoutCache`
    /// already uses for its own per-line cache.
    preview_source:
        std::collections::HashMap<std::path::PathBuf, (std::time::SystemTime, Vec<String>)>,
    /// Composed rows contain explicit highlight colors, including inactive
    /// panes whose syntax stamp does not change on a colorscheme switch.
    theme: Option<crate::theme::Theme>,
    /// The theme `(bg, fg)` the on-screen rows were painted with (see
    /// `paint_base`); a change repaints every row.
    base: Option<(Color, Color)>,
}
impl FrameCache {
    pub fn new() -> Self {
        Self {
            uploads: Default::default(),
            rows: Vec::new(),
            scratch: Vec::new(),
            dims: (0, 0),
            composed: Default::default(),
            logical: Vec::new(),
            viewport: Vec::new(),
            preview_source: Default::default(),
            theme: None,
            base: None,
        }
    }
    pub fn cleanup_graphics(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.uploads.delete_unused(out, &[])
    }
}

impl RowSignature {
    fn same_scroll_content(&self, other: &Self) -> bool {
        let mut a = self.clone();
        let mut b = other.clone();
        // Moving the viewport changes which line owns the active-line gutter
        // color. That line is repainted after the terminal scroll; it should
        // not prevent detecting that every other row shifted intact.
        a.current = false;
        b.current = false;
        a == b
    }
}

/// Returns a positive amount when content moved upward (terminal SU), or a
/// negative amount when it moved downward (SD). Require all but at most two
/// overlapping rows to agree; those two are the old and new active rows.
fn detect_scroll(
    old: &[Option<RowSignature>],
    new: &[Option<RowSignature>],
    body: usize,
) -> Option<isize> {
    if old.len() < body || new.len() < body {
        return None;
    }
    for amount in 1..body {
        let overlap = body - amount;
        if overlap < 3 {
            break;
        }
        let up = (0..overlap)
            .filter(|y| match (&new[*y], &old[*y + amount]) {
                (Some(a), Some(b)) => a.same_scroll_content(b),
                _ => false,
            })
            .count();
        if up >= overlap.saturating_sub(2) {
            return Some(amount as isize);
        }
        let down = (0..overlap)
            .filter(|y| match (&new[*y + amount], &old[*y]) {
                (Some(a), Some(b)) => a.same_scroll_content(b),
                _ => false,
            })
            .count();
        if down >= overlap.saturating_sub(2) {
            return Some(-(amount as isize));
        }
    }
    None
}

fn detect_view_scroll(old: &[ViewportRow], new: &[ViewportRow]) -> Option<isize> {
    let body = old.len().min(new.len());
    for amount in 1..body {
        let overlap = body - amount;
        if overlap < 3 {
            break;
        }
        if new[..overlap] == old[amount..amount + overlap] {
            return Some(amount as isize);
        }
        if new[amount..amount + overlap] == old[..overlap] {
            return Some(-(amount as isize));
        }
    }
    None
}

fn emit_scroll<W: Write>(out: &mut W, top: usize, body: usize, shift: isize) -> io::Result<()> {
    let amount = shift.unsigned_abs();
    write!(
        out,
        "\x1b[{};{}r\x1b[{};1H\x1b[{}{}\x1b[r",
        top + 1,
        top + body,
        top + 1,
        amount,
        if shift > 0 { 'M' } else { 'L' }
    )?;
    out.flush()
}
/// Paints the open context menu (`crate::menu`): a bordered list with the
/// selected row highlighted, disabled rows and key hints dimmed, and a
/// scroll mark on the right border when the list is longer than the box.
fn draw_menu(frame: &mut [Vec<u8>], ed: &Editor, width: usize, height: usize) -> io::Result<()> {
    let Some(menu) = &ed.context_menu else {
        return Ok(());
    };
    let r = menu.rect(width, height);
    if r.width < 4 || r.height < 3 {
        return Ok(());
    }
    let bg = fixed_bg(ed.theme.float_bg);
    let fg = contrast_on(bg);
    let dim = ed.theme.comment;
    let sel_bg = fixed_bg(ed.theme.selection_bg);
    let inner = r.width - 2;
    let rows = r.height - 2;
    let top_label = menu
        .title
        .as_ref()
        .map(|t| clip(&format!(" {t} "), inner))
        .unwrap_or_default();
    let top = format!(
        "╭{}{}╮",
        top_label,
        "─".repeat(inner.saturating_sub(top_label.width()))
    );
    let bottom = format!("╰{}╯", "─".repeat(inner));
    let border = |row: &mut Vec<u8>, y: usize, text: &str| {
        queue!(
            row,
            MoveTo(r.x as u16, y as u16),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(bg),
            SetForegroundColor(dim),
            Print(text),
            ResetColor
        )
    };
    if let Some(row) = frame.get_mut(r.y) {
        border(row, r.y, &top)?;
    }
    let more = menu.items.len() > rows;
    let thumb = if more {
        let max_top = menu.items.len() - rows;
        Some(menu.top * (rows - 1) / max_top.max(1))
    } else {
        None
    };
    for k in 0..rows {
        let y = r.y + 1 + k;
        let Some(row) = frame.get_mut(y) else {
            continue;
        };
        let i = menu.top + k;
        let right = if thumb == Some(k) { "┃" } else { "│" };
        queue!(
            row,
            MoveTo(r.x as u16, y as u16),
            SetAttribute(Attribute::Reset),
            SetBackgroundColor(bg),
            SetForegroundColor(dim),
            Print("│")
        )?;
        match menu.items.get(i) {
            Some(item) if matches!(item.cmd, crate::menu::Cmd::Separator) => {
                queue!(row, Print("─".repeat(inner)))?;
            }
            Some(item) => {
                let selected = menu.selected == Some(i);
                let row_bg = if selected { sel_bg } else { bg };
                let row_fg = if !item.enabled {
                    dim
                } else if selected {
                    contrast_on(sel_bg)
                } else {
                    fg
                };
                let hint_w = item.hint.width();
                let label_w = inner.saturating_sub(2 + if hint_w > 0 { hint_w + 2 } else { 0 });
                let label = pad(&item.label, label_w);
                queue!(
                    row,
                    SetBackgroundColor(row_bg),
                    SetForegroundColor(row_fg),
                    Print(" "),
                    Print(&label)
                )?;
                let used = 1 + label.width();
                if hint_w > 0 && used + hint_w < inner {
                    queue!(
                        row,
                        SetForegroundColor(if selected { row_fg } else { dim }),
                        Print(" ".repeat(inner - used - hint_w - 1)),
                        Print(&item.hint),
                        Print(" ")
                    )?;
                } else {
                    queue!(row, Print(" ".repeat(inner.saturating_sub(used))))?;
                }
            }
            None => {
                queue!(row, Print(" ".repeat(inner)))?;
            }
        }
        queue!(
            row,
            SetBackgroundColor(bg),
            SetForegroundColor(dim),
            Print(right),
            ResetColor,
            SetAttribute(Attribute::Reset)
        )?;
    }
    if let Some(row) = frame.get_mut(r.y + r.height - 1) {
        border(row, r.y + r.height - 1, &bottom)?;
    }
    Ok(())
}
/// Overlays live toast notifications (newest at top) in the top-right corner,
/// each on its own row over the pane content. No-op when disabled/empty.
fn draw_toasts(frame: &mut [Vec<u8>], ed: &Editor, width: usize, height: usize) -> io::Result<()> {
    if !ed.config.notifications || ed.toasts.is_empty() || width < 12 || height < 2 {
        return Ok(());
    }
    let ttl = std::time::Duration::from_secs(4);
    let live: Vec<&String> = ed
        .toasts
        .iter()
        .filter(|(t, _)| t.elapsed() < ttl)
        .map(|(_, m)| m)
        .collect();
    // Newest first, capped so toasts never cover the whole screen.
    let show = live.len().min(5).min(height.saturating_sub(1));
    let box_w = (width / 3).clamp(20, 50).min(width.saturating_sub(2));
    for (i, msg) in live.iter().rev().take(show).enumerate() {
        let text = format!(" {} ", clip(msg, box_w.saturating_sub(2)));
        plain_row(frame, i, width - box_w, box_w, &text, ed.theme.selection_bg)?;
    }
    Ok(())
}
/// The progress stack (`src/progress.rs`): one row per running or recently
/// finished job, right-aligned in the bottom-right corner of the pane area
/// just above the status line, newest at the bottom. Rows share one width
/// so the block's left edge is straight; the source is right-aligned and
/// dimmed. Uses at most half the pane area's rows.
fn draw_progress(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    width: usize,
    height: usize,
) -> io::Result<()> {
    if !ed.config.progress || width < 24 || height < 4 {
        return Ok(());
    }
    let rows = ed.progress.rows(std::time::Instant::now());
    if rows.is_empty() {
        return Ok(());
    }
    let root = ed.layout_root_rect(width, height);
    let status_row = usize::from(!ed.zen && !ed.config.global_statusline);
    let usable = root.height.saturating_sub(status_row);
    let show = rows.len().min(usable / 2);
    if show == 0 {
        return Ok(());
    }
    let bottom = root.y + usable - 1;
    let rows = &rows[rows.len() - show..];
    // " ✓ text  source "
    let needed = rows
        .iter()
        .map(|r| {
            let src = UnicodeWidthStr::width(r.source.as_str());
            4 + UnicodeWidthStr::width(r.text.as_str()) + if src > 0 { src + 2 } else { 0 }
        })
        .max()
        .unwrap_or(0);
    let box_w = needed.min((width * 2 / 5).clamp(24, 60)).min(width);
    let x = width - box_w;
    for (i, r) in rows.iter().enumerate() {
        let y = bottom + 1 + i - show;
        let Some(line) = frame.get_mut(y) else {
            continue;
        };
        use crate::progress::Phase;
        let (icon, icon_fg, text_fg) = match r.phase {
            Phase::Active(c) => (c, ed.theme.accent, Color::Reset),
            Phase::Done { ok: true } => ('✓', ed.theme.success, Color::Reset),
            Phase::Done { ok: false } => ('✗', ed.theme.error, Color::Reset),
            Phase::Fading { ok } => (if ok { '✓' } else { '✗' }, ed.theme.muted, ed.theme.muted),
            Phase::More => (' ', ed.theme.muted, ed.theme.muted),
        };
        // Leave the source its full width and clip the text first; only a
        // source wider than the whole box gets clipped itself.
        let src = clip(&r.source, box_w.saturating_sub(5));
        let src_w = UnicodeWidthStr::width(src.as_str());
        let text_w = box_w.saturating_sub(4 + if src_w > 0 { src_w + 2 } else { 0 });
        queue!(
            line,
            MoveTo(x as u16, y as u16),
            SetBackgroundColor(Color::Reset),
            Print(" "),
            SetForegroundColor(icon_fg),
            Print(icon),
            Print(" "),
            SetForegroundColor(text_fg),
            Print(pad(&r.text, text_w)),
            SetForegroundColor(ed.theme.muted),
            Print(if src_w > 0 {
                format!("  {src} ")
            } else {
                " ".into()
            }),
            ResetColor,
            SetAttribute(Attribute::Reset)
        )?;
    }
    Ok(())
}
fn plain_row(
    rows: &mut [Vec<u8>],
    y: usize,
    x: usize,
    width: usize,
    text: &str,
    bg: Color,
) -> io::Result<()> {
    if let Some(row) = rows.get_mut(y) {
        let bg = fixed_bg(bg);
        let fg = contrast_on(bg);
        queue!(
            row,
            MoveTo(x as u16, y as u16),
            SetBackgroundColor(bg),
            SetForegroundColor(fg),
            Print(pad(text, width)),
            ResetColor,
            SetAttribute(Attribute::Reset)
        )?;
    }
    Ok(())
}

/// A chrome row (statusline, message line) the mouse can select text from.
/// `draw` records one per selectable row it paints, so the mouse handler
/// hit-tests and copies exactly the text that is on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectableRow {
    pub y: usize,
    pub x: usize,
    pub width: usize,
    /// The row's text, already padded or clipped to `width` cells.
    pub text: String,
}

impl SelectableRow {
    /// The text covering screen columns `[from, to)`, clamped to the row.
    /// A wide glyph belongs to the range its first cell falls in.
    pub fn slice(&self, from: usize, to: usize) -> String {
        let (from, to) = (
            from.saturating_sub(self.x),
            to.saturating_sub(self.x).min(self.width),
        );
        let mut out = String::new();
        let mut cell = 0;
        for g in self.text.graphemes(true) {
            if cell >= to {
                break;
            }
            if cell >= from {
                out.push_str(g);
            }
            cell += g.width();
        }
        out
    }

    /// The `[start, end)` screen columns of the whitespace-delimited word
    /// under column `x`, or `None` over a blank.
    pub fn word_at(&self, x: usize) -> Option<(usize, usize)> {
        let mut cells = Vec::new();
        let mut cell = self.x;
        for g in self.text.graphemes(true) {
            let w = g.width();
            cells.push((cell, cell + w, g.trim().is_empty()));
            cell += w;
        }
        let i = cells.iter().position(|&(s, e, _)| x >= s && x < e)?;
        if cells[i].2 {
            return None;
        }
        let start = cells[..i].iter().rposition(|c| c.2).map_or(0, |j| j + 1);
        let end = cells[i..]
            .iter()
            .position(|c| c.2)
            .map_or(cells.len(), |j| i + j);
        Some((cells[start].0, cells[end - 1].1))
    }
}

/// Paints a selectable chrome row like `plain_row`, records it in
/// `ed.selectable_rows`, and highlights any mouse selection on it.
fn selectable_row(
    rows: &mut [Vec<u8>],
    ed: &Editor,
    y: usize,
    x: usize,
    width: usize,
    text: &str,
    bg: Color,
) -> io::Result<()> {
    let row = SelectableRow {
        y,
        x,
        width,
        text: pad(text, width),
    };
    plain_row(rows, y, x, width, &row.text, bg)?;
    if let Some((from, to)) = ed.chrome_select.as_ref().and_then(|s| s.span_on(y)) {
        let (from, to) = (from.max(x), to.min(x + width));
        if from < to {
            let picked = row.slice(from, to);
            plain_row(
                rows,
                y,
                from,
                picked.width(),
                &picked,
                ed.theme.selection_bg,
            )?;
        }
    }
    ed.selectable_rows.borrow_mut().push(row);
    Ok(())
}

/// Where a pane's minimap strip sits on screen, and which lines the pane
/// shows. Shared by drawing and the mouse so they agree on geometry.
pub(crate) struct MinimapRect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub rows: usize,
    pub visible: (usize, usize),
}

pub(crate) fn minimap_rect(ed: &Editor, b: &Buffer, w: &Window, r: Rect) -> Option<MinimapRect> {
    let PaneDims {
        gw,
        map_w,
        width,
        top_off,
        rows,
    } = pane_dims(ed, b, r);
    if map_w == 0 || rows == 0 {
        return None;
    }
    let (display, _) = layout(ed, b, w, width, rows);
    let first = display.first().map(|d| d.line).unwrap_or(0);
    let last = display.last().map(|d| d.line).unwrap_or(first);
    Some(MinimapRect {
        x: r.x + gw + width,
        y: r.y + top_off,
        width: map_w,
        rows,
        visible: (first, last),
    })
}

/// Draw the winbar into a pane's top row: the breadcrumb path
/// `dir › dir › file › outer symbol › inner symbol`, each segment recorded
/// in `Editor::winbar_hits` so a click opens its dropdown
/// (`crate::breadcrumbs`). Folders that do not fit are dropped from the
/// left first, behind a `…`.
fn draw_winbar(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    b: &Buffer,
    w: &Window,
    r: Rect,
    pane: usize,
) -> io::Result<()> {
    use crate::breadcrumbs::{Hit, Target};
    struct Seg {
        text: String,
        dim: bool,
        bold: bool,
        target: Target,
    }
    let seg = |text: String, dim: bool, target: Target| Seg {
        text,
        dim,
        bold: false,
        target,
    };
    let special = if ed.tour_visuals.preview_buffer == Some(b.id) {
        Some(format!("[Tour {}]", ed.tour_visuals.view.label()))
    } else if ed
        .tour_explanation
        .is_some_and(|focus| focus.explanation_buffer == b.id)
    {
        Some("[Tour explanation]".to_string())
    } else {
        None
    };
    let scopes = crate::breadcrumbs::scopes(ed, b, w.cursor.0);
    let scopes: &[crate::syntax::Scope] = scopes.as_deref().map_or(&[], |v| v.as_slice());
    let mut dirs: Vec<Seg> = Vec::new();
    let mut tail: Vec<Seg> = Vec::new();
    match (special, &b.path) {
        (None, Some(path)) => {
            let base: &std::path::Path = if path.starts_with(&ed.project_root) {
                &ed.project_root
            } else {
                std::path::Path::new("/")
            };
            let rel = path.strip_prefix(base).unwrap_or(path);
            let mut acc = base.to_path_buf();
            if let Some(parent) = rel.parent() {
                for c in parent.components() {
                    acc.push(c);
                    if let std::path::Component::Normal(name) = c {
                        dirs.push(seg(
                            name.to_string_lossy().into_owned(),
                            true,
                            Target::Dir(acc.clone()),
                        ));
                    }
                }
            }
            let name = path
                .file_name()
                .map_or_else(|| b.name(), |n| n.to_string_lossy().into_owned());
            tail.push(seg(
                name,
                false,
                Target::Symbols {
                    parent: None,
                    current: scopes.first().map(|s| s.start),
                },
            ));
        }
        (special, _) => tail.push(seg(special.unwrap_or_else(|| b.name()), false, Target::Bar)),
    }
    for (i, s) in scopes.iter().enumerate() {
        tail.push(seg(
            clip(&s.label, 40),
            false,
            Target::Symbols {
                parent: i.checked_sub(1).map(|p| scopes[p].start),
                current: Some(s.start),
            },
        ));
    }
    if let Some(last) = tail.last_mut() {
        last.bold = true;
    }
    const SEP: &str = " › ";
    let width_of = |v: &[Seg]| {
        v.iter()
            .map(|s| s.text.width() + SEP.width())
            .sum::<usize>()
    };
    // Drop folders from the left until the path fits.
    let mut ellipsis = false;
    while !dirs.is_empty() && 1 + width_of(&dirs) + width_of(&tail) > r.width {
        dirs.remove(0);
        ellipsis = true;
    }
    let mut segs: Vec<Seg> = Vec::new();
    if ellipsis {
        segs.push(seg("…".into(), true, Target::Bar));
    }
    segs.extend(dirs);
    segs.extend(tail);

    let Some(row) = frame.get_mut(r.y) else {
        return Ok(());
    };
    let bg = fixed_bg(ed.theme.winbar_bg);
    let fg = contrast_on(bg);
    let dim = ed.theme.comment;
    let mut hits = ed.winbar_hits.borrow_mut();
    hits.push(Hit {
        pane,
        y: r.y,
        x0: r.x,
        x1: r.x + r.width,
        target: Target::Bar,
    });
    queue!(
        row,
        MoveTo(r.x as u16, r.y as u16),
        SetAttribute(Attribute::Reset),
        SetBackgroundColor(bg),
        Print(" ")
    )?;
    let end = r.x + r.width;
    let mut x = r.x + 1;
    for (i, s) in segs.iter().enumerate() {
        if i > 0 {
            let sep = clip(SEP, end.saturating_sub(x));
            queue!(row, SetForegroundColor(dim), Print(&sep))?;
            x += sep.width();
        }
        let text = clip(&s.text, end.saturating_sub(x));
        if text.is_empty() {
            break;
        }
        queue!(
            row,
            SetForegroundColor(if s.dim { dim } else { fg }),
            SetAttribute(if s.bold {
                Attribute::Bold
            } else {
                Attribute::NormalIntensity
            }),
            Print(&text),
            SetAttribute(Attribute::NormalIntensity)
        )?;
        let w = text.width();
        if s.target != Target::Bar {
            hits.push(Hit {
                pane,
                y: r.y,
                x0: x,
                x1: x + w,
                target: s.target.clone(),
            });
        }
        x += w;
    }
    queue!(
        row,
        Print(" ".repeat(end.saturating_sub(x))),
        ResetColor,
        SetAttribute(Attribute::Reset)
    )?;
    Ok(())
}

pub fn draw<W: Write>(
    out: &mut W,
    ed: &Editor,
    cols: u16,
    rows: u16,
    cache: &mut FrameCache,
) -> io::Result<()> {
    let (width, height) = (cols as usize, rows as usize);
    if width == 0 || height == 0 {
        return Ok(());
    }
    // One frame, shown at once: terminals that support synchronized output
    // (mode 2026) hold the screen until `EndSynchronizedUpdate`, so a row
    // that is erased and redrawn never shows blank in between (long lines
    // with diagnostics flickered as the cursor moved over them). The
    // cursor is hidden while drawing so it does not race across rows.
    queue!(out, crossterm::terminal::BeginSynchronizedUpdate, Hide)?;
    if cache.theme != Some(ed.theme) {
        cache.composed.clear();
        cache.logical.clear();
        cache.viewport.clear();
        cache.theme = Some(ed.theme);
    }
    ed.selectable_rows.borrow_mut().clear();
    ed.winbar_hits.borrow_mut().clear();
    ed.list_hits.borrow_mut().clear();
    ed.float_rect.set(None);
    let mut frame = std::mem::take(&mut cache.scratch);
    frame.resize_with(height, Vec::new);
    frame.truncate(height);
    for row in &mut frame {
        row.clear();
    }
    let mut logical = vec![None; height];
    let mut images = Vec::new();
    let mut cursor = (0, 0);
    let mut bar = false;
    let body_dims = pane_dims(ed, ed.buf(), ed.pane_rects(width, height)[0]);
    // The scrolled region: the content rows, below the winbar when one is
    // shown (the winbar row itself is diffed like any other chrome).
    let (scroll_top, scroll_body) = (body_dims.top_off, body_dims.rows);
    let scroll_eligible = cache.dims == (cols, rows)
        && scroll_body > 1
        && matches!(ed.mode, Mode::Normal)
        && ed.completion.is_none()
        && !ed.config.relativenumber
        && ed.window_layout.is_none()
        && ed.windows.len() <= 1
        // The DECSTBM scroll-region trick below hardcodes row 1 as the
        // first content row; a tabline moves content down by one, so this
        // fast path is skipped (falling back to the still-correct
        // full-row diff) whenever more than one tab exists.
        && ed.tabs.len() <= 1
        // The fast path scrolls the content region wholesale, but these overlays
        // are painted on top of it without being recorded in `logical`, so the
        // scroll-reuse diff can't see them change. A winbar also shifts the
        // first content row off row 1. Fall back to the full-row diff for any of
        // them so a scrolled-but-stale sticky header / foldtext / minimap can't
        // linger on screen. (A winbar only moves the region down a row.)
        && !ed.config.sticky_scroll
        && !ed.config.minimap
        && ed.context_menu.is_none()
        && ed.active_tour.is_none()
        && ed.float.is_none()
        && !ed.buf().folds.iter().any(|f| f.closed);
    let mut viewport = Vec::new();
    let early_scroll = if scroll_eligible {
        let rect = ed.pane_rects(width, height)[0];
        let w = if ed.windows.is_empty() {
            ed.capture_window()
        } else {
            ed.windows[0].clone()
        };
        ed.buffers.iter().find(|b| b.id == w.buffer).and_then(|b| {
            let d = pane_dims(ed, b, rect);
            let (display, _) = layout(ed, b, &w, d.width, d.rows);
            viewport = display
                .iter()
                .map(|row| ViewportRow {
                    buffer: b.id,
                    line: row.line,
                    start: row.start,
                    content: row.content,
                })
                .collect();
            detect_view_scroll(&cache.viewport, &viewport)
        })
    } else {
        None
    };
    if let Some(shift) = early_scroll {
        emit_scroll(out, scroll_top, scroll_body, shift)?;
    }
    if matches!(ed.mode, Mode::Results) {
        cursor = draw_results(&mut frame, ed, cache, width, height)?;
        // A bar cursor only while actually typing into the query/filter
        // field (Insert sub-mode); Normal sub-mode within it gets the
        // same block cursor a real buffer's Normal mode uses, so the
        // shape keeps meaning "Insert vs Normal" everywhere in the app.
        bar = ed
            .results
            .as_ref()
            .is_some_and(|r| (r.search_input.is_some() || r.filter_input) && r.qcursor.insert);
    } else if matches!(ed.mode, Mode::Far) {
        cursor = draw_far(&mut frame, ed, cache, width, height)?;
        bar = ed
            .far
            .as_ref()
            .is_some_and(|f| f.editing.is_some() && f.qcursor.insert);
    } else if matches!(ed.mode, Mode::Picker) {
        cursor = draw_picker(&mut frame, ed, cache, width, height)?;
        bar = ed.file_picker.as_ref().is_some_and(|p| p.qcursor.insert);
    } else if matches!(ed.mode, Mode::MarkdownPreview) {
        draw_full_preview(&mut frame, ed, width, height, &mut images)?;
    } else {
        if ed.tabs.len() > 1 {
            draw_tabline(&mut frame, ed, width)?;
        }
        let (_eob, vert) = parse_fillchars(&ed.config.fillchars);
        let vert_s = vert.to_string();
        let rects = ed.pane_rects(width, height);
        for (i, rect) in rects.iter().copied().enumerate() {
            if rect.width == 0 || rect.height == 0 {
                continue;
            }
            if rect.x + rect.width < width {
                for y in rect.y..rect.y + rect.height {
                    plain_row(
                        &mut frame,
                        y,
                        rect.x + rect.width,
                        1,
                        &vert_s,
                        ed.theme.panel_bg,
                    )?;
                }
            }
            if rect.y + rect.height < height.saturating_sub(1) {
                plain_row(
                    &mut frame,
                    rect.y + rect.height,
                    rect.x,
                    rect.width,
                    &"─".repeat(rect.width),
                    ed.theme.panel_bg,
                )?;
            }
            let w = if ed.windows.is_empty() {
                ed.capture_window()
            } else {
                ed.windows[i].clone()
            };
            let active = i == ed.active_window;
            if w.file_tree {
                if let Some(tree) = &ed.file_tree {
                    if let Some(c) = draw_file_tree_pane(&mut frame, ed, tree, rect, active)? {
                        if active {
                            cursor = c;
                        }
                    }
                }
                continue;
            }
            if w.outline {
                if let Some(outline) = &ed.outline {
                    if let Some(c) = draw_outline_pane(&mut frame, ed, outline, rect, active)? {
                        if active {
                            cursor = c;
                        }
                    }
                }
                continue;
            }
            if w.quickfix {
                if let Some(c) = draw_quickfix_pane(&mut frame, ed, rect, active)? {
                    if active {
                        cursor = c;
                    }
                }
                continue;
            }
            if w.review_toc {
                if let Some(toc) = &ed.review_toc {
                    if let Some(c) = draw_review_toc_pane(&mut frame, ed, toc, rect, active)? {
                        if active {
                            cursor = c;
                        }
                    }
                }
                continue;
            }
            if let Some(id) = w.terminal {
                if let Some(pty) = ed.terminals.iter().find(|p| p.id == id) {
                    let body = terminal_body_rect(ed, rect);
                    let hover = ed
                        .terminal_hover
                        .as_ref()
                        .filter(|h| h.terminal == id && h.offset == pty.scroll_offset())
                        .map(|h| (h.segments.as_slice(), ed.theme.accent));
                    let selection = ed
                        .term_select
                        .as_ref()
                        .filter(|s| {
                            s.terminal == id && s.pane == Some(i) && s.offset == pty.scroll_offset()
                        })
                        .and_then(|s| s.span())
                        .map(|span| (span, ed.theme.selection_bg));
                    if let Some(c) = draw_terminal_pane(&mut frame, pty, body, hover, selection)? {
                        if active {
                            cursor = c;
                        }
                    }
                    if body.height < rect.height {
                        let label = terminal_statusline_label(ed, pty, rect.width, active);
                        selectable_row(
                            &mut frame,
                            ed,
                            rect.y + rect.height - 1,
                            rect.x,
                            rect.width,
                            &label,
                            if active {
                                ed.theme.statusline_active_bg
                            } else {
                                ed.theme.statusline_inactive_bg
                            },
                        )?;
                    }
                }
                continue;
            }
            let Some(b) = ed.buffers.iter().find(|b| b.id == w.buffer) else {
                continue;
            };
            if w.preview {
                draw_preview_pane(&mut frame, ed, b, &w, rect, &mut images)?;
                if active {
                    cursor = (rect.x + usize::from(rect.width > 1), rect.y);
                }
            } else if let Some(c) = draw_pane(
                &mut PaneTarget {
                    frame: &mut frame,
                    logical: &mut logical,
                    pane: i,
                },
                ed,
                b,
                &w,
                rect,
                active,
                cache,
            )? {
                if active {
                    cursor = c;
                }
            }
        }
        if ed.tour_chrome_rows(height) > 0 {
            let header_y = usize::from(ed.tabs.len() > 1);
            let header = ed.tour_header(width);
            plain_row(&mut frame, header_y, 0, width, &header, ed.theme.bar_bg)?;
            let footer_y = height - 2 - usize::from(ed.config.global_statusline);
            let controls = ed.tour_controls(width);
            let footer = controls
                .iter()
                .map(|c| c.label.as_str())
                .collect::<Vec<_>>()
                .join("  ");
            plain_row(&mut frame, footer_y, 0, width, &footer, ed.theme.bar_bg)?;
        }
        // Global statusline: one shared line for the active window, drawn just
        // above the message line (the pane rects reserved a row for it).
        if ed.config.global_statusline && height >= 2 {
            let w = if ed.windows.is_empty() {
                ed.capture_window()
            } else {
                ed.windows[ed.active_window.min(ed.windows.len() - 1)].clone()
            };
            let b = ed
                .buffers
                .iter()
                .find(|b| b.id == w.buffer)
                .unwrap_or(ed.buf());
            let pty = w
                .terminal
                .and_then(|id| ed.terminals.iter().find(|p| p.id == id));
            let label = match pty {
                Some(pty) => terminal_statusline_label(ed, pty, width, true),
                None => statusline_label(ed, b, &w, width, true),
            };
            selectable_row(
                &mut frame,
                ed,
                height - 2,
                0,
                width,
                &label,
                ed.theme.statusline_active_bg,
            )?;
        }
        let message = match ed.mode {
            Mode::Command(k) => format!(
                "{}{}",
                match k {
                    CommandKind::Ex if ed.expr_prompt => '=',
                    CommandKind::Ex => ':',
                    CommandKind::SearchFwd => '/',
                    CommandKind::SearchBack => '?',
                },
                ed.cmdline
            ),
            _ => ed.message.clone(),
        };
        if matches!(ed.mode, Mode::Command(_)) {
            plain_row(&mut frame, height - 1, 0, width, &message, Color::Reset)?;
        } else {
            selectable_row(&mut frame, ed, height - 1, 0, width, &message, Color::Reset)?;
        }
        if matches!(ed.mode, Mode::Command(_)) {
            // Column tracks `cmdline_qcursor.pos` (a char index into
            // `cmdline`, offset by the leading `:`/`/`/`?`), not just the
            // end of the line -- same reasoning as the picker/results
            // query bars' own cursor-column fix.
            let upto: String = message.chars().take(1 + ed.cmdline_qcursor.pos).collect();
            cursor = (clip(&upto, width.saturating_sub(1)).width(), height - 1);
            // A bar while typing; the block of Normal mode once Esc has
            // moved the line to its Normal/Visual sub-mode.
            bar = ed.cmdline_qcursor.insert;
            let prompt: String = message.chars().take(1).collect();
            field_selection(
                &mut frame,
                ed,
                height - 1,
                &prompt,
                &ed.cmdline,
                &ed.cmdline_qcursor,
                width,
            )?;
        } else {
            bar = matches!(ed.mode, Mode::Insert);
        }
        // Wildmenu: the Tab-completion candidates, shown on the row above the
        // command line with the selected one bracketed.
        let wildmenu_sel = ed.cmdline_completion_index.filter(|_| {
            matches!(ed.mode, Mode::Command(CommandKind::Ex))
                && !ed.cmdline_completions.is_empty()
                && height >= 2
        });
        if let Some(sel) = wildmenu_sel {
            let toks: Vec<String> = ed
                .cmdline_completions
                .iter()
                .enumerate()
                .map(|(i, full)| {
                    let tok = full.rsplit(' ').next().unwrap_or(full);
                    if i == sel {
                        format!("[{tok}]")
                    } else {
                        tok.to_string()
                    }
                })
                .collect();
            let row = toks.join("  ");
            plain_row(
                &mut frame,
                height - 2,
                0,
                width,
                &clip(&row, width),
                ed.theme.bar_bg,
            )?;
        }
        let completion_delay_elapsed = ed.completion_since.is_some_and(|t| {
            t.elapsed() >= std::time::Duration::from_millis(ed.config.completion_delay_ms)
        });
        if let Some(comp) = &ed.completion {
            if !comp.items.is_empty() && completion_delay_elapsed {
                let pane = ed.pane_rects(width, height)[ed.active_window];
                let visible = comp.items.len().min(8).min(pane.height.saturating_sub(2));
                let first = comp.selected.saturating_sub(visible.saturating_sub(1));
                let w = 40.min(pane.width);
                let x = cursor.0.min(pane.x + pane.width - w);
                let y = if cursor.1 + 1 + visible < pane.y + pane.height {
                    cursor.1 + 1
                } else {
                    cursor.1.saturating_sub(visible)
                };
                for (i, item) in comp.items.iter().skip(first).take(visible).enumerate() {
                    plain_row(
                        &mut frame,
                        y + i,
                        x,
                        w,
                        &format!(
                            " {} {}{}",
                            match (item.kind, &item.source) {
                                (Some(k), _) => crate::completion::kind_label(k),
                                (None, crate::completion::Source::Lsp) => "lsp",
                                (None, crate::completion::Source::Path) => "path",
                                (None, crate::completion::Source::Buffer) => "buf",
                            },
                            item.label,
                            item.detail
                                .as_ref()
                                .map(|d| format!(" · {d}"))
                                .unwrap_or_default()
                        ),
                        if first + i == comp.selected {
                            ed.theme.selection_bg
                        } else {
                            ed.theme.bar_bg
                        },
                    )?;
                }
                // Documentation preview: extra rows directly below the
                // item list showing the *selected* item's multi-line
                // `documentation`, when it has one and there's room --
                // most items don't, so this doesn't grow the popup for
                // nothing. Distinct from `detail` (a short signature/type
                // shown inline on each row already).
                if let Some(doc) = comp
                    .items
                    .get(comp.selected)
                    .and_then(crate::completion::item_documentation)
                {
                    let doc_y = y + visible;
                    let doc_rows = (pane.y + pane.height)
                        .saturating_sub(doc_y)
                        .min(5)
                        .min(doc.lines().count() + 1);
                    if doc_rows > 1 {
                        plain_row(&mut frame, doc_y, x, w, " Docs:", ed.theme.panel_bg)?;
                        for (i, line) in doc.lines().take(doc_rows - 1).enumerate() {
                            plain_row(
                                &mut frame,
                                doc_y + 1 + i,
                                x,
                                w,
                                &format!(" {line}"),
                                ed.theme.panel_bg,
                            )?;
                        }
                    }
                }
            }
        }
        if let Some(f) = &ed.float {
            let beside = if f.beside_tree {
                tree_float_region(ed, width, height)
            } else {
                None
            };
            let anchor = f.at_screen.unwrap_or(cursor);
            if let Some(c) = draw_float(&mut frame, ed, cache, f, anchor, beside, width, height)? {
                cursor = c;
            }
        }
        if let Some(crate::normal::Awaiting::Leader { seq, since }) = &ed.pending.awaiting {
            if since.elapsed()
                >= std::time::Duration::from_millis(ed.config.whichkey_delay_ms.max(1))
            {
                draw_whichkey(&mut frame, ed, seq, width, height)?;
            }
        }
    }
    if cache.dims != (cols, rows) {
        cache.cleanup_graphics(out)?;
        queue!(out, Clear(ClearType::All))?;
        cache.uploads.reset();
        cache.rows.clear();
        cache.logical.clear();
        cache.dims = (cols, rows);
    }
    if scroll_eligible {
        if let Some(shift) = early_scroll.or_else(|| {
            detect_scroll(
                cache.logical.get(scroll_top..).unwrap_or(&[]),
                &logical[scroll_top..],
                scroll_body,
            )
        }) {
            let amount = shift.unsigned_abs();
            // DECSTBM confines delete/insert-line to the editor body,
            // preserving the status and message rows. DL/IL are supported more
            // consistently inside margins than SU/SD. The normal cursor
            // command below restores the final position.
            if early_scroll.is_none() {
                emit_scroll(out, scroll_top, scroll_body, shift)?;
            }
            let old_rows = cache.rows.clone();
            let old_logical = cache.logical.clone();
            let end = scroll_top + scroll_body;
            cache.rows = vec![Vec::new(); height];
            for (y, rendered) in frame.iter().enumerate().take(end).skip(scroll_top) {
                let source = if shift > 0 {
                    y.checked_add(amount).filter(|source| *source < end)
                } else {
                    y.checked_sub(amount).filter(|source| *source >= scroll_top)
                };
                if let Some(source) = source {
                    // Missing signatures do not establish that two rows look
                    // alike: EOF filler and chrome both have no logical row.
                    if matches!(
                        (old_logical.get(source), logical.get(y)),
                        (Some(Some(old)), Some(Some(new))) if old == new
                    ) {
                        cache.rows[y] = rendered.clone();
                    }
                }
            }
            // Rows outside the region did not move on screen.
            if old_rows.len() == height {
                cache.rows[..scroll_top].clone_from_slice(&old_rows[..scroll_top]);
                cache.rows[end..].clone_from_slice(&old_rows[end..]);
            }
        }
    }
    draw_toasts(&mut frame, ed, width, height)?;
    draw_progress(&mut frame, ed, width, height)?;
    draw_menu(&mut frame, ed, width, height)?;
    // Unstyled cells use the terminal's default colors while composing rows;
    // the scheme's base is applied here, so transparency can change without
    // rebuilding composed rows.
    let base = ed.theme.base(ed.config.transparent);
    if cache.base != base {
        cache.rows.clear();
        cache.base = base;
    }
    let base_sgr = base.map(|(bg, fg)| (sgr(SetBackgroundColor(bg)), sgr(SetForegroundColor(fg))));
    if ed.config.mermaid_preview == crate::mermaid::Mode::Auto
        && (ed.mermaid.borrow().has_demand() || ed.markdown_images.borrow().has_demand())
    {
        ed.graphics.borrow_mut().probe(out)?;
    }
    cache.uploads.delete_unused(out, &images)?;
    cache.uploads.sync(out, &images, |id| {
        ed.mermaid
            .borrow()
            .image(id)
            .or_else(|| ed.markdown_images.borrow().image(id))
    })?;
    let mut painted = Vec::new();
    for (y, row) in frame.iter().enumerate() {
        if cache.rows.get(y) != Some(row) {
            queue!(
                out,
                MoveTo(0, y as u16),
                ResetColor,
                SetAttribute(Attribute::Reset)
            )?;
            match &base_sgr {
                Some((bg, fg)) => {
                    out.write_all(bg)?;
                    out.write_all(fg)?;
                    queue!(out, Clear(ClearType::UntilNewLine))?;
                    painted.clear();
                    paint_base(row, bg, fg, &mut painted);
                    out.write_all(&painted)?;
                }
                None => {
                    queue!(out, Clear(ClearType::UntilNewLine))?;
                    out.write_all(row)?;
                }
            }
        }
    }
    let previous = std::mem::replace(&mut cache.rows, frame);
    cache.scratch = previous;
    cache.logical = logical;
    cache.viewport = viewport;
    if cache.composed.len() > 8192 {
        cache.composed.clear();
    }
    if matches!(ed.mode, Mode::MarkdownPreview)
        || (ed.mode == Mode::Normal
            && ed.is_tour_description(ed.buf().id)
            && ed.windows.get(ed.active_window).is_some_and(|w| w.preview))
    {
        queue!(out, Hide)?;
    } else {
        queue!(
            out,
            MoveTo(
                cursor.0.min(width - 1) as u16,
                cursor.1.min(height - 1) as u16
            ),
            SetCursorStyle::SteadyBlock,
            Show
        )?;
        if bar {
            queue!(out, SetCursorStyle::SteadyBar)?;
        }
    }
    queue!(out, crossterm::terminal::EndSynchronizedUpdate)?;
    out.flush()
}
/// The escape sequence a single crossterm command writes.
fn sgr(cmd: impl crossterm::Command) -> Vec<u8> {
    let mut v = Vec::new();
    let _ = queue!(v, cmd);
    v
}

/// Copies a composed row into `out`, re-pointing every "default color"
/// at the theme's: a full SGR reset is followed by `bg`/`fg`, and the
/// default-background / default-foreground SGRs become `bg` / `fg`. With
/// `transparent`, `bg` is itself the default-background SGR, so the
/// terminal's background shows through while `fg` still applies.
fn paint_base(row: &[u8], bg: &[u8], fg: &[u8], out: &mut Vec<u8>) {
    const RESET: &[u8] = b"\x1b[0m";
    const DEFAULT_BG: &[u8] = b"\x1b[49m";
    const DEFAULT_FG: &[u8] = b"\x1b[39m";
    let mut i = 0;
    while i < row.len() {
        let rest = &row[i..];
        if row[i] == 0x1b {
            if rest.starts_with(RESET) {
                out.extend_from_slice(RESET);
                out.extend_from_slice(bg);
                out.extend_from_slice(fg);
                i += RESET.len();
                continue;
            } else if rest.starts_with(DEFAULT_BG) {
                out.extend_from_slice(bg);
                i += DEFAULT_BG.len();
                continue;
            } else if rest.starts_with(DEFAULT_FG) {
                out.extend_from_slice(fg);
                i += DEFAULT_FG.len();
                continue;
            }
        }
        out.push(row[i]);
        i += 1;
    }
}

struct PaneTarget<'a> {
    frame: &'a mut [Vec<u8>],
    logical: &'a mut [Option<RowSignature>],
    /// Index of the pane being drawn (for per-pane hover state).
    pane: usize,
}

/// The content region a pane actually renders into. Computed in one place so
/// the scroll math in `prepare_view` and the early-scroll path agrees exactly
/// with what `draw_pane` draws -- otherwise, with a minimap strip or a winbar
/// row reserved, they disagree about which lines fit and the cursor can scroll
/// off-screen.
struct PaneDims {
    /// Line-number gutter width.
    gw: usize,
    /// Minimap strip width reserved on the right (0 when off/too narrow).
    map_w: usize,
    /// Usable content width (after gutter and any minimap strip).
    width: usize,
    /// Rows the winbar reserves at the top (0 or 1).
    top_off: usize,
    /// Content rows (after the status row and winbar).
    rows: usize,
}

fn pane_dims(ed: &Editor, b: &Buffer, r: Rect) -> PaneDims {
    let gw = gutter(ed, b, r.width);
    // Minimap reserves a fixed strip on the right, but only when the pane is
    // wide enough to keep a usable content column.
    let map_w = crate::minimap::strip_width(ed, r.width.saturating_sub(gw));
    let width = r.width.saturating_sub(gw).saturating_sub(map_w).max(1);
    // Winbar reserves the pane's top row (never in zen, and only when there's
    // room to keep at least one content row).
    let top_off = if ed.config.winbar && !ed.zen && r.height > 2 {
        1
    } else {
        0
    };
    // Zen mode and a global statusline both reclaim the per-pane status row.
    let status_row = if ed.zen || ed.config.global_statusline {
        0
    } else {
        1
    };
    // No `.max(1)` here: `draw_pane` treats a zero content height as "nothing
    // fits" (returns no cursor). Callers that need a floor apply it themselves.
    let rows = r.height.saturating_sub(status_row).saturating_sub(top_off);
    PaneDims {
        gw,
        map_w,
        width,
        top_off,
        rows,
    }
}

fn draw_pane(
    target: &mut PaneTarget<'_>,
    ed: &Editor,
    b: &Buffer,
    w: &Window,
    r: Rect,
    active: bool,
    cache: &mut FrameCache,
) -> io::Result<Option<(usize, usize)>> {
    if r.width == 0 || r.height == 0 {
        return Ok(None);
    }
    let PaneDims {
        gw,
        map_w,
        width,
        top_off,
        rows: n,
    } = pane_dims(ed, b, r);
    let (display, cursor) = layout(ed, b, w, width, n);
    let mut source_cache = std::collections::HashMap::new();
    // Prefer the in-progress incsearch pattern (live `/`/`?` preview) over the
    // last submitted search when highlighting.
    let search = ed
        .incsearch
        .clone()
        .or_else(|| {
            ed.last_search
                .as_ref()
                .filter(|_| ed.hl_search)
                .map(|(p, _)| p.clone())
        })
        .and_then(|p| crate::search::compile(&p, ed.config.ignorecase, ed.config.smartcase).ok());
    // Only paint `document_highlights` while they're still for this exact
    // buffer and it hasn't been edited since the request -- a stale set
    // would otherwise highlight whatever now sits at those old positions.
    let doc_highlighted = ed.document_highlights_buffer == Some(b.id)
        && ed.document_highlights_edit_seq == b.edit_seq;
    let colors_live =
        ed.document_colors_buffer == Some(b.id) && ed.document_colors_edit_seq == b.edit_seq;
    let sem_live = ed.config.semantic_tokens
        && ed.semantic_tokens_buffer == Some(b.id)
        && ed.semantic_tokens_edit_seq == b.edit_seq;
    let large = ed.config.large_file_kb > 0
        && b.rope.len_bytes() > ed.config.large_file_kb.saturating_mul(1024);
    let (lc_lead, lc_fill, lc_trail) = parse_listchars(&ed.config.listchars);
    let (eob_char, _) = parse_fillchars(&ed.config.fillchars);
    let eob = eob_char.to_string();
    let rainbow = if ed.config.rainbow && !large {
        Some(rainbow_brackets(ed, b))
    } else {
        None
    };
    let spell_live = ed.spell_spans_buffer == Some(b.id) && ed.spell_spans_edit_seq == b.edit_seq;
    let todo_live = ed.todo_spans_buffer == Some(b.id) && ed.todo_spans_edit_seq == b.edit_seq;
    let selection = if active {
        ed.visual_anchor
            .filter(|_| matches!(ed.mode, Mode::Visual(_)))
            .map(|a| {
                if a <= w.cursor {
                    (a, w.cursor)
                } else {
                    (w.cursor, a)
                }
            })
    } else {
        None
    };
    let extra_cursors = if active {
        crate::multicursor::positions(ed, b.id)
    } else {
        Vec::new()
    };
    let selection = selection.or_else(|| {
        if !active {
            return None;
        }
        ed.snippet
            .as_ref()
            .filter(|s| s.selected)
            .and_then(|s| s.stops.get(s.current))
            .filter(|(a, b)| b > a)
            .map(|(a, z)| (b.pos_from_char_idx(*a), b.pos_from_char_idx(z - 1)))
    });
    let review_marks = ed.shown_review_marks(b);
    // A list opened as a buffer colors its diff lines and locations.
    let list_view = ed.list_views.get(&b.id);
    // The review screen's diff for this buffer (`crate::review_toc`): its
    // signs, changed words and removed lines stand in for HEAD's, and the
    // lines it did not change are dimmed.
    let review_diff = ed.review_diff(b.id);
    for row in 0..n {
        let y = r.y + top_off + row;
        let dest = &mut target.frame[y];
        queue!(dest, MoveTo(r.x as u16, y as u16))?;
        let content_start = dest.len();
        let Some(d) = display.get(row) else {
            queue!(
                dest,
                SetForegroundColor(ed.theme.muted),
                Print(pad(&eob, r.width)),
                ResetColor
            )?;
            continue;
        };
        if let Some(v) = &d.virt {
            target.logical[y] = None;
            queue!(dest, Print(" ".repeat(gw)))?;
            let mut used = 0;
            for (text, severity) in &v.segs {
                let shown = clip_tab(text, width.saturating_sub(used), b.tabstop);
                if shown.is_empty() {
                    break;
                }
                match severity {
                    Some(s) => queue!(
                        dest,
                        SetForegroundColor(ed.theme.severity(*s)),
                        Print(&shown),
                        ResetColor
                    )?,
                    None => queue!(dest, Print(&shown))?,
                }
                used += shown.width();
            }
            queue!(dest, Print(" ".repeat(width.saturating_sub(used))))?;
            continue;
        }
        let diag = b
            .path
            .as_ref()
            .and_then(|p| ed.diagnostics.get(p))
            .and_then(|ds| {
                ds.iter()
                    .filter(|d2| d2.line == d.line)
                    .min_by_key(|d2| match d2.severity {
                        crate::lsp::Severity::Error => 0,
                        crate::lsp::Severity::Warning => 1,
                        _ => 2,
                    })
            });
        let sign = if let Some(rd) = review_diff {
            match rd.gutter.signs.get(&d.line) {
                Some(crate::gitdiff::Sign::Added) => '+',
                Some(crate::gitdiff::Sign::Modified) => '~',
                Some(crate::gitdiff::Sign::Removed) => '-',
                None => ' ',
            }
        } else if b.id == ed.buf().id {
            ed.git
                .as_ref()
                .and_then(|g| g.signs.get(&d.line))
                .map(|s| match s {
                    crate::gitdiff::Sign::Added => '+',
                    crate::gitdiff::Sign::Modified => '~',
                    crate::gitdiff::Sign::Removed => '-',
                })
                .unwrap_or(' ')
        } else {
            ' '
        };
        // `,gd`'s diff overlay: char-column ranges to highlight as a
        // changed word, and HEAD content of any line(s) removed
        // immediately before this one -- both straight from the same
        // `GitGutter` data the gutter sign above already reads, gated
        // the same "only for the current buffer" way.
        let (word_diff_ranges, deleted_before): (Vec<(usize, usize)>, Vec<String>) =
            if let Some(rd) = review_diff {
                (
                    rd.gutter
                        .word_diff
                        .get(&d.line)
                        .cloned()
                        .unwrap_or_default(),
                    rd.gutter
                        .deleted_before
                        .get(&d.line)
                        .filter(|_| d.start == 0)
                        .cloned()
                        .unwrap_or_default(),
                )
            } else if ed.diff_overlay && b.id == ed.buf().id {
                let git = ed.git.as_ref();
                (
                    git.and_then(|g| g.word_diff.get(&d.line))
                        .cloned()
                        .unwrap_or_default(),
                    git.and_then(|g| g.deleted_before.get(&d.line))
                        .cloned()
                        .unwrap_or_default(),
                )
            } else {
                (Vec::new(), Vec::new())
            };
        let review_mark = if d.start == 0 {
            review_marks
                .as_ref()
                .and_then(|m| m.lines.get(&d.line))
                .cloned()
        } else {
            None
        };
        let review_text = review_mark
            .as_ref()
            .and_then(|m| m.text.clone())
            .filter(|_| match ed.config.review_virtual_text.as_str() {
                "off" => false,
                "cursor" => active && d.line == w.cursor.0,
                _ => true,
            });
        let review_kind = review_mark.as_ref().map_or(0u8, |m| m.kind as u8 + 1);
        let review_hl = ed.review_focus_covers(b, d.line);
        // Dimmed on the review screen: a line the change left alone, unless
        // the cursor or the mouse pointer is on it, or it is being selected
        // or commented on.
        let review_dim = review_diff.is_some_and(|rd| !rd.changed(d.line))
            && !(active && d.line == w.cursor.0)
            && ed.review_focus.hover != Some((b.id, d.line))
            && !review_hl
            && !selection.is_some_and(|(a, z)| d.line >= a.0 && d.line <= z.0);
        // Another step of the active tour lands on this line of this
        // buffer -- keyed by buffer id (not gated to the focused pane the
        // way `sign` above is), so it still shows in an unfocused split.
        let tour_marker = ed
            .tour_markers
            .as_ref()
            .is_some_and(|(bid, lines)| *bid == b.id && lines.contains(&d.line));
        let tour_decorations = ed.tour_visuals.valid_for(b);
        let tour_callout = tour_decorations
            .then(|| ed.tour_visuals.labels.get(&d.line))
            .flatten();
        let tour_label = tour_callout
            .filter(|_| d.start == 0)
            .map(|(_, text)| text.clone());
        let marker = if let Some(d) = diag {
            match d.severity {
                crate::lsp::Severity::Error => 'E',
                crate::lsp::Severity::Warning => 'W',
                _ => 'I',
            }
        } else if let Some(m) = ed.tests.mark(b.path.as_deref(), d.text.as_ref()) {
            m
        } else if let Some(m) = &review_mark {
            m.glyph
        } else if let Some((badge, _)) = tour_callout {
            *badge
        } else if tour_marker {
            '◇'
        } else {
            ' '
        };
        // Foldcolumn marker: `+` where a closed fold starts, `-` where an open
        // fold starts, blank otherwise. `\0` when the foldcolumn is off.
        let fold_marker = if ed.config.foldcolumn {
            if b.closed_fold_starting_at(d.line).is_some() {
                '+'
            } else if b.folds.iter().any(|f| !f.closed && f.start == d.line) {
                '-'
            } else {
                ' '
            }
        } else {
            '\0'
        };
        // Clips each `document_highlights` range to this line: a single-
        // line range keeps its own start/end columns; a multi-line one
        // covers from its start column to end-of-line on its first line,
        // the whole line on any line strictly between, and from
        // start-of-line to its end column on its last line.
        let doc_ranges: Vec<(usize, usize)> = if doc_highlighted {
            ed.document_highlights
                .iter()
                .filter_map(|&(l1, c1, l2, c2)| {
                    if d.line < l1 || d.line > l2 {
                        None
                    } else if l1 == l2 {
                        Some((c1, c2))
                    } else if d.line == l1 {
                        Some((c1, usize::MAX))
                    } else if d.line == l2 {
                        Some((0, c2))
                    } else {
                        Some((0, usize::MAX))
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        // Document-color literals on this row (single-line spans), each with
        // its own RGB — the glyphs in the span are painted in that color.
        let color_ranges: Vec<(usize, usize, (u8, u8, u8))> = if colors_live {
            ed.document_colors
                .iter()
                .filter(|&&(l, _, _, _)| l == d.line)
                .map(|&(_, c1, c2, rgb)| (c1, c2, rgb))
                .collect()
        } else {
            Vec::new()
        };
        // Misspelled-word char ranges on this row (for the spell underline).
        let spell_ranges: Vec<(usize, usize)> = if spell_live {
            ed.spell_spans
                .iter()
                .filter(|&&(l, _, _)| l == d.line)
                .map(|&(_, s, e)| (s, e))
                .collect()
        } else {
            Vec::new()
        };
        // Injected-language spans on this row (byte ranges → char columns),
        // e.g. a fenced code block's embedded highlighting in Markdown.
        let inject_ranges: Vec<(usize, usize, crate::syntax::HlClass)> =
            if ed.injection_buffer == Some(b.id) && ed.injection_edit_seq == b.edit_seq {
                let (start, end) = b.line_byte_range(d.line);
                let text = d.text.as_ref();
                ed.injection_spans
                    .iter()
                    .filter(|&&(s, e, _)| e > start && s < end)
                    .map(|&(s, e, class)| {
                        let a = safe_boundary(text, s.saturating_sub(start));
                        let z = safe_boundary(text, e.min(end).saturating_sub(start));
                        (text[..a].chars().count(), text[..z].chars().count(), class)
                    })
                    .collect()
            } else {
                Vec::new()
            };
        // Conceal spans on this row: matches of the compiled conceal rules,
        // hidden (`None`) or replaced by a cchar. Empty on the revealed line
        // (the active window's cursor line) so it always shows its real text.
        let conceal: Vec<(usize, usize, Option<char>)> = if ed.config.conceal
            && !ed.conceal_compiled.is_empty()
            && !(active && d.line == w.cursor.0)
        {
            conceal_line_ranges(&ed.conceal_compiled, d.text.as_ref())
        } else {
            Vec::new()
        };
        // Inline ghost-text suggestion for this row (cursor line only).
        let ghost_str: Option<String> = ed
            .ghost
            .as_ref()
            .filter(|(gl, _, _)| *gl == d.line && b.id == ed.buf().id)
            .map(|(_, _, t)| t.clone());
        // TODO/FIXME/etc. keyword ranges on this row (start, end, color index).
        let todo_ranges: Vec<(usize, usize, u8)> = if todo_live {
            ed.todo_spans
                .iter()
                .filter(|&&(l, _, _, _)| l == d.line)
                .map(|&(_, s, e, c)| (s, e, c))
                .collect()
        } else {
            Vec::new()
        };
        // Semantic-token spans on this row: (start_col, end_col, palette,
        // deprecated→strike, readonly→italic).
        let sem_row: Vec<(usize, usize, u8, bool, bool)> = if sem_live {
            ed.semantic_tokens
                .iter()
                .filter(|&&(l, _, _, _, _, _)| l == d.line)
                .map(|&(_, c1, c2, p, dep, ro)| (c1, c2, p, dep, ro))
                .collect()
        } else {
            Vec::new()
        };
        // Rainbow bracket colors on this row: (col, palette index).
        let rainbow_row: Vec<(usize, u8)> = rainbow
            .as_ref()
            .map(|v| {
                v.iter()
                    .filter(|&&(l, _, _)| l == d.line)
                    .map(|&(_, c, depth)| (c, depth))
                    .collect()
            })
            .unwrap_or_default();
        // Every diagnostic whose line range covers this row, clipped to
        // it the same multi-line way `doc_ranges` above already is --
        // `Diagnostic::col`/`end_col` are raw UTF-16 units (parsed once,
        // outside any buffer context), so they're converted here against
        // this row's own text, the same as every other per-line LSP
        // column already is in this file.
        let diag_ranges: Vec<(usize, usize, crate::lsp::Severity)> = b
            .path
            .as_ref()
            .and_then(|p| ed.diagnostics.get(p))
            .map(|ds| {
                ds.iter()
                    .filter(|d2| d.line >= d2.line && d.line <= d2.end_line)
                    .map(|d2| {
                        let text = b.line_text(d.line);
                        let (c1, c2) = if d2.line == d2.end_line {
                            (
                                crate::language::utf16_to_col(&text, d2.col),
                                crate::language::utf16_to_col(&text, d2.end_col),
                            )
                        } else if d.line == d2.line {
                            (crate::language::utf16_to_col(&text, d2.col), usize::MAX)
                        } else if d.line == d2.end_line {
                            (0, crate::language::utf16_to_col(&text, d2.end_col))
                        } else {
                            (0, usize::MAX)
                        };
                        (c1, c2, d2.severity)
                    })
                    .collect()
            })
            .unwrap_or_default();
        // The cursor's own line's diagnostic message, spelled out in
        // full (not just the gutter's bare E/W/I marker) -- deliberately
        // *not* re-gated on Insert mode here: `diagnostics_update_in_insert`
        // already decided, at the data level (see
        // `Editor::refresh_visible_diagnostics`), whether `ed.diagnostics`
        // itself reflects the newest server data yet; whatever it
        // currently holds should render normally either way, matching
        // Neovim's own update_in_insert semantics (existing diagnostics
        // stay visible while typing, only *new* ones wait).
        let diag_text = (ed.config.diagnostics_virtual_text
            && !ed.config.diagnostics_virtual_lines
            && d.line == w.cursor.0
            && b.id == ed.buf().id)
            .then(|| {
                diag.map(|d2| {
                    format!(
                        "{:?}{}: {}",
                        d2.severity,
                        crate::lsp::code_source_label(d2),
                        // One row: a multi-line message (rustc's
                        // "expected X\nfound Y") joins with " · ".
                        d2.message
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    )
                })
            })
            .flatten();
        let blame = (ed.blame_toggle
            && b.id == ed.buf().id
            && d.line == w.cursor.0
            && ed.line_blame_path.as_ref() == b.path.as_ref())
        .then_some(ed.line_blame.as_ref())
        .flatten()
        .and_then(|lines| lines.get(d.line))
        .cloned();
        let code_lens =
            if ed.code_lenses_buffer == Some(b.id) && ed.code_lenses_edit_seq == b.edit_seq {
                let titles: Vec<&str> = ed
                    .code_lenses
                    .iter()
                    .filter(|(line, _, _)| *line == d.line)
                    .map(|(_, title, _)| title.as_str())
                    .collect();
                (!titles.is_empty()).then(|| titles.join(" · "))
            } else {
                None
            };
        let mut line_hints: Vec<(usize, String)> =
            if ed.inlay_hints_buffer == Some(b.id) && ed.inlay_hints_edit_seq == b.edit_seq {
                ed.inlay_hints
                    .iter()
                    .filter(|(line, _, _)| *line == d.line)
                    .map(|(_, col, label)| (*col, label.clone()))
                    .collect()
            } else {
                Vec::new()
            };
        line_hints.sort_by_key(|(col, _)| *col);
        let cursorline = active && ed.config.cursorline && d.line == w.cursor.0;
        let diff_line = ed
            .diff_lines
            .get(&b.id)
            .is_some_and(|s| s.contains(&d.line));
        // Within the active tour's current step range (highlight the code the
        // step points at).
        let tour_hl = ed
            .tour_highlight
            .is_some_and(|(bid, s, e)| bid == b.id && d.line >= s && d.line <= e);
        let tour_annotation_hl = tour_decorations
            && ed
                .tour_visuals
                .ranges
                .iter()
                .any(|(start, end)| d.line >= *start && d.line <= *end);
        let tour_diff = if ed.tour_visuals.preview_buffer == Some(b.id)
            && ed.tour_visuals.view == crate::tour_visuals::TourView::Diff
        {
            ed.tour_visuals
                .preview_lines
                .get(d.line)
                .copied()
                .unwrap_or(0)
        } else {
            0
        };
        // A single row-level background: diff highlight wins over the tour
        // highlight, which wins over cursorline. Diff colors by side — the first
        // diffed buffer (old) red, the second (new) green.
        let row_bg: Option<Color> = if tour_diff != 0 {
            Some(if tour_diff < 0 {
                ed.theme.diff_del_bg
            } else {
                ed.theme.diff_add_bg
            })
        } else if diff_line {
            if ed.diff_buffers.first() == Some(&b.id) {
                Some(ed.theme.diff_del_bg)
            } else {
                Some(ed.theme.diff_add_bg)
            }
        } else if tour_annotation_hl || review_hl {
            Some(fixed_bg(ed.theme.doc_highlight_bg))
        } else if tour_hl {
            Some(ed.theme.tour_bg)
        } else if cursorline {
            Some(ed.theme.cursorline_bg)
        } else {
            None
        };
        let sig = RowSignature {
            buffer: b.id,
            content: d.content,
            syntax: if b.id == ed.buf().id {
                ed.syntax_stamp
            } else {
                0
            },
            doc_ranges: doc_ranges.clone(),
            color_ranges: color_ranges.clone(),
            conceal: conceal.clone(),
            color_swatch: ed.config.colorswatch,
            rainbow: rainbow_row.clone(),
            sem_ranges: sem_row.clone(),
            spell_ranges: spell_ranges.clone(),
            todo_ranges: todo_ranges.clone(),
            inject_ranges: inject_ranges.clone(),
            ghost: ghost_str.clone(),
            blame: blame.clone(),
            code_lens: code_lens.clone(),
            inlay_hints: line_hints.clone(),
            diag_ranges: diag_ranges.clone(),
            diag_text: diag_text.clone(),
            line: d.line,
            start: d.start,
            width: r.width,
            gutter: gw,
            current: d.line == w.cursor.0,
            cursorline,
            diff_line,
            tour_hl,
            tour_annotation_hl,
            tour_label: tour_label.clone(),
            tour_diff,
            review_text: review_text.clone(),
            review_kind,
            review_hl,
            review_dim,
            colorcolumn: ed.config.colorcolumn,
            list: ed.config.list,
            relative: if ed.config.relativenumber {
                Some(w.cursor.0)
            } else {
                None
            },
            selection: selection.map(|(a, z)| {
                (
                    a,
                    z,
                    if let Mode::Visual(k) = ed.mode {
                        k
                    } else {
                        VisualKind::Char
                    },
                )
            }),
            search: ed
                .incsearch
                .clone()
                .or_else(|| {
                    ed.last_search
                        .as_ref()
                        .filter(|_| ed.hl_search)
                        .map(|(p, _)| p.clone())
                })
                .map(|p| (p, ed.config.ignorecase, ed.config.smartcase)),
            marker,
            sign,
            fold_marker,
            word_diff_ranges: word_diff_ranges.clone(),
            deleted_before: deleted_before.clone(),
            cursors: extra_cursors
                .iter()
                .filter(|(l, _)| *l == d.line)
                .map(|(_, c)| *c)
                .collect(),
        };
        target.logical[y] = Some(sig.clone());
        if let Some(bytes) = cache.composed.get(&sig) {
            dest.extend_from_slice(bytes);
            continue;
        }
        let text = d.text.as_ref();
        let (spans, matches) = source_cache.entry(d.line).or_insert_with(|| {
            let mut spans = Vec::new();
            if b.id == ed.buf().id {
                if let Some(syn) = &ed.syntax {
                    let (start, end) = b.line_byte_range(d.line);
                    for (s, e, class) in syn.spans_in(start, end) {
                        let a = safe_boundary(text, s.saturating_sub(start));
                        let z = safe_boundary(text, e.saturating_sub(start));
                        spans.push((text[..a].chars().count(), text[..z].chars().count(), class));
                    }
                }
            }
            // Injected-language spans (e.g. rust in a Markdown fence) for this
            // row, already resolved to char columns (see `inject_ranges`).
            spans.extend(inject_ranges.iter().copied());
            let matches: Vec<_> = search
                .as_ref()
                .into_iter()
                .flat_map(|re| {
                    re.find_iter(text).filter_map(Result::ok).map(|m| {
                        (
                            text[..m.start()].chars().count(),
                            text[..m.end()].chars().count(),
                        )
                    })
                })
                .collect();
            (spans, matches)
        });
        let number = if d.start > 0 && ed.config.wrap {
            // Soft-wrap continuation row: show the configured `showbreak`
            // marker (empty by default, so the continued row's gutter is blank).
            ed.config.showbreak.clone()
        } else if ed.config.number {
            if ed.config.relativenumber && d.line != w.cursor.0 {
                d.line.abs_diff(w.cursor.0).to_string()
            } else {
                (d.line + 1).to_string()
            }
        } else {
            String::new()
        };
        let mut marker_at: Option<usize> = None;
        let margin = if gw >= 2 {
            // Assemble the gutter in the configured component order; `pad` below
            // fixes the final width, so a partial/custom order stays safe.
            let comps = parse_statuscolumn(&ed.config.statuscolumn, ed.config.foldcolumn);
            let single = comps.iter().filter(|c| **c != GutterComp::Num).count();
            let num_width = gw.saturating_sub(1 + single);
            let mut margin = String::new();
            for comp in &comps {
                match comp {
                    GutterComp::Fold => margin.push(fold_marker),
                    GutterComp::Diag => {
                        marker_at = Some(margin.chars().count());
                        margin.push(marker)
                    }
                    GutterComp::Git => margin.push(sign),
                    GutterComp::Num => margin.push_str(&format!("{number:>num_width$}")),
                }
            }
            margin.push(' ');
            margin
        } else {
            " ".repeat(gw)
        };
        if let Some(bg) = row_bg {
            queue!(dest, SetBackgroundColor(bg))?;
        }
        let num_fg =
            if let Some(bg) = row_bg.filter(|_| tour_hl || tour_annotation_hl || tour_diff != 0) {
                contrast_on(bg)
            } else if d.line == w.cursor.0 {
                ed.theme.line_nr_current
            } else {
                ed.theme.line_nr
            };
        let num_fg = if review_dim {
            queue!(dest, SetAttribute(Attribute::Dim))?;
            dim_toward(num_fg, ed.theme.bg, ed.config.review_dim_pct)
        } else {
            num_fg
        };
        queue!(dest, SetForegroundColor(num_fg))?;
        let padded = pad(&margin, gw);
        // A review mark (when no diagnostic took the column) gets its own
        // color; the rest of the gutter keeps the line-number color.
        let colored = marker_at.zip(review_mark.as_ref()).filter(|(at, m)| {
            diag.is_none() && marker == m.glyph && padded.chars().nth(*at) == Some(m.glyph)
        });
        if let Some((at, m)) = colored {
            let color = match m.kind {
                crate::notes::MarkKind::Attention => ed.theme.warning,
                crate::notes::MarkKind::Open => ed.theme.accent,
                crate::notes::MarkKind::Resolved => ed.theme.muted,
            };
            let before: String = padded.chars().take(at).collect();
            let after: String = padded.chars().skip(at + 1).collect();
            queue!(
                dest,
                Print(before),
                SetForegroundColor(color),
                Print(m.glyph)
            )?;
            queue!(dest, ResetColor)?;
            if let Some(bg) = row_bg {
                queue!(dest, SetBackgroundColor(bg))?;
            }
            queue!(dest, SetForegroundColor(num_fg), Print(after), ResetColor)?;
        } else {
            queue!(dest, Print(padded), ResetColor)?;
        }
        if review_dim {
            queue!(dest, SetAttribute(Attribute::NormalIntensity))?;
        }
        let mut used = 0;
        let mut runs: Vec<(GlyphStyle, String)> = Vec::new();
        // Inlay hints splice into the glyph run itself (unlike code-lens/
        // blame text, which only ever appends after it) since a hint's
        // whole point is sitting at its own position among the real
        // characters -- a type hint right after the variable it
        // describes, say. `hint_idx` walks `line_hints` (sorted by
        // column) in lockstep with the glyphs so each hint is spliced in
        // right before the first glyph at or past its column.
        let hint_style = (
            false,
            false,
            false,
            false,
            ed.theme.muted,
            None,
            false,
            false,
            None,
            false,
        );
        let mut hint_idx = 0;
        let mut splice_hints_up_to =
            |col: usize, runs: &mut Vec<(GlyphStyle, String)>, used: &mut usize| {
                while hint_idx < line_hints.len() && line_hints[hint_idx].0 <= col {
                    // Inlay hints are spliced *among* the glyphs, which are
                    // already clipped to the pane width, so budget each hint
                    // against the remaining cells -- otherwise a hint on a full
                    // row spills past the pane into the minimap/separator.
                    if *used >= width {
                        break;
                    }
                    let shown = clip(&line_hints[hint_idx].1, width - *used);
                    if shown.is_empty() {
                        break;
                    }
                    let shown_w = shown.width();
                    if let Some((prev, text)) = runs.last_mut() {
                        if *prev == hint_style {
                            text.push_str(&shown);
                        } else {
                            runs.push((hint_style, shown));
                        }
                    } else {
                        runs.push((hint_style, shown));
                    }
                    *used += shown_w;
                    hint_idx += 1;
                }
            };
        // `list` (listchars) reveals tabs (`>`, `-`) and trailing whitespace
        // (`·`). `d.text` is the whole logical line, so `trail_start` — the
        // column after its last non-blank char — is the logical trailing
        // threshold even for a wrapped segment (its glyphs keep full-line cols).
        let (row_chars, trail_start): (Vec<char>, usize) = if ed.config.list {
            let rc: Vec<char> = d.text.chars().collect();
            let ts = rc
                .iter()
                .rposition(|c| !c.is_whitespace())
                .map_or(0, |p| p + 1);
            (rc, ts)
        } else {
            (Vec::new(), 0)
        };
        let mut prev_col: Option<usize> = None;
        for g in d.glyphs.iter() {
            splice_hints_up_to(g.col, &mut runs, &mut used);
            // Conceal: a matched glyph is hidden, or the match's first glyph is
            // replaced by its cchar (dim) and the rest hidden. Never runs on the
            // revealed line (conceal is empty there).
            if let Some(&(start, _end, cchar)) =
                conceal.iter().find(|(a, z, _)| g.col >= *a && g.col < *z)
            {
                if let (Some(ch), true) = (cchar, g.col == start) {
                    let style: GlyphStyle = (
                        false,
                        false,
                        false,
                        false,
                        ed.theme.muted,
                        None,
                        false,
                        false,
                        None,
                        false,
                    );
                    let s = ch.to_string();
                    match runs.last_mut() {
                        Some((prev, text)) if *prev == style => text.push_str(&s),
                        _ => runs.push((style, s)),
                    }
                    used += 1;
                }
                // Hidden char (or a non-first char of a cchar match): drop it,
                // taking zero display columns.
                prev_col = Some(g.col);
                continue;
            }
            let selected = selection.is_some_and(|(a, z)| {
                d.line >= a.0
                    && d.line <= z.0
                    && (if matches!(ed.mode, Mode::Visual(VisualKind::Block)) {
                        let ac = crate::grapheme::cell(&b.line_text(a.0), a.1, b.tabstop);
                        let zc = crate::grapheme::cell(&b.line_text(z.0), z.1, b.tabstop);
                        let gc = g.cell;
                        gc >= ac.min(zc) && gc <= ac.max(zc)
                    } else {
                        (matches!(ed.mode, Mode::Visual(VisualKind::Line))
                            || ((d.line > a.0 || g.col >= a.1) && (d.line < z.0 || g.col <= z.1)))
                    })
            });
            // A secondary cursor is drawn like a one-cell selection.
            let selected = selected || sig.cursors.contains(&g.col);
            let searched = matches.iter().any(|(a, z)| g.col >= *a && g.col < *z);
            let doc_hl = doc_ranges.iter().any(|(a, z)| g.col >= *a && g.col < *z);
            let word_diff_hl = word_diff_ranges
                .iter()
                .any(|(a, z)| g.col >= *a && g.col < *z);
            let color = spans
                .iter()
                .find(|(a, z, _)| g.col >= *a && g.col < *z)
                .map(|(_, _, c)| ed.theme.syntax(*c))
                .or_else(|| {
                    list_view
                        .and_then(|v| v.color_at(d.line, g.col))
                        .map(|role| role.color(&ed.theme))
                })
                .unwrap_or(Color::Reset);
            // Semantic tokens refine the base tree-sitter color when present.
            let color = sem_row
                .iter()
                .find(|(a, z, _, _, _)| g.col >= *a && g.col < *z)
                .map(|&(_, _, pal, _, _)| semantic_color(ed, pal))
                .unwrap_or(color);
            // A `deprecated` semantic token draws struck-through; a `readonly`
            // one draws italic.
            let sem_strike = sem_row
                .iter()
                .any(|&(a, z, _, dep, _)| dep && g.col >= a && g.col < z);
            let sem_italic = sem_row
                .iter()
                .any(|&(a, z, _, _, ro)| ro && g.col >= a && g.col < z);
            // Worst-severity diagnostic covering this glyph, if any --
            // same "pick the one that most needs attention" rule the
            // gutter marker above already applies per line, just also
            // per-column here so two diagnostics on one line don't
            // average out to whichever happened to be found first.
            let diag_underline = diag_ranges
                .iter()
                .filter(|(a, z, _)| g.col >= *a && g.col < *z)
                .map(|(_, _, sev)| *sev)
                .min_by_key(|s| match s {
                    crate::lsp::Severity::Error => 0,
                    crate::lsp::Severity::Warning => 1,
                    crate::lsp::Severity::Info => 2,
                    crate::lsp::Severity::Hint => 3,
                })
                .map(|sev| ed.theme.severity(sev));
            // Spell underline (magenta), only where no diagnostic already
            // underlines the glyph so diagnostics stay visually dominant.
            let diag_underline = diag_underline.or_else(|| {
                spell_ranges
                    .iter()
                    .any(|(a, z)| g.col >= *a && g.col < *z)
                    .then_some(ed.theme.special)
            });
            // The colorcolumn ruler falls on whichever glyph *covers* that
            // display cell (`used` is this glyph's start column, before it
            // advances). Testing the whole `used..used+width` span -- not just
            // the start -- keeps the ruler visible when a double-width glyph
            // straddles the column.
            let colorcol = ed.config.colorcolumn > 0
                && used < ed.config.colorcolumn
                && ed.config.colorcolumn <= used + g.width;
            // documentColor: paint a color literal's glyphs in its own RGB.
            let color = color_ranges
                .iter()
                .find(|(a, z, _)| g.col >= *a && g.col < *z)
                .map(|&(_, _, (cr, cg, cb))| Color::Rgb {
                    r: cr,
                    g: cg,
                    b: cb,
                })
                .unwrap_or(color);
            // rainbow: color a bracket glyph by its nesting depth.
            let color = rainbow_row
                .iter()
                .find(|(c, _)| *c == g.col)
                .map(|&(_, depth)| rainbow_color(&ed.theme, depth as usize))
                .unwrap_or(color);
            // Inline TODO keywords: recolor the keyword glyphs so they stand out
            // against the comment color.
            let color = todo_ranges
                .iter()
                .find(|(a, z, _)| g.col >= *a && g.col < *z)
                .map(|&(_, _, c)| match c {
                    0 => ed.theme.warning,
                    1 => ed.theme.error,
                    _ => ed.theme.special,
                })
                .unwrap_or(color);
            // listchars substitution (dimmed): tab lead/fill, or trailing ws.
            let (gtext, color) = if ed.config.list {
                let src = row_chars.get(g.col).copied();
                if src == Some('\t') {
                    let lead = prev_col != Some(g.col); // first cell of this tab
                    (
                        (if lead { lc_lead } else { lc_fill }).to_string(),
                        ed.theme.muted,
                    )
                } else if g.col >= trail_start && src.is_some_and(|c| c == ' ' || c == '\t') {
                    (lc_trail.to_string(), ed.theme.muted)
                } else {
                    (g.text.clone(), color)
                }
            } else {
                (g.text.clone(), color)
            };
            // Color swatch: with `:set colorswatch`, a documentColor literal is
            // painted as a chip — its own RGB as the *background* (with a
            // luminance-contrasted foreground) rather than only the foreground.
            let swatch = if ed.config.colorswatch {
                color_ranges
                    .iter()
                    .find(|(a, z, _)| g.col >= *a && g.col < *z)
                    .map(|&(_, _, (cr, cg, cb))| Color::Rgb {
                        r: cr,
                        g: cg,
                        b: cb,
                    })
            } else {
                None
            };
            prev_col = Some(g.col);
            let style = (
                selected,
                searched,
                doc_hl,
                word_diff_hl,
                color,
                diag_underline,
                colorcol,
                sem_strike,
                swatch,
                sem_italic,
            );
            if let Some((prev, text)) = runs.last_mut() {
                if *prev == style {
                    text.push_str(&gtext);
                } else {
                    runs.push((style, gtext));
                }
            } else {
                runs.push((style, gtext));
            }
            used += g.width;
        }
        // Any hints positioned at or past end-of-line (there being no
        // glyph left to splice in front of) still need to show.
        splice_hints_up_to(usize::MAX, &mut runs, &mut used);
        for (
            (
                selected,
                searched,
                doc_hl,
                word_diff_hl,
                color,
                diag_underline,
                colorcol,
                strike,
                swatch,
                italic,
            ),
            text,
        ) in runs
        {
            // A highlight background overrides the foreground too --
            // otherwise arbitrary syntax coloring (e.g. a Cyan keyword)
            // sits on top of it and can clash badly (cyan-on-yellow,
            // magenta-on-blue) regardless of the terminal's theme. Plain
            // Visual selection stays a pure Reverse (swaps whatever
            // colors are already there, so it always matches the theme
            // by construction) with no separate foreground override.
            let fg = if selected {
                color
            } else if searched {
                contrast_on(ed.theme.search_bg)
            } else if doc_hl {
                contrast_on(ed.theme.doc_highlight_bg)
            } else if word_diff_hl {
                contrast_on(ed.theme.word_diff_bg)
            } else if let Some(sw) = swatch {
                // Contrast the chip's text against its own color so it reads.
                contrast_on(sw)
            } else if let Some(bg) =
                row_bg.filter(|_| tour_hl || tour_annotation_hl || tour_diff != 0)
            {
                contrast_on(bg)
            } else {
                color
            };
            let fg = if review_dim && !selected && !searched {
                dim_toward(fg, ed.theme.bg, ed.config.review_dim_pct)
            } else {
                fg
            };
            if selected {
                queue!(dest, SetAttribute(Attribute::Reverse))?;
            } else if searched {
                queue!(dest, SetBackgroundColor(fixed_bg(ed.theme.search_bg)))?;
            } else if doc_hl {
                queue!(
                    dest,
                    SetBackgroundColor(fixed_bg(ed.theme.doc_highlight_bg))
                )?;
            } else if word_diff_hl {
                // `,gd`'s diff overlay: the word(s) that actually changed
                // within an otherwise-unchanged line, distinct from the
                // gutter's whole-line "modified" sign.
                queue!(dest, SetBackgroundColor(fixed_bg(ed.theme.word_diff_bg)))?;
            } else if let Some(sw) = swatch {
                // documentColor chip (`:set colorswatch`): the literal's own
                // RGB as its background.
                queue!(dest, SetBackgroundColor(sw))?;
            } else if colorcol {
                queue!(dest, SetBackgroundColor(ed.theme.colorcolumn_bg))?;
            } else if let Some(bg) = row_bg {
                queue!(dest, SetBackgroundColor(bg))?;
            }
            // An underline attribute, not a background swap, so it
            // layers on top of any of the above instead of replacing
            // them -- a diagnostic under a search match or a selection
            // still shows both.
            if let Some(underline) = diag_underline {
                queue!(dest, SetAttribute(Attribute::Underlined))?;
                if ed.underline_color {
                    queue!(dest, UnderlineColor(underline))?;
                }
            }
            // A `deprecated` semantic token is struck through (layered on top
            // of any background/underline above); a `readonly` one is italic.
            if strike {
                queue!(dest, SetAttribute(Attribute::CrossedOut))?;
            }
            if italic {
                queue!(dest, SetAttribute(Attribute::Italic))?;
            }
            // SGR 2: terminals draw it faint, the browser frontend blends the
            // color toward the background.
            if review_dim && !selected && !searched {
                queue!(dest, SetAttribute(Attribute::Dim))?;
            }
            queue!(
                dest,
                SetForegroundColor(fg),
                Print(text),
                ResetColor,
                SetAttribute(Attribute::Reset)
            )?;
        }
        // A secondary cursor past the line's last character (Insert mode,
        // or an empty line) has no glyph to reverse: draw it as a cell.
        let line_len = b.line_len(d.line);
        if sig.cursors.contains(&line_len)
            && used < width
            && d.glyphs
                .last()
                .is_none_or(|g| g.col + g.text.chars().count() >= line_len)
        {
            queue!(
                dest,
                SetAttribute(Attribute::Reverse),
                Print(" "),
                SetAttribute(Attribute::Reset)
            )?;
            used += 1;
        }
        // Inline ghost-text: dimmed, right after the content (at the cursor).
        if let Some(text) = &tour_label {
            let remaining = width.saturating_sub(used);
            if remaining > 2 {
                let shown = clip_tab(&format!("  {text}"), remaining, b.tabstop);
                queue!(
                    dest,
                    SetForegroundColor(ed.theme.accent),
                    Print(&shown),
                    ResetColor
                )?;
                used += shown.width();
            }
        }
        if let Some(text) = &ghost_str {
            let remaining = width.saturating_sub(used);
            if remaining > 0 {
                let shown = clip_tab(text, remaining, b.tabstop);
                queue!(
                    dest,
                    SetForegroundColor(ed.theme.muted),
                    Print(&shown),
                    ResetColor
                )?;
                used += shown.width();
            }
        }
        if let Some(text) = &diag_text {
            let remaining = width.saturating_sub(used);
            if remaining > 2 {
                let color = diag
                    .map(|d2| ed.theme.severity(d2.severity))
                    .unwrap_or(ed.theme.muted);
                let shown = clip_tab(&format!("  {text}"), remaining, b.tabstop);
                queue!(dest, SetForegroundColor(color), Print(&shown), ResetColor)?;
                used += shown.width();
            }
        }
        if let Some(text) = &review_text {
            let remaining = width.saturating_sub(used);
            if remaining > 2 {
                let color = match review_kind {
                    3 => ed.theme.warning,
                    2 => ed.theme.accent,
                    _ => ed.theme.muted,
                };
                let shown = clip_tab(&format!("  {text}"), remaining, b.tabstop);
                queue!(
                    dest,
                    SetForegroundColor(color),
                    SetAttribute(Attribute::Italic),
                    Print(&shown),
                    SetAttribute(Attribute::NoItalic),
                    ResetColor
                )?;
                used += shown.width();
            }
        }
        if let Some(text) = &code_lens {
            let remaining = width.saturating_sub(used);
            if remaining > 2 {
                let shown = clip_tab(&format!("  » {text}"), remaining, b.tabstop);
                queue!(
                    dest,
                    SetForegroundColor(if ed.theme.bg == Color::Reset {
                        Color::DarkCyan
                    } else {
                        ed.theme.accent
                    }),
                    Print(&shown),
                    ResetColor
                )?;
                used += shown.width();
            }
        }
        if let Some(text) = &blame {
            let remaining = width.saturating_sub(used);
            if remaining > 2 {
                let shown = clip_tab(&format!("  {text}"), remaining, b.tabstop);
                queue!(
                    dest,
                    SetForegroundColor(ed.theme.muted),
                    Print(&shown),
                    ResetColor
                )?;
                used += shown.width();
            }
        }
        if !deleted_before.is_empty() {
            let remaining = width.saturating_sub(used);
            if remaining > 2 {
                // Only the first removed line's own text is shown --
                // this is a compact one-line annotation, not the full
                // ghost-line rendering a GUI editor's floating window
                // could afford; `,gh` still shows the complete hunk for
                // anyone who wants the whole picture.
                let label = if deleted_before.len() > 1 {
                    format!("  -{} lines: {}", deleted_before.len(), deleted_before[0])
                } else {
                    format!("  -{}", deleted_before[0])
                };
                let shown = clip_tab(&label, remaining, b.tabstop);
                queue!(
                    dest,
                    SetForegroundColor(ed.theme.git_delete),
                    Print(&shown),
                    ResetColor
                )?;
                used += shown.width();
            }
        }
        // The colorcolumn ruler, when it falls past end-of-line, splits the
        // trailing pad into [pad .. ruler), the ruler cell, and [ruler .. end).
        let ruler = if ed.config.colorcolumn > used && ed.config.colorcolumn - 1 < width {
            Some(ed.config.colorcolumn - 1)
        } else {
            None
        };
        let fill = |dest: &mut Vec<u8>, n: usize| -> std::io::Result<()> {
            if n == 0 {
                return Ok(());
            }
            if let Some(bg) = row_bg {
                queue!(
                    dest,
                    SetBackgroundColor(bg),
                    Print(" ".repeat(n)),
                    ResetColor
                )
            } else {
                queue!(dest, Print(" ".repeat(n)))
            }
        };
        match ruler {
            Some(rc) => {
                fill(dest, rc - used)?;
                queue!(
                    dest,
                    SetBackgroundColor(ed.theme.colorcolumn_bg),
                    Print(" "),
                    ResetColor
                )?;
                fill(dest, width.saturating_sub(rc + 1))?;
            }
            None => fill(dest, width.saturating_sub(used))?,
        }
        cache.composed.insert(sig, dest[content_start..].to_vec());
    }
    // Sticky scroll: pin the enclosing function/class declaration lines that
    // have scrolled off the top of this pane, overlaying the first rows.
    if ed.config.sticky_scroll && !ed.zen && b.id == ed.buf().id && w.top > 0 {
        let lines = sticky_context_lines(ed, b, w.top);
        let k = lines.len().min(3).min(r.height.saturating_sub(2));
        for (i, &line) in lines.iter().take(k).enumerate() {
            let body = clip_tab(&b.line_text(line), r.width.saturating_sub(gw), b.tabstop);
            let text = format!("{}{}", " ".repeat(gw), body);
            plain_row(
                target.frame,
                r.y + top_off + i,
                r.x,
                r.width,
                &text,
                ed.theme.sticky_bg,
            )?;
        }
    }
    // inccommand: overlay the live `:s` replacement preview onto each visible
    // affected line's content area (keeping its gutter), tinted to signal it's
    // a preview of an unsubmitted substitute.
    if !ed.sub_preview.is_empty() && b.id == ed.buf().id {
        for (row, d) in display.iter().enumerate().take(n) {
            if d.start != 0 || d.virt.is_some() {
                continue; // only the first wrap segment of a line
            }
            if let Some(preview) = ed.sub_preview.get(&d.line) {
                let shown = clip_tab(preview, width, b.tabstop);
                plain_row(
                    target.frame,
                    r.y + top_off + row,
                    r.x + gw,
                    width,
                    &shown,
                    ed.theme.inccommand_bg,
                )?;
            }
        }
    }
    // Closed folds: overlay each fold-start row with its foldtext (the first
    // line + a hidden-line count), tinted -- a post-loop overlay, so no
    // RowSignature change (the inner lines are already gone from `display`).
    if !b.folds.is_empty() && !ed.zen {
        for (row, d) in display.iter().enumerate().take(n) {
            if d.start != 0 || d.virt.is_some() {
                continue;
            }
            if let Some(f) = b.closed_fold_starting_at(d.line) {
                let count = f.end.saturating_sub(f.start) + 1;
                let head = b.line_text(d.line);
                let foldtext = format!("{}  ⋯ {count} lines", head.trim_end());
                let shown = clip_tab(&foldtext, width, b.tabstop);
                plain_row(
                    target.frame,
                    r.y + top_off + row,
                    r.x + gw,
                    width,
                    &shown,
                    ed.theme.fold_bg,
                )?;
            }
        }
    }
    // Minimap strip on the right, drawn last so it overlays cleanly (including
    // over any sticky-scroll header rows) in its reserved columns.
    if map_w > 0 {
        let first = display.first().map(|d| d.line).unwrap_or(0);
        let last = display.last().map(|d| d.line).unwrap_or(first);
        let show_slider = ed.config.minimap_show_slider != "mouseover"
            || ed.minimap_hover == Some(target.pane)
            || ed.minimap_drag.is_some_and(|d| d.pane == target.pane);
        crate::minimap::draw(
            target.frame,
            ed,
            &crate::minimap::Strip {
                buf: b,
                cursor: w.cursor,
                visible: (first, last),
                x: r.x + gw + width,
                y: r.y + top_off,
                width: map_w,
                rows: n,
                show_slider,
                focused: active && b.id == ed.buf().id,
            },
        )?;
    }
    // Winbar: the pane's top chrome row (path + enclosing-symbol breadcrumb).
    if top_off > 0 {
        draw_winbar(target.frame, ed, b, w, r, target.pane)?;
    }
    // Per-pane status line, unless zen (no chrome) or a global statusline is
    // configured (one shared line drawn by `draw` instead).
    if !ed.zen && !ed.config.global_statusline {
        let label = statusline_label(ed, b, w, r.width, active);
        selectable_row(
            target.frame,
            ed,
            r.y + r.height - 1,
            r.x,
            r.width,
            &label,
            if active {
                ed.theme.statusline_active_bg
            } else {
                ed.theme.statusline_inactive_bg
            },
        )?;
    }
    Ok(cursor.map(|(y, x)| (r.x + gw + x, r.y + top_off + y)))
}

/// Build a window's status-line text (left segment padded, `line:col` ruler on
/// the right). Shared by the per-pane statusline and the global statusline.
fn statusline_breadcrumb(ed: &Editor, b: &Buffer, w: &Window) -> String {
    if let Some(scopes) = crate::breadcrumbs::scopes(ed, b, w.cursor.0) {
        if !scopes.is_empty() {
            return scopes
                .iter()
                .map(|s| clip(&s.label, 40))
                .collect::<Vec<_>>()
                .join(" › ");
        }
    }

    // When tree-sitter has no grammar, use an already available LSP outline
    // without starting a new request just to draw the statusline.
    let Some(outline) = ed.outline.as_ref() else {
        return String::new();
    };
    if outline.buffer_path.as_ref() != b.path.as_ref() {
        return String::new();
    }
    let line = w.cursor.0;
    let crumbs: Vec<String> = outline
        .all_nodes
        .iter()
        .filter(|n| n.line <= line && line <= n.end_line)
        .map(|n| clip(&n.name, 40))
        .collect();
    crumbs.join(" › ")
}

pub(crate) fn statusline_label(
    ed: &Editor,
    b: &Buffer,
    w: &Window,
    width: usize,
    active: bool,
) -> String {
    let name = if ed.tour_visuals.preview_buffer == Some(b.id) {
        format!("[Tour {}]", ed.tour_visuals.view.label())
    } else if ed
        .tour_explanation
        .is_some_and(|focus| focus.explanation_buffer == b.id)
    {
        if w.preview {
            "[Tour Markdown]".to_string()
        } else {
            "[Tour explanation]".to_string()
        }
    } else {
        b.path
            .as_ref()
            .map(|p| {
                p.strip_prefix(&ed.project_root)
                    .unwrap_or(p)
                    .display()
                    .to_string()
            })
            .unwrap_or_else(|| b.name())
    };
    // Persistent LSP progress indicator (active pane only, clipped).
    let progress = if active {
        ed.format_lsp_progress()
    } else {
        None
    }
    .map(|p| format!("{} · ", clip(&p, 40)))
    .unwrap_or_default();
    let eol = match b.fileformat {
        crate::buffer::FileFormat::Unix => "",
        crate::buffer::FileFormat::Dos => " [dos]",
        crate::buffer::FileFormat::Mac => " [mac]",
    };
    let ff = if b.encoding == crate::buffer::Encoding::Utf8 {
        eol.to_string()
    } else {
        format!("{eol} [{}]", b.encoding.name())
    };
    let cursors = if active && crate::multicursor::count(ed) > 1 {
        format!("{} cursors  ", crate::multicursor::count(ed))
    } else {
        String::new()
    };
    let (indicator, total) = ed.tour_indicator_position();
    let tour = if total > 0
        && (ed.tour_visuals.preview_buffer == Some(b.id)
            || ed.tour_highlight.is_some_and(|(id, _, _)| id == b.id)
            || ed.tour_explanation.is_some_and(|focus| {
                focus.source_buffer == b.id || focus.explanation_buffer == b.id
            })) {
        if indicator == 0 {
            format!("Highlights: {total} · ")
        } else {
            format!("Highlight {indicator}/{total} · ")
        }
    } else {
        String::new()
    };
    let review = ed.review_status(b);
    let right = format!(
        " {}{}{}{}{}:{} ",
        tour,
        review,
        cursors,
        progress,
        w.cursor.0 + 1,
        w.cursor.1 + 1
    );
    let mode_label = if !active {
        "BUFFER"
    } else if ed.mode == crate::mode::Mode::Insert && ed.replace_mode.is_some() {
        "R-REPLACE"
    } else if ed.insert_oneshot && ed.mode == crate::mode::Mode::Normal {
        "(INSERT)"
    } else if matches!(ed.mode, Mode::Command(_)) && !ed.cmdline_qcursor.insert {
        // The command line's own Vim sub-mode (`crate::queryline`).
        match (ed.mode, ed.cmdline_qcursor.label()) {
            (Mode::Command(CommandKind::Ex), "NORMAL") => "COMMAND·N",
            (Mode::Command(CommandKind::Ex), _) => "COMMAND·V",
            (_, "NORMAL") => "SEARCH·N",
            _ => "SEARCH·V",
        }
    } else {
        ed.mode.label()
    };
    let breadcrumb = statusline_breadcrumb(ed, b, w);
    let left = if ed.config.statusline.is_empty() {
        format!(
            " {} {}{}{}{}",
            mode_label,
            name,
            if b.is_modified() { " [+]" } else { "" },
            if b.disk_changed {
                " [changed on disk]"
            } else {
                ""
            },
            ff,
        )
    } else {
        let ftype = b
            .path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .unwrap_or("");
        format!(
            " {} ",
            expand_statusline(
                &ed.config.statusline,
                &StatusInfo {
                    mode: mode_label,
                    name: &name,
                    line: w.cursor.0 + 1,
                    col: w.cursor.1 + 1,
                    total: b.line_count(),
                    modified: b.is_modified(),
                    ftype,
                    breadcrumb: &breadcrumb,
                },
            )
        )
    };
    format!(
        "{}{}",
        pad(&left, width.saturating_sub(right.width())),
        right
    )
}
/// The values a statusline format string can reference.
pub(crate) struct StatusInfo<'a> {
    pub mode: &'a str,
    pub name: &'a str,
    pub line: usize,
    pub col: usize,
    pub total: usize,
    pub modified: bool,
    pub ftype: &'a str,
    pub breadcrumb: &'a str,
}

/// Expands a Vim-like statusline format string. Supported: `%f`/`%F` file
/// name, `%l` line, `%c` col, `%L` total lines, `%m` modified flag, `%y`
/// filetype, `%p` percent, `%M` mode, `%C` enclosing-symbol breadcrumb,
/// `%%` literal. Unknown `%x` passes through verbatim.
pub(crate) fn expand_statusline(fmt: &str, s: &StatusInfo) -> String {
    let StatusInfo {
        mode,
        name,
        line,
        col,
        total,
        modified,
        ftype,
        breadcrumb,
    } = *s;
    let pct = if total <= 1 {
        100
    } else {
        (line.saturating_sub(1) * 100) / total.saturating_sub(1)
    };
    let mut out = String::new();
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('f') | Some('F') => out.push_str(name),
            Some('l') => out.push_str(&line.to_string()),
            Some('c') => out.push_str(&col.to_string()),
            Some('L') => out.push_str(&total.to_string()),
            Some('m') => out.push_str(if modified { "[+]" } else { "" }),
            Some('y') => out.push_str(ftype),
            Some('p') => out.push_str(&format!("{pct}%")),
            Some('M') => out.push_str(mode),
            Some('C') => out.push_str(breadcrumb),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}
fn safe_boundary(s: &str, offset: usize) -> usize {
    let mut i = offset.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}
/// The tab line: one row across the top listing "1 2 3 ...", the active
/// tab shown reverse-video. Only ever drawn -- and only ever reserved
/// space by `pane_rects` -- once a second tab exists, so a single-tab
/// session's layout is completely unaffected by this feature existing.
/// The tab whose label is drawn at `(x, y)` on the tabline, if any.
pub fn tab_at(ed: &Editor, width: usize, x: usize, y: usize) -> Option<usize> {
    if ed.tabs.len() <= 1 || y != 0 || !uses_panes(ed) {
        return None;
    }
    let mut used = 0;
    for i in 0..ed.tabs.len() {
        let w = ed.tab_label(i).width();
        if used + w > width {
            break;
        }
        if x >= used && x < used + w {
            return Some(i);
        }
        used += w;
    }
    None
}
/// Whether the screen shows panes (and so a tabline) rather than a
/// full-screen list.
fn uses_panes(ed: &Editor) -> bool {
    !matches!(
        ed.mode,
        Mode::Results | Mode::Far | Mode::Picker | Mode::MarkdownPreview
    )
}
fn draw_tabline(frame: &mut [Vec<u8>], ed: &Editor, width: usize) -> io::Result<()> {
    let Some(row) = frame.get_mut(0) else {
        return Ok(());
    };
    queue!(
        row,
        MoveTo(0, 0),
        SetBackgroundColor(fixed_bg(ed.theme.panel_bg)),
        SetForegroundColor(contrast_on(ed.theme.panel_bg)),
        Print(" ".repeat(width)),
        MoveTo(0, 0)
    )?;
    let mut used = 0;
    for i in 0..ed.tabs.len() {
        let label = ed.tab_label(i);
        if used + label.width() > width {
            break;
        }
        if i == ed.active_tab {
            queue!(
                row,
                SetAttribute(Attribute::Reverse),
                Print(&label),
                SetAttribute(Attribute::NoReverse)
            )?;
        } else {
            queue!(row, Print(&label))?;
        }
        used += label.width();
    }
    queue!(row, ResetColor, SetAttribute(Attribute::Reset))?;
    Ok(())
}

/// Which-key style prefix popup: lists every registered action whose default
/// key sequence continues `seq`, anchored to the bottom-right corner above
/// the message line. Only reachable once the caller has already confirmed
/// the configured delay elapsed, so a completed mapping never flashes it.
fn draw_whichkey(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    seq: &str,
    width: usize,
    height: usize,
) -> io::Result<()> {
    let items = crate::actions::matching(seq);
    if items.is_empty() {
        return Ok(());
    }
    let max_rows = height.saturating_sub(2); // keep the message line and >=1 header row
    if max_rows == 0 {
        return Ok(());
    }
    let visible = items.len().min(max_rows);
    let w = items
        .iter()
        .take(visible)
        .map(|a| a.keys.chars().count() + a.title.chars().count() + 6)
        .max()
        .unwrap_or(16)
        .clamp(16, width.max(16));
    let x = width.saturating_sub(w);
    let y = height.saturating_sub(visible + 2);
    let bg = fixed_bg(ed.theme.float_bg);
    let fg = contrast_on(bg);
    let lines = std::iter::once(format!(" {}{}", ed.config.leader, seq)).chain(
        items
            .iter()
            .take(visible)
            .map(|a| format!(" {}{:<6}{}", ed.config.leader, a.keys, a.title)),
    );
    for (i, text) in lines.enumerate() {
        if let Some(row) = frame.get_mut(y + i) {
            queue!(
                row,
                MoveTo(x as u16, (y + i) as u16),
                SetAttribute(Attribute::Reset),
                SetBackgroundColor(bg),
                SetForegroundColor(fg),
                SetAttribute(if i == 0 {
                    Attribute::Bold
                } else {
                    Attribute::NormalIntensity
                }),
                Print(pad(&text, w)),
                ResetColor,
                SetAttribute(Attribute::Reset)
            )?;
        }
    }
    Ok(())
}
/// Paints the floating window (see `src/float.rs`) anchored at the screen
/// cell `anchor` (the active cursor). Returns where the terminal cursor
/// belongs when the float is focused: on the selected list row or the
/// previewed line, so the hardware cursor isn't left blinking in the
/// buffer underneath.
/// Where a `beside_tree` float goes: `(x, columns, cursor row)` -- the
/// columns on the far side of the tree sidebar from its screen edge, level
/// with the tree's cursor row. `None` (placed like any other float) when
/// the tree isn't shown or leaves too little room beside it.
fn tree_float_region(ed: &Editor, width: usize, height: usize) -> Option<(usize, usize, usize)> {
    let tree = ed.file_tree.as_ref()?;
    let rect = ed
        .windows
        .iter()
        .zip(ed.pane_rects(width, height))
        .find_map(|(w, r)| w.file_tree.then_some(r))?;
    let row = rect.y
        + crate::filetree::HEADER_ROWS
        + tree
            .cursor
            .saturating_sub(tree.top)
            .min(rect.height.saturating_sub(1));
    // One column for the separator between the sidebar and its neighbour.
    let (x, w) = if rect.x == 0 {
        let x = rect.x + rect.width + 1;
        (x, width.saturating_sub(x))
    } else {
        (0, rect.x.saturating_sub(1))
    };
    (w >= 24).then_some((x, w, row))
}

#[allow(clippy::too_many_arguments)]
fn draw_float(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    cache: &mut FrameCache,
    f: &crate::float::Float,
    anchor: (usize, usize),
    beside: Option<(usize, usize, usize)>,
    width: usize,
    height: usize,
) -> io::Result<Option<(usize, usize)>> {
    use crate::float::RowStyle;
    if width < 12 || height < 5 {
        return Ok(None);
    }
    let mut source = f
        .selected_entry()
        .and_then(|e| e.path.as_deref())
        .map(|p| cached_preview_source(ed, cache, p))
        .unwrap_or_default();
    // An open buffer's lines include the empty "line" after a final
    // newline; don't preview it as a real one.
    if source.len() > 1 && source.last().is_some_and(String::is_empty) {
        source.pop();
    }
    let inner_h = if matches!(f.body, crate::float::FloatBody::Terminal { .. }) {
        (height * 2 / 3)
            .clamp(6, 24)
            .min(height.saturating_sub(3).max(1))
    } else {
        f.wanted_height(source.len())
            .min(height.saturating_sub(3).max(1))
    };
    let is_text = matches!(f.body, crate::float::FloatBody::Text(_));
    // A text float is fitted to its content (plus margins), wrapping only
    // what's wider than the screen allows.
    let fit = |max_w: usize| -> (usize, usize) {
        if is_text {
            let max_h = (height * 3 / 5)
                .max(crate::float::MAX_INNER_HEIGHT)
                .min(height.saturating_sub(3).max(1));
            f.text_box(max_w, max_h)
        } else {
            (max_w, inner_h)
        }
    };
    let r = match beside {
        // Level with the tree row (not below it), within the columns
        // beside the sidebar.
        Some((x, cols, row)) => {
            let (w, inner_h) = fit(crate::float::outer_width(width).min(cols));
            let mut r =
                crate::float::place((0, row.saturating_sub(1)), w, inner_h + 2, cols, height);
            r.x += x;
            r
        }
        None => {
            let w = crate::float::outer_width(width);
            if matches!(f.body, crate::float::FloatBody::Terminal { .. }) {
                let h = inner_h + 2;
                Rect {
                    x: width.saturating_sub(w) / 2,
                    y: height.saturating_sub(h) / 2,
                    width: w,
                    height: h,
                }
            } else {
                let (w, inner_h) = fit(w);
                crate::float::place(anchor, w, inner_h + 2, width, height)
            }
        }
    };
    ed.float_rect.set(Some(r));
    let inner_w = r.width.saturating_sub(2);
    let inner_h = r.height.saturating_sub(2);
    let border = if f.focused {
        ed.theme.accent
    } else {
        ed.theme.muted
    };
    // `─ title ─────` and `─ hints ───` labels, clipped to the box.
    let label_rule = |label: &str| {
        let label = clip(&format!("─ {label} "), inner_w);
        let lw = UnicodeWidthStr::width(label.as_str());
        format!("{label}{}", "─".repeat(inner_w.saturating_sub(lw)))
    };
    let hints = if matches!(f.body, crate::float::FloatBody::Terminal { .. }) {
        "Esc close · Ctrl-W unfocus · type to shell".to_string()
    } else if is_text {
        let rows = crate::float::wrap_rows(f.text_lines(), text_wrap_width(inner_w)).len();
        let shown = text_shown_rows(inner_h);
        if rows > shown {
            let (l, c) = f.view.cursor;
            let at = crate::float::wrap_rows(f.text_lines(), text_wrap_width(inner_w))
                .iter()
                .rposition(|r| r.line == l && r.start <= c)
                .unwrap_or(0);
            format!("{}/{} · {}", at + 1, rows, f.text_hints())
        } else {
            f.text_hints().to_string()
        }
    } else if !f.focused {
        ",pf focus · Esc close".to_string()
    } else if f.selected_entry().is_some() {
        "q close · Enter open · s/v split · j/k".to_string()
    } else {
        "q close · j/k scroll".to_string()
    };
    float_border_row(
        frame,
        r.y,
        r.x,
        &format!("╭{}╮", label_rule(&f.title)),
        border,
        ed.theme.float_bg,
    )?;
    let mut focus = None;
    let terminal_id = match &f.body {
        crate::float::FloatBody::Terminal { terminal_id } => Some(*terminal_id),
        _ => None,
    };
    if let Some(id) = terminal_id {
        // Terminal rows are rendered by the VT100 cell painter below. Keep
        // the float's side rails explicit around that content so the border
        // does not disappear when we skip the text-row painter.
        for i in 0..inner_h {
            let y = r.y + 1 + i;
            float_border_row(frame, y, r.x, "│", border, ed.theme.float_bg)?;
            float_border_row(frame, y, r.x + r.width - 1, "│", border, ed.theme.float_bg)?;
        }
        if let Some(pty) = ed.terminals.iter().find(|p| p.id == id) {
            let term_rect = Rect {
                x: r.x + 1,
                y: r.y + 1,
                width: inner_w,
                height: inner_h,
            };
            let selection = ed
                .term_select
                .as_ref()
                .filter(|s| s.terminal == id && s.pane.is_none() && s.offset == pty.scroll_offset())
                .and_then(|s| s.span())
                .map(|span| (span, ed.theme.selection_bg));
            if let Some((x, y)) = draw_terminal_pane(frame, pty, term_rect, None, selection)? {
                focus = Some((x, y));
            }
        }
    }
    if is_text {
        focus = draw_text_float_body(frame, ed, f, r, border)?;
    }
    let rows = if terminal_id.is_some() || is_text {
        Vec::new()
    } else {
        f.rows(&source, &ed.project_root, inner_h)
    };
    let tab = ed.buf().tabstop.max(1);
    for i in 0..if terminal_id.is_some() || is_text {
        0
    } else {
        inner_h
    } {
        let y = r.y + 1 + i;
        let (text, bg) = match rows.get(i) {
            Some(row) => {
                let bg = match row.style {
                    RowStyle::Text | RowStyle::ListItem => ed.theme.float_bg,
                    RowStyle::Target | RowStyle::ListSelected => ed.theme.selection_bg,
                    RowStyle::Rule => ed.theme.panel_bg,
                };
                if matches!(row.style, RowStyle::Target | RowStyle::ListSelected) && focus.is_none()
                {
                    focus = Some((r.x + 1, y));
                }
                let text = if row.style == RowStyle::Rule {
                    let label = format!("── {} ", row.text);
                    let lw = UnicodeWidthStr::width(label.as_str());
                    format!("{label}{}", "─".repeat(inner_w.saturating_sub(lw)))
                } else {
                    format!(" {}", row.text)
                };
                (text, bg)
            }
            None => (String::new(), ed.theme.float_bg),
        };
        float_border_row(frame, y, r.x, "│", border, ed.theme.float_bg)?;
        if let Some(line) = frame.get_mut(y) {
            let fg = contrast_on(bg);
            queue!(
                line,
                MoveTo((r.x + 1) as u16, y as u16),
                SetBackgroundColor(fixed_bg(bg)),
                SetForegroundColor(fg),
                Print(pad_tab(&text, inner_w, tab)),
                ResetColor,
                SetAttribute(Attribute::Reset)
            )?;
        }
        float_border_row(frame, y, r.x + 1 + inner_w, "│", border, ed.theme.float_bg)?;
    }
    float_border_row(
        frame,
        r.y + r.height - 1,
        r.x,
        &format!("╰{}╯", label_rule(&hints)),
        border,
        ed.theme.float_bg,
    )?;
    Ok(f.focused.then(|| focus.unwrap_or((r.x + 1, r.y + 1))))
}
/// Columns a text float's text wraps at inside `inner_w` (its margins
/// taken off).
fn text_wrap_width(inner_w: usize) -> usize {
    inner_w.saturating_sub(2 * crate::float::TEXT_PAD_X).max(1)
}
/// Blank rows above and below a text float's text: none when the box is
/// too short to spare them.
fn text_pad_y(inner_h: usize) -> usize {
    if inner_h >= 3 + 2 * crate::float::TEXT_PAD_Y {
        crate::float::TEXT_PAD_Y
    } else {
        0
    }
}
fn text_shown_rows(inner_h: usize) -> usize {
    inner_h.saturating_sub(2 * text_pad_y(inner_h)).max(1)
}
/// Paints a text float's side rails and wrapped, padded text with the
/// visual selection highlighted. Returns the cursor's screen cell.
fn draw_text_float_body(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    f: &crate::float::Float,
    r: Rect,
    border: Color,
) -> io::Result<Option<(usize, usize)>> {
    let inner_w = r.width.saturating_sub(2);
    let inner_h = r.height.saturating_sub(2);
    let wrap = text_wrap_width(inner_w);
    let pad_y = text_pad_y(inner_h);
    let shown = text_shown_rows(inner_h);
    f.view.layout.set((wrap, shown));
    let lines = f.text_lines();
    let rows = crate::float::wrap_rows(lines, wrap);
    let (cl, cc) = f.view.cursor;
    let cursor_row = rows
        .iter()
        .rposition(|w| w.line == cl && w.start <= cc)
        .unwrap_or(0);
    // The key handler keeps the cursor in view; after a resize re-wraps
    // the text, keep it in view here too.
    let mut top = f.top.min(rows.len().saturating_sub(1));
    if cursor_row < top {
        top = cursor_row;
    } else if cursor_row >= top + shown {
        top = cursor_row + 1 - shown;
    }
    let bg = ed.theme.float_bg;
    let fg = contrast_on(bg);
    let sel_bg = ed.theme.selection_bg;
    let sel_fg = contrast_on(sel_bg);
    let mut focus = None;
    for i in 0..inner_h {
        let y = r.y + 1 + i;
        float_border_row(frame, y, r.x, "│", border, bg)?;
        float_border_row(frame, y, r.x + 1 + inner_w, "│", border, bg)?;
        let Some(line) = frame.get_mut(y) else {
            continue;
        };
        queue!(
            line,
            MoveTo((r.x + 1) as u16, y as u16),
            SetBackgroundColor(fixed_bg(bg)),
            SetForegroundColor(fg),
            Print(" ".repeat(inner_w))
        )?;
        let Some(row) = i
            .checked_sub(pad_y)
            .filter(|&k| k < shown)
            .and_then(|k| rows.get(top + k))
        else {
            queue!(line, ResetColor, SetAttribute(Attribute::Reset))?;
            continue;
        };
        let chars: Vec<char> = lines[row.line].chars().collect();
        let sel = f.selected_cols(row.line);
        let x0 = r.x + 1 + crate::float::TEXT_PAD_X;
        queue!(line, MoveTo(x0 as u16, y as u16))?;
        let mut cells = 0;
        let mut selected_now = false;
        let paint_sel = |line: &mut Vec<u8>, on: bool| -> io::Result<()> {
            if on {
                queue!(
                    line,
                    SetBackgroundColor(fixed_bg(sel_bg)),
                    SetForegroundColor(sel_fg)
                )
            } else {
                queue!(
                    line,
                    SetBackgroundColor(fixed_bg(bg)),
                    SetForegroundColor(fg)
                )
            }
        };
        let in_sel = |c: usize| sel.is_some_and(|(s, e)| c >= s && c < e);
        for (c, &ch) in chars.iter().enumerate().take(row.end).skip(row.start) {
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
            if cells + w > wrap {
                break;
            }
            let on = in_sel(c);
            if on != selected_now {
                paint_sel(line, on)?;
                selected_now = on;
            }
            if row.line == cl && c == cc {
                focus = Some((x0 + cells, y));
            }
            queue!(line, Print(ch))?;
            cells += w;
        }
        // An empty line in the selection still shows a selected cell, as
        // in Vim.
        if row.start == row.end && in_sel(0) {
            paint_sel(line, true)?;
            queue!(line, Print(' '))?;
        }
        if row.line == cl
            && focus.is_none()
            && (cc >= row.start && (cc < row.end || row.start == row.end))
        {
            focus = Some((x0 + cells.min(wrap.saturating_sub(1)), y));
        }
        queue!(line, ResetColor, SetAttribute(Attribute::Reset))?;
    }
    Ok(focus)
}
fn float_border_row(
    frame: &mut [Vec<u8>],
    y: usize,
    x: usize,
    text: &str,
    color: Color,
    bg: Color,
) -> io::Result<()> {
    if let Some(row) = frame.get_mut(y) {
        queue!(
            row,
            MoveTo(x as u16, y as u16),
            SetBackgroundColor(bg),
            SetForegroundColor(color),
            Print(text),
            ResetColor,
            SetAttribute(Attribute::Reset)
        )?;
    }
    Ok(())
}
/// Paints a one-line field's Visual selection (`crate::queryline`) over
/// the row already drawn at `y`: `prefix` is whatever precedes the field's
/// text on that row (a prompt like `> `), so the highlight lines up with
/// the characters it covers.
#[allow(clippy::too_many_arguments)]
fn field_selection(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    y: usize,
    prefix: &str,
    text: &str,
    qc: &crate::queryline::QueryCursor,
    width: usize,
) -> io::Result<()> {
    let Some((s, e)) = qc.selection(text) else {
        return Ok(());
    };
    // An empty field still shows the cursor cell as selected.
    let (s, e) = if s >= e { (s, s + 1) } else { (s, e) };
    let before: String = text.chars().take(s).collect();
    let x = format!("{prefix}{before}").width();
    if x >= width {
        return Ok(());
    }
    let mut selected: String = text.chars().skip(s).take(e - s).collect();
    if selected.is_empty() {
        selected.push(' ');
    }
    let bg = fixed_bg(ed.theme.selection_bg);
    float_border_row(
        frame,
        y,
        x,
        &clip(&selected, width - x),
        contrast_on(bg),
        bg,
    )
}

/// The footer hint for a one-line field in sub-mode `qc`.
fn field_hint(qc: &crate::queryline::QueryCursor) -> String {
    if qc.insert {
        "Esc normal (Vim keys: cw diw f v u . p) · Esc Esc close".to_string()
    } else if qc.visual.is_some() {
        format!(
            "-- {} -- d c y ~ u U r p · o other end · Esc back",
            qc.label()
        )
    } else {
        "-- NORMAL -- i a insert · v V visual · j k list · Esc close".to_string()
    }
}

/// Loads a preview pane's source lines for `path`, memoized in `cache`
/// across frames -- see `FrameCache::preview_source`'s own doc comment for
/// why this matters. An open buffer's content is never cached (already
/// cheap in memory, and must always reflect unsaved edits a stat-based
/// staleness check can't see), and a large file `,gp`-style either read
/// once now this session or that's changed on disk gets its stat checked
/// (cheap) rather than its whole content re-parsed (not cheap) as long as
/// its `mtime` hasn't moved.
fn cached_preview_source(
    ed: &Editor,
    cache: &mut FrameCache,
    path: &std::path::Path,
) -> Vec<String> {
    if ed.buffers.iter().any(|b| b.path.as_deref() == Some(path)) {
        return ed.preview_source_lines(path);
    }
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some(mtime) = mtime {
        if let Some((cached_mtime, lines)) = cache.preview_source.get(path) {
            if *cached_mtime == mtime {
                return lines.clone();
            }
        }
    }
    let lines = ed.preview_source_lines(path);
    if let Some(mtime) = mtime {
        if cache.preview_source.len() > 64 {
            cache.preview_source.clear();
        }
        cache
            .preview_source
            .insert(path.to_path_buf(), (mtime, lines.clone()));
    }
    lines
}
fn draw_results(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    cache: &mut FrameCache,
    width: usize,
    height: usize,
) -> io::Result<(usize, usize)> {
    let Some(r) = &ed.results else {
        return Ok((0, 0));
    };
    let selected = r.selected.len();
    let count = if r.filter.is_empty() {
        format!("{}", r.entries.len())
    } else {
        format!("{}/{}", r.entries.len(), r.all_entries.len())
    };
    plain_row(
        frame,
        0,
        0,
        width,
        &if r.menu {
            format!(" {}  · {} choices", r.title, count)
        } else {
            format!(
                " {}{}  · {} results · {} selected{}",
                if r.quickfix { "QUICKFIX / " } else { "" },
                r.title,
                count,
                selected,
                if r.busy { " · searching…" } else { "" }
            )
        },
        ed.theme.bar_bg,
    )?;
    if height < 4 {
        return Ok((0, 0));
    }
    if r.show_help {
        plain_row(
            frame,
            0,
            0,
            width,
            &format!(" {} — keymaps", r.title),
            ed.theme.bar_bg,
        )?;
        plain_row(
            frame,
            1,
            0,
            width,
            " j/k scroll · Ctrl-d/u page · g/G first/last · any other key closes help",
            Color::Reset,
        )?;
        let entries = r.help_entries(&ed.config.leader);
        for (i, (key, description)) in entries
            .iter()
            .skip(r.help_scroll)
            .take(height - 4)
            .enumerate()
        {
            plain_row(
                frame,
                i + 2,
                0,
                width,
                &format!(" {key:<18} {description}"),
                Color::Reset,
            )?;
        }
        plain_row(
            frame,
            height - 2,
            0,
            width,
            " ? / q / Esc close help and return to the list",
            ed.theme.bar_bg,
        )?;
        plain_row(frame, height - 1, 0, width, "", Color::Reset)?;
        return Ok((0, 2));
    }
    let detail_rows = if r.title == "Hover" || height < 8 {
        0
    } else if r.preview {
        // Don't reserve more list space than there are entries to
        // show (the list still caps out at half the available rows
        // for a genuinely long list, so it keeps scrolling exactly as
        // before) -- otherwise a short list leaves a dead blank gap
        // between it and the preview pane instead of giving that room
        // to the preview, which is what earns the extra space here in
        // the first place.
        let total = height.saturating_sub(4);
        let max_list = (total / 2).max(1);
        let list_needed = r.entries.len().clamp(1, max_list);
        total.saturating_sub(list_needed).max(4)
    } else if height >= 12 {
        if r.is_task_list() || r.review.is_some() || r.tall_detail {
            r.entries
                .get(r.cursor)
                .map(|e| {
                    let lines = if r.tall_detail {
                        wrap_detail(&e.detail, width.saturating_sub(2)).len()
                    } else {
                        e.detail.lines().count()
                    };
                    lines + usize::from(r.review.is_some())
                })
                .map(|n| n.saturating_sub(1))
                .unwrap_or(0)
                .clamp(4, (height.saturating_sub(4) / 2).max(4))
        } else {
            4
        }
    } else {
        0
    };
    let list_rows = height.saturating_sub(4 + detail_rows);
    let first = r.cursor.saturating_sub(list_rows.saturating_sub(1));
    for i in 0..list_rows {
        let idx = first + i;
        if idx < r.entries.len() {
            ed.list_hits.borrow_mut().push((i + 2, idx));
        }
        let text = r
            .entries
            .get(idx)
            .map(|e| {
                format!(
                    "{} {:>4}  {}",
                    if r.selected.contains(&idx) {
                        "●"
                    } else {
                        " "
                    },
                    idx + 1,
                    e.display(&ed.project_root)
                )
            })
            .unwrap_or_default();
        plain_row(
            frame,
            i + 2,
            0,
            width,
            &text,
            if idx == r.cursor {
                ed.theme.selection_bg
            } else {
                Color::Reset
            },
        )?;
    }
    let prompt = if let Some(forward) = r.search_input {
        format!(
            "{}{}{}",
            if forward { '/' } else { '?' },
            r.query,
            if r.live && r.grep_fixed {
                "  [fixed]"
            } else {
                ""
            }
        )
    } else if r.filter_input {
        format!("Filter: {}", r.filter)
    } else {
        format!(
            " {}{}{}",
            if r.quickfix {
                "Search / g? · n N"
            } else if r.menu {
                "/ search"
            } else {
                "Ctrl-Q → quickfix"
            },
            if r.live { " · i edit grep query" } else { "" },
            if r.filter.is_empty() {
                " · f filter"
            } else {
                " · f filter (active)"
            }
        )
    };
    plain_row(frame, 1, 0, width, &prompt, Color::Reset)?;
    if r.search_input.is_some() {
        field_selection(frame, ed, 1, "/", &r.query, &r.qcursor, width)?;
    } else if r.filter_input {
        field_selection(frame, ed, 1, "Filter: ", &r.filter, &r.qcursor, width)?;
    }
    let detail_y = 2 + list_rows;
    if detail_rows > 0 {
        // When the file-content preview is on, separate it from the results
        // list with the same labelled rule the file picker uses, so the
        // preview region is visibly distinct. (The always-on detail line shown
        // on tall terminals without preview is not a file preview, so it keeps
        // no border.)
        let (content_y, content_rows) = if r.preview {
            let label = "── preview ";
            let lw = UnicodeWidthStr::width(label);
            let border = if lw < width {
                format!("{label}{}", "─".repeat(width - lw))
            } else {
                "─".repeat(width)
            };
            plain_row(frame, detail_y, 0, width, &border, ed.theme.panel_bg)?;
            (detail_y + 1, detail_rows.saturating_sub(1))
        } else {
            (detail_y, detail_rows)
        };
        let path = r.entries.get(r.cursor).and_then(|e| e.path.clone());
        let preview = path.and_then(|p| {
            let source = cached_preview_source(ed, cache, &p);
            r.preview_rows(
                &source,
                content_rows,
                width.saturating_sub(2),
                crate::results::PREVIEW_CONTEXT_BEFORE,
            )
        });
        if let Some(rows) = preview {
            for (i, row) in rows.iter().enumerate() {
                plain_row(
                    frame,
                    content_y + i,
                    0,
                    width,
                    &format!("{} {}", if row.is_match { ">" } else { " " }, row.text),
                    if row.is_match {
                        ed.theme.selection_bg
                    } else {
                        ed.theme.panel_bg
                    },
                )?;
            }
        } else {
            let detail = r
                .entries
                .get(r.cursor)
                .map(|e| {
                    if e.detail.is_empty() {
                        e.text.as_str()
                    } else {
                        e.detail.as_str()
                    }
                })
                .unwrap_or("No results");
            let metadata_lines = usize::from(r.entries.get(r.cursor).is_some_and(|entry| {
                crate::task_tracker::TaskTarget::from_result(entry).is_some()
            }));
            // Tall detail panes (`:worktrees` descriptions) wrap long lines
            // instead of clipping them at the right edge.
            let lines: Vec<String> = if r.tall_detail {
                wrap_detail(detail, width.saturating_sub(2))
            } else {
                detail.lines().map(str::to_string).collect()
            };
            for (i, line) in lines
                .iter()
                .skip(metadata_lines)
                .take(content_rows)
                .enumerate()
            {
                plain_row(
                    frame,
                    content_y + i,
                    0,
                    width,
                    &format!("  {line}"),
                    ed.theme.panel_bg,
                )?;
            }
        }
    }
    let field_footer;
    let footer = if r.search_input.is_some() && r.live {
        field_footer = format!(
            "{} · Ctrl-f fixed-string{}",
            field_hint(&r.qcursor),
            if r.qcursor.insert {
                " · ↑↓ history"
            } else {
                ""
            }
        );
        field_footer.as_str()
    } else if r.search_input.is_some() || r.filter_input {
        field_footer = field_hint(&r.qcursor);
        field_footer.as_str()
    } else if r.git_status && r.preview {
        "? keys · q close · p preview off · w wrap · Ctrl-e/y scroll · s/u/D/c/C/r git actions"
    } else if r.git_status {
        "? keys · q close · s stage · u unstage · D discard · c/C commit/amend · r refresh · p preview"
    } else if r.is_task_list() {
        "? keys · D done · O open · dd delete · Enter open · q close · / search · f filter"
    } else if matches!(
        r.review,
        Some(crate::notes::ReviewList::Comments {
            confirm_delete: Some(_),
            ..
        })
    ) {
        "Delete the selected comment(s)? y yes · any other key cancels"
    } else if matches!(
        r.review,
        Some(crate::notes::ReviewList::Reviews {
            confirm_delete: Some(_)
        })
    ) {
        "Delete this review and its agent runs? y yes · any other key cancels"
    } else if matches!(r.review, Some(crate::notes::ReviewList::Comments { .. })) {
        "? keys · R resolve · r reply · e edit · d delete · o filter · m move · A agent · s reviews"
    } else if matches!(r.review, Some(crate::notes::ReviewList::Reviews { .. })) {
        "? keys · Enter switch · n new · r rename · c close/reopen · D delete · q close"
    } else if matches!(r.review, Some(crate::notes::ReviewList::Runs)) {
        "? keys · Enter open the run's output · / search · q close"
    } else if matches!(r.review, Some(crate::notes::ReviewList::AgentOutput)) {
        "? keys · Enter go · c finding → comment · e edit comment · Ctrl-Q quickfix · q close"
    } else if r.menu {
        "Enter choose · j/k move · / search · f filter · q close"
    } else if r.preview {
        "? keys · q close · Enter open · p preview off · w wrap · Ctrl-e/y scroll · Ctrl-Q quickfix"
    } else {
        "? keys · q close · Enter open · A agent · Tab select · y/Y copy · / search · Ctrl-Q quickfix"
    };
    let footer = if r.delete_prompt.is_some() {
        "Confirm deletion: y yes · n no · Esc cancel"
    } else {
        footer
    };
    plain_row(frame, height - 2, 0, width, footer, ed.theme.bar_bg)?;
    plain_row(
        frame,
        height - 1,
        0,
        width,
        r.delete_prompt
            .as_ref()
            .map(|p| p.text.as_str())
            .unwrap_or_else(|| r.error.as_deref().unwrap_or(&ed.message)),
        Color::Reset,
    )?;
    Ok(if r.search_input.is_some() || r.filter_input {
        // Column tracks `qcursor.pos` (a char index into `query`/`filter`,
        // not the end of the string) so the terminal cursor lands where
        // Normal/Insert sub-mode editing actually is, matching how a real
        // buffer's cursor is never just parked at end-of-line.
        let prefix_chars = if r.search_input.is_some() {
            1 // '/' or '?'
        } else {
            "Filter: ".chars().count()
        };
        let upto: String = prompt.chars().take(prefix_chars + r.qcursor.pos).collect();
        (clip(&upto, width.saturating_sub(1)).width(), 1)
    } else {
        (0, (r.cursor - first + 2).min(height - 1))
    })
}
/// The `:far` replace screen: a summary bar, the three input fields, the
/// match list grouped by file (each match shown as the line it becomes),
/// and -- given the room -- a `-`/`+` preview of the line under the cursor
/// in its surrounding source.
fn draw_far(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    cache: &mut FrameCache,
    width: usize,
    height: usize,
) -> io::Result<(usize, usize)> {
    use crate::far::{Field, Row};
    let Some(far) = &ed.far else {
        return Ok((0, 0));
    };
    plain_row(
        frame,
        0,
        0,
        width,
        &format!(
            " Search & replace · {}{} match(es) in {} file(s) · {} selected{}",
            far.match_count(),
            if far.truncated { "+" } else { "" },
            far.files.len(),
            far.enabled_count(),
            if far.busy { " · searching…" } else { "" }
        ),
        ed.theme.bar_bg,
    )?;
    if height < 8 {
        return Ok((0, 0));
    }
    let mut cursor = None;
    for (i, field) in Field::ALL.into_iter().enumerate() {
        let editing = far.editing == Some(field);
        let prefix = format!("{}{} ", if editing { "▸" } else { " " }, field.label());
        let text = far.text(field);
        if text.is_empty() && !editing {
            let hint = match field {
                Field::Search => "(regex, as in :s -- s to edit)",
                Field::Replace => "(\\1 / & for groups; empty deletes -- r to edit)",
                Field::Files => "(all files · e.g. *.rs !tests/** -- f to edit)",
            };
            plain_row(frame, 1 + i, 0, width, &prefix, Color::Reset)?;
            let x = prefix.width().min(width);
            float_border_row(
                frame,
                1 + i,
                x,
                &pad(hint, width - x),
                ed.theme.muted,
                Color::Reset,
            )?;
        } else {
            plain_row(
                frame,
                1 + i,
                0,
                width,
                &format!("{prefix}{text}"),
                Color::Reset,
            )?;
        }
        if editing {
            field_selection(frame, ed, 1 + i, &prefix, text, &far.qcursor, width)?;
            let upto: String = text.chars().take(far.qcursor.pos).collect();
            let x = clip(&format!("{prefix}{upto}"), width.saturating_sub(1)).width();
            cursor = Some((x, 1 + i));
        }
    }
    let options = format!(
        " {} · {}",
        if far.fixed { "literal" } else { "regex" },
        far.case.label()
    );
    match &far.error {
        Some(e) => {
            plain_row(frame, 4, 0, width, &options, Color::Reset)?;
            let x = (options.width() + 3).min(width);
            float_border_row(
                frame,
                4,
                x,
                &pad(e, width - x),
                ed.theme.error,
                Color::Reset,
            )?;
        }
        None => float_border_row(
            frame,
            4,
            0,
            &pad(&options, width),
            ed.theme.muted,
            Color::Reset,
        )?,
    }
    let avail = height.saturating_sub(5 + 2);
    let preview_rows = if avail >= 12 { (avail / 3).max(4) } else { 0 };
    let list_rows = avail - preview_rows;
    let rows = far.rows();
    let first = far.cursor.saturating_sub(list_rows.saturating_sub(1));
    for i in 0..list_rows {
        let y = 5 + i;
        let idx = first + i;
        let Some(row) = rows.get(idx).copied() else {
            let text = if idx == 0 && far.search.is_empty() {
                "  Type a search pattern to list matches"
            } else if idx == 0 && !far.busy && far.error.is_none() {
                "  No matches"
            } else {
                ""
            };
            plain_row(frame, y, 0, width, text, Color::Reset)?;
            continue;
        };
        let (text, fg) = match row {
            Row::File(fi) => {
                let f = &far.files[fi];
                let on = far.enabled_in(fi);
                let mark = if on == f.matches.len() {
                    "[x]"
                } else if on == 0 {
                    "[ ]"
                } else {
                    "[-]"
                };
                let rel = f.path.strip_prefix(&ed.project_root).unwrap_or(&f.path);
                (
                    format!("{mark} {}  ({on}/{})", rel.display(), f.matches.len()),
                    ed.theme.accent,
                )
            }
            Row::Match(fi, mi) => {
                let f = &far.files[fi];
                let m = &f.matches[mi];
                let on = far.is_enabled(&f.path, m);
                let line = if on { m.new_line() } else { m.old.clone() };
                (
                    format!(
                        "    {} {:>5}:{:<3} {}",
                        if on { "[x]" } else { "[ ]" },
                        m.line + 1,
                        m.col() + 1,
                        line.trim_start().replace('\n', "⏎")
                    ),
                    if on { Color::Reset } else { ed.theme.muted },
                )
            }
        };
        if idx == far.cursor {
            plain_row(frame, y, 0, width, &text, ed.theme.selection_bg)?;
        } else {
            float_border_row(frame, y, 0, &pad(&text, width), fg, Color::Reset)?;
        }
    }
    if preview_rows > 0 {
        let y0 = 5 + list_rows;
        let target = match rows.get(far.cursor).copied() {
            Some(Row::Match(fi, mi)) => Some((fi, mi)),
            Some(Row::File(fi)) => Some((fi, 0)),
            None => None,
        };
        let label = match target {
            Some((fi, mi)) => {
                let f = &far.files[fi];
                let rel = f.path.strip_prefix(&ed.project_root).unwrap_or(&f.path);
                format!("── preview · {}:{} ", rel.display(), f.matches[mi].line + 1)
            }
            None => "── preview ".to_string(),
        };
        let lw = UnicodeWidthStr::width(label.as_str());
        let rule = format!(
            "{}{}",
            clip(&label, width),
            "─".repeat(width.saturating_sub(lw))
        );
        plain_row(frame, y0, 0, width, &rule, ed.theme.panel_bg)?;
        let body = preview_rows - 1;
        let mut lines: Vec<(String, Color)> = Vec::new();
        if let Some((fi, mi)) = target {
            let f = &far.files[fi];
            let m = &f.matches[mi];
            let source = cached_preview_source(ed, cache, &f.path);
            // What applying would make of the whole line: every selected
            // occurrence on it, not just the one under the cursor.
            let on: Vec<_> = f
                .matches
                .iter()
                .filter(|o| o.line == m.line && far.is_enabled(&f.path, o))
                .cloned()
                .collect();
            let before = body.saturating_sub(2) / 2;
            for l in m.line.saturating_sub(before)..m.line {
                lines.push((
                    format!("  {}", source.get(l).map_or("", |s| s)),
                    ed.theme.muted,
                ));
            }
            if on.is_empty() {
                lines.push((format!("  {}", m.old), Color::Reset));
            } else {
                lines.push((format!("- {}", m.old), ed.theme.git_delete));
                let new = crate::far::replace_line(&m.old, &on);
                for part in new.split('\n') {
                    lines.push((format!("+ {part}"), ed.theme.git_add));
                }
            }
            let mut l = m.line + 1;
            while lines.len() < body && l < source.len() {
                lines.push((format!("  {}", source[l]), ed.theme.muted));
                l += 1;
            }
        }
        let tab = ed.buf().tabstop.max(1);
        for i in 0..body {
            let (text, fg) = lines
                .get(i)
                .cloned()
                .unwrap_or((String::new(), Color::Reset));
            float_border_row(
                frame,
                y0 + 1 + i,
                0,
                &pad_tab(&text, width, tab),
                fg,
                Color::Reset,
            )?;
        }
    }
    let footer = if far.editing.is_some() {
        if far.qcursor.insert {
            "Tab/S-Tab next/prev field · Enter list · Esc normal (Vim keys) · Esc Esc list"
                .to_string()
        } else {
            format!(
                "-- {} -- Tab/S-Tab next/prev field · j k Enter list · Esc list",
                far.qcursor.label()
            )
        }
    } else {
        "q close · Space toggle · a all · s/r/f edit · c case · F literal · R replace · U undo · Enter open"
            .to_string()
    };
    plain_row(frame, height - 2, 0, width, &footer, ed.theme.bar_bg)?;
    plain_row(frame, height - 1, 0, width, &ed.message, Color::Reset)?;
    Ok(cursor.unwrap_or((0, (5 + far.cursor - first).min(height - 1))))
}
fn draw_picker(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    cache: &mut FrameCache,
    width: usize,
    height: usize,
) -> io::Result<(usize, usize)> {
    let Some(p) = &ed.file_picker else {
        return Ok((0, 0));
    };
    plain_row(
        frame,
        0,
        0,
        width,
        &format!("> {}", p.query),
        ed.theme.bar_bg,
    )?;
    field_selection(frame, ed, 0, "> ", &p.query, &p.qcursor, width)?;
    // Same "don't reserve more list space than there are entries to
    // show" rule `draw_results` applies to its own preview pane -- see
    // its own comment for why.
    let detail_rows = if height < 10 {
        0
    } else if p.preview {
        let total = height.saturating_sub(2);
        let max_list = (total / 2).max(1);
        let list_needed = p.matches.len().clamp(1, max_list);
        total.saturating_sub(list_needed).max(4)
    } else {
        0
    };
    let list_rows = height.saturating_sub(2 + detail_rows);
    let start = p.selected.saturating_sub(list_rows.saturating_sub(1));
    for (i, (_, path)) in p.matches.iter().skip(start).take(list_rows).enumerate() {
        let idx = i + start;
        ed.list_hits.borrow_mut().push((i + 1, idx));
        let marker = if p.marked.contains(&idx) {
            "● "
        } else {
            "  "
        };
        plain_row(
            frame,
            i + 1,
            0,
            width,
            &format!("{marker}{path}"),
            if idx == p.selected {
                ed.theme.selection_bg
            } else {
                Color::Reset
            },
        )?;
    }
    let preview_y = 1 + list_rows;
    if detail_rows > 0 {
        // A clear, labelled rule separating the file list from the preview
        // pane, so the preview (toggled with Ctrl-r) is visibly distinct
        // rather than blending into the list above it.
        let label = "── preview ";
        let lw = UnicodeWidthStr::width(label);
        let border = if lw < width {
            format!("{label}{}", "─".repeat(width - lw))
        } else {
            "─".repeat(width)
        };
        plain_row(frame, preview_y, 0, width, &border, ed.theme.panel_bg)?;
        let content_y = preview_y + 1;
        let content_rows = detail_rows.saturating_sub(1);
        let source = p
            .matches
            .get(p.selected)
            .map(|(_, rel)| cached_preview_source(ed, cache, &ed.project_root.join(rel)))
            .unwrap_or_default();
        let shown = source.iter().skip(p.preview_scroll).take(content_rows);
        for (i, line) in shown.enumerate() {
            plain_row(
                frame,
                content_y + i,
                0,
                width,
                &clip(line, width),
                Color::Reset,
            )?;
        }
        let filled = source
            .len()
            .saturating_sub(p.preview_scroll)
            .min(content_rows);
        for i in filled..content_rows {
            plain_row(frame, content_y + i, 0, width, "", Color::Reset)?;
        }
    }
    plain_row(
        frame,
        height - 1,
        0,
        width,
        &format!(
            "{}{}/{} files{}{} · Enter open · Tab mark · Ctrl-Q quickfix{} · Ctrl-r preview{} · {}",
            // Out of Insert, the sub-mode leads, so a narrow footer that
            // clips its end still says which keys apply.
            if p.qcursor.insert {
                String::new()
            } else {
                format!("-- {} -- ", p.qcursor.label())
            },
            p.matches.len(),
            p.stats.matched,
            if p.marked.is_empty() {
                String::new()
            } else {
                format!(" ({} marked)", p.marked.len())
            },
            if ed.search_job.files_rx.is_some() {
                " · scanning…"
            } else {
                ""
            },
            if p.marked.is_empty() { "" } else { " (marked)" },
            if p.preview {
                " (on) · Ctrl-e/y scroll"
            } else {
                ""
            },
            field_hint(&p.qcursor),
        ),
        ed.theme.bar_bg,
    )?;
    Ok((
        {
            let upto: String = p.query.chars().take(p.qcursor.pos).collect();
            clip(&format!("> {}", upto), width.saturating_sub(1)).width()
        },
        0,
    ))
}
/// The worst diagnostic severity under `path` -- for a file, its own
/// diagnostics; for a directory, any descendant's (even an unexpanded
/// one, since diagnostics are keyed by full path regardless of what the
/// lazily-built tree has loaded) -- rendered as the same E/W/I letters
/// the buffer gutter already uses.
pub(crate) fn tree_diagnostic_marker(
    ed: &Editor,
    path: &std::path::Path,
    is_dir: bool,
) -> Option<char> {
    let rank = |s: crate::lsp::Severity| match s {
        crate::lsp::Severity::Error => 0,
        crate::lsp::Severity::Warning => 1,
        _ => 2,
    };
    let worst = if is_dir {
        ed.diagnostics
            .iter()
            .filter(|(p, ds)| !ds.is_empty() && p.starts_with(path))
            .flat_map(|(_, ds)| ds.iter())
            .map(|d| d.severity)
            .min_by_key(|s| rank(*s))
    } else {
        ed.diagnostics
            .get(path)
            .into_iter()
            .flat_map(|ds| ds.iter())
            .map(|d| d.severity)
            .min_by_key(|s| rank(*s))
    };
    worst.map(|s| match s {
        crate::lsp::Severity::Error => 'E',
        crate::lsp::Severity::Warning => 'W',
        _ => 'I',
    })
}

/// One styled run of a file tree row.
struct TreeSeg {
    text: String,
    fg: Option<Color>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
}

impl TreeSeg {
    fn new(text: impl Into<String>, fg: Option<Color>) -> Self {
        TreeSeg {
            text: text.into(),
            fg,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
        }
    }
    fn width(&self) -> usize {
        UnicodeWidthStr::width(self.text.as_str())
    }
}

/// Writes `segs` as one `width`-cell row at (x, y) on `bg`, truncating
/// whatever doesn't fit.
fn tree_row(
    row: &mut Vec<u8>,
    x: usize,
    y: usize,
    width: usize,
    segs: &[TreeSeg],
    bg: Option<Color>,
) -> io::Result<()> {
    let bg = bg.map(fixed_bg);
    let highlight_fg = bg.filter(|c| *c != Color::Reset).map(contrast_on);
    queue!(row, MoveTo(x as u16, y as u16))?;
    if let Some(bg) = bg {
        queue!(row, SetBackgroundColor(bg))?;
    }
    let mut used = 0;
    for s in segs {
        if used >= width {
            break;
        }
        let text = clip(&s.text, width - used);
        used += UnicodeWidthStr::width(text.as_str());
        queue!(
            row,
            SetForegroundColor(highlight_fg.or(s.fg).unwrap_or(Color::Reset))
        )?;
        if s.bold {
            queue!(row, SetAttribute(Attribute::Bold))?;
        }
        if s.dim && highlight_fg.is_none() {
            queue!(row, SetAttribute(Attribute::Dim))?;
        }
        if s.italic {
            queue!(row, SetAttribute(Attribute::Italic))?;
        }
        if s.underline {
            queue!(row, SetAttribute(Attribute::Underlined))?;
        }
        queue!(row, Print(text))?;
        if s.bold || s.dim {
            queue!(row, SetAttribute(Attribute::NormalIntensity))?;
        }
        if s.italic {
            queue!(row, SetAttribute(Attribute::NoItalic))?;
        }
        if s.underline {
            queue!(row, SetAttribute(Attribute::NoUnderline))?;
        }
    }
    queue!(
        row,
        SetForegroundColor(highlight_fg.unwrap_or(Color::Reset)),
        Print(" ".repeat(width.saturating_sub(used))),
        SetAttribute(Attribute::Reset),
        ResetColor
    )
}

/// `~`-shortened display of the tree root for the header.
fn tree_root_label(root: &std::path::Path) -> String {
    let full = root.display().to_string();
    match dirs::home_dir().map(|h| h.display().to_string()) {
        Some(home) if full.starts_with(&home) && home.len() > 1 => {
            format!("~{}", &full[home.len()..])
        }
        _ => full,
    }
}

/// Renders the file tree sidebar: a header (root, live filter, view flags,
/// marks/clipboard counts) above one row per visible node -- indent guides,
/// an expander arrow, an optional Nerd Font icon, and the name colored by
/// kind/git status (open buffers bold, the current file underlined, filter
/// hits highlighted) -- with git / diagnostic / bookmark / unsaved badges
/// right-aligned. Per-directory diagnostic roll-ups are computed once per
/// frame here and git roll-ups once per refresh, so a row costs O(1)
/// lookups no matter how many files have markers. `?` swaps the list
/// for the key reference.
fn draw_file_tree_pane(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    tree: &crate::filetree::FileTree,
    rect: Rect,
    active: bool,
) -> io::Result<Option<(usize, usize)>> {
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    if rect.height == 0 || rect.width == 0 {
        return Ok(None);
    }
    let icons = ed.config.tree_icons;
    let mut cursor = None;
    let dirc = Some(ed.theme.tree_dir);
    let guide = Some(ed.theme.muted);

    // Header.
    let header = crate::filetree::HEADER_ROWS.min(rect.height);
    // Screen column where the filter's text starts, for its Visual highlight.
    let mut filter_x = None;
    if header > 0 {
        if let Some(row) = frame.get_mut(rect.y) {
            let mut segs = Vec::new();
            let mut right = Vec::new();
            if tree.show_help {
                let mut s = TreeSeg::new(" Tree keys", Some(ed.theme.accent));
                s.bold = true;
                segs.push(s);
                segs.push(TreeSeg::new(" (j/k scroll)", guide));
            } else {
                let name = tree
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| tree_root_label(&tree.root));
                let mut s = TreeSeg::new(
                    if icons {
                        format!(" \u{f07c} {name}")
                    } else {
                        format!(" {name}")
                    },
                    Some(ed.theme.accent),
                );
                s.bold = true;
                segs.push(s);
                if !tree.filter.is_empty() || tree.filter_input {
                    let mut q = TreeSeg::new(format!("  /{}", tree.filter), Some(ed.theme.warning));
                    q.bold = true;
                    if active && tree.filter_input {
                        filter_x = Some(
                            rect.x + segs.iter().map(TreeSeg::width).sum::<usize>() + "  /".width(),
                        );
                        // At the query's own cursor (`crate::queryline`),
                        // which Normal sub-mode can move off the end.
                        let upto: String =
                            tree.filter.chars().take(tree.filter_cursor.pos).collect();
                        let x = segs.iter().map(TreeSeg::width).sum::<usize>()
                            + format!("  /{upto}").width();
                        cursor = Some((rect.x + x.min(rect.width.saturating_sub(1)), rect.y));
                    }
                    segs.push(q);
                    segs.push(TreeSeg::new(format!(" {}", tree.matched.len()), guide));
                } else if tree.root != ed.project_root {
                    segs.push(TreeSeg::new(
                        format!(" {}", tree_root_label(&tree.root)),
                        guide,
                    ));
                }
                if !tree.marked.is_empty() {
                    right.push(TreeSeg::new(
                        format!("✓{} ", tree.marked.len()),
                        Some(ed.theme.special),
                    ));
                }
                if let Some((items, cut)) = &tree.clipboard {
                    right.push(TreeSeg::new(
                        format!("{}{} ", if *cut { "✂" } else { "⎘" }, items.len()),
                        Some(ed.theme.accent),
                    ));
                }
                if tree.sort != crate::filetree::SortMode::Name {
                    right.push(TreeSeg::new(format!("↓{} ", tree.sort.name()), guide));
                }
                if tree.show_hidden {
                    right.push(TreeSeg::new("H ", guide));
                }
                if tree.show_ignored {
                    right.push(TreeSeg::new("I ", guide));
                }
            }
            let rw: usize = right.iter().map(TreeSeg::width).sum();
            let lw: usize = segs.iter().map(TreeSeg::width).sum();
            if rw > 0 && lw + rw < rect.width {
                segs.push(TreeSeg::new(" ".repeat(rect.width - lw - rw), None));
                segs.extend(right);
            }
            tree_row(row, rect.x, rect.y, rect.width, &segs, None)?;
        }
    }
    if let Some(x) = filter_x {
        let pad = " ".repeat(x);
        field_selection(
            frame,
            ed,
            rect.y,
            &pad,
            &tree.filter,
            &tree.filter_cursor,
            rect.x + rect.width,
        )?;
    }
    let list_y = rect.y + header;
    let list_h = rect.height - header;

    if tree.show_help {
        let entries = crate::filetree::HELP;
        let colw = 10;
        for y in 0..list_h {
            let Some(row) = frame.get_mut(list_y + y) else {
                continue;
            };
            let segs = match entries.get(tree.help_scroll + y) {
                Some((k, d)) => vec![
                    TreeSeg::new(format!(" {:<w$}", k, w = colw - 1), Some(ed.theme.warning)),
                    TreeSeg::new(*d, None),
                ],
                None => Vec::new(),
            };
            tree_row(row, rect.x, list_y + y, rect.width, &segs, None)?;
        }
        return Ok(cursor);
    }

    // Per-frame lookups.
    let diag_rank = |s: crate::lsp::Severity| match s {
        crate::lsp::Severity::Error => 0u8,
        crate::lsp::Severity::Warning => 1,
        _ => 2,
    };
    let mut diag_dirs: HashMap<&Path, u8> = HashMap::new();
    for (p, ds) in &ed.diagnostics {
        let Some(worst) = ds.iter().map(|d| diag_rank(d.severity)).min() else {
            continue;
        };
        for a in p.ancestors().skip(1) {
            if !a.starts_with(&tree.root) {
                break;
            }
            match diag_dirs.get(a) {
                Some(&have) if have <= worst => break,
                _ => {
                    diag_dirs.insert(a, worst);
                }
            }
        }
    }
    let mut open_bufs: HashSet<&Path> = HashSet::new();
    let mut dirty: HashSet<&Path> = HashSet::new();
    for b in &ed.buffers {
        if let Some(p) = &b.path {
            open_bufs.insert(p);
            if b.is_modified() {
                dirty.insert(p);
            }
        }
    }
    let current: Option<&Path> = ed
        .windows
        .get(tree.last_edit_window)
        .and_then(|w| ed.buffers.iter().find(|b| b.id == w.buffer))
        .or_else(|| ed.buffers.get(ed.cur))
        .and_then(|b| b.path.as_deref());
    let cut: HashSet<&Path> = match &tree.clipboard {
        Some((items, true)) => items.iter().map(std::path::PathBuf::as_path).collect(),
        _ => HashSet::new(),
    };
    let row_bg = if active {
        ed.theme.tree_cursor_bg
    } else {
        ed.theme.cursorline_bg
    };

    if tree.nodes.is_empty() && list_h > 0 {
        if let Some(row) = frame.get_mut(list_y) {
            let msg = if tree.filter.is_empty() {
                "  (empty)"
            } else {
                "  no matches"
            };
            let mut s = TreeSeg::new(msg, guide);
            s.italic = true;
            tree_row(row, rect.x, list_y, rect.width, &[s], None)?;
        }
    }
    for y in 0..list_h {
        let Some(row) = frame.get_mut(list_y + y) else {
            continue;
        };
        let idx = tree.top + y;
        let Some(n) = tree.nodes.get(idx) else {
            if !(tree.nodes.is_empty() && y == 0) {
                tree_row(row, rect.x, list_y + y, rect.width, &[], None)?;
            }
            continue;
        };
        let selected = tree.cursor == idx;
        let mut segs: Vec<TreeSeg> = Vec::with_capacity(8);
        let mut sign = if tree.marked.contains(&n.path) {
            TreeSeg::new("✓", Some(ed.theme.special))
        } else if selected && active {
            TreeSeg::new("▌", Some(ed.theme.tree_dir))
        } else {
            TreeSeg::new(" ", None)
        };
        sign.bold = true;
        segs.push(sign);
        if n.depth > 0 {
            let mut g = String::with_capacity(n.depth * 4);
            for l in 0..n.depth {
                g.push_str(if l + 1 == n.depth {
                    if n.last {
                        "└ "
                    } else {
                        "├ "
                    }
                } else if l < 64 && n.rails & (1u64 << l) != 0 {
                    "│ "
                } else {
                    "  "
                });
            }
            segs.push(TreeSeg::new(g, guide));
        }
        let arrow = if !n.is_dir {
            "  "
        } else if icons {
            if n.open {
                "\u{f47c} "
            } else {
                "\u{f460} "
            }
        } else if n.open {
            "▾ "
        } else {
            "▸ "
        };
        segs.push(TreeSeg::new(arrow, guide));
        let name_col = segs.iter().map(TreeSeg::width).sum::<usize>() + if icons { 2 } else { 0 };
        if icons {
            let (glyph, color) = crate::filetree::icon(&n.name, n.is_dir, n.open, n.link.is_some());
            let mut s = TreeSeg::new(format!("{glyph} "), Some(color));
            s.dim = n.ignored;
            segs.push(s);
        }
        let git = tree.git_marker(&n.path, n.is_dir);
        let hit = tree.matched.contains(&n.path);
        let mut name = TreeSeg::new(
            n.name.clone(),
            if n.ignored || cut.contains(n.path.as_path()) {
                Some(ed.theme.muted)
            } else if hit {
                Some(ed.theme.warning)
            } else if n.is_dir {
                dirc
            } else if n.link.is_some() {
                Some(ed.theme.accent)
            } else {
                git.map(|c| ed.theme.git(c))
            },
        );
        name.bold = n.is_dir || hit || open_bufs.contains(n.path.as_path());
        name.underline = current == Some(n.path.as_path());
        name.italic = cut.contains(n.path.as_path());
        segs.push(name);
        if let Some(l) = &n.link {
            segs.push(TreeSeg::new(format!(" → {}", l.display()), guide));
        }

        // Right-aligned badges.
        let mut right: Vec<TreeSeg> = Vec::new();
        if dirty.contains(n.path.as_path()) {
            right.push(TreeSeg::new(" ●", Some(ed.theme.warning)));
        }
        if tree.bookmarks.contains(&n.path) {
            right.push(TreeSeg::new(" \u{2605}", Some(ed.theme.warning)));
        }
        if let Some(c) = git {
            right.push(TreeSeg::new(format!(" {c}"), Some(ed.theme.git(c))));
        }
        let diag = if n.is_dir {
            diag_dirs.get(n.path.as_path()).copied()
        } else {
            tree_diagnostic_marker(ed, &n.path, false).map(|c| match c {
                'E' => 0,
                'W' => 1,
                _ => 2,
            })
        };
        if let Some(r) = diag {
            let (c, col) = match r {
                0 => ('E', ed.theme.error),
                1 => ('W', ed.theme.warning),
                _ => ('I', ed.theme.accent),
            };
            let mut s = TreeSeg::new(format!(" {c}"), Some(col));
            s.bold = true;
            right.push(s);
        }
        if !right.is_empty() {
            right.push(TreeSeg::new(" ", None));
        }
        let rw: usize = right.iter().map(TreeSeg::width).sum();
        let avail = rect.width.saturating_sub(rw);
        let lw: usize = segs.iter().map(TreeSeg::width).sum();
        if lw > avail {
            // Truncate from the end of the left part, marking it with `…`.
            let mut budget = avail.saturating_sub(1);
            for s in segs.iter_mut() {
                let w = s.width();
                if w <= budget {
                    budget -= w;
                } else {
                    s.text = clip(&s.text, budget);
                    budget = 0;
                }
            }
            segs.retain(|s| !s.text.is_empty());
            segs.push(TreeSeg::new("…", guide));
        }
        let lw: usize = segs.iter().map(TreeSeg::width).sum();
        if !right.is_empty() && lw + rw <= rect.width {
            segs.push(TreeSeg::new(" ".repeat(rect.width - lw - rw), None));
            segs.extend(right);
        }
        let bg = selected.then_some(row_bg);
        tree_row(row, rect.x, list_y + y, rect.width, &segs, bg)?;
        if selected && active && cursor.is_none() {
            cursor = Some((
                rect.x + name_col.min(rect.width.saturating_sub(1)),
                list_y + y,
            ));
        }
    }
    Ok(cursor)
}

/// Renders the outline/symbol sidebar: one row per symbol, indented by
/// nesting depth, prefixed with a collapse marker (for symbols that have
/// children) and its kind.
fn draw_outline_pane(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    outline: &crate::outline::Outline,
    rect: Rect,
    active: bool,
) -> io::Result<Option<(usize, usize)>> {
    let mut cursor = None;
    // `/` being typed: its prompt takes the pane's last row.
    let prompt_row = outline
        .search_input
        .as_ref()
        .filter(|_| rect.height > 1)
        .map(|q| (rect.height - 1, q));
    // Matches of the current query, highlighted like buffer search.
    let search = Some(outline.active_query())
        .filter(|q| !q.is_empty() && (ed.hl_search || outline.search_input.is_some()))
        .and_then(|q| {
            crate::outline::search_regex(q, ed.config.ignorecase, ed.config.smartcase).ok()
        });
    for y in 0..rect.height {
        let Some(row) = frame.get_mut(rect.y + y) else {
            continue;
        };
        if let Some((py, query)) = prompt_row.filter(|(py, _)| *py == y) {
            let prefix = if outline.search_forward { '/' } else { '?' };
            let line = format!("{prefix}{query}");
            if active {
                cursor = Some((
                    rect.x + line.width().min(rect.width.saturating_sub(1)),
                    rect.y + py,
                ));
            }
            queue!(
                row,
                MoveTo(rect.x as u16, (rect.y + y) as u16),
                ResetColor,
                Print(pad(&line, rect.width))
            )?;
            continue;
        }
        let node_idx = outline.top + y;
        let mut lead = 0;
        let text = match outline.nodes.get(node_idx) {
            Some(n) => {
                let marker = if !outline.has_children(n) {
                    "  "
                } else if outline.collapsed.contains(&(n.name.clone(), n.line)) {
                    "▸ "
                } else {
                    "▾ "
                };
                let indent = "  ".repeat(n.depth);
                lead = indent.len() + marker.len();
                format!("{indent}{marker}{} {}", n.kind, n.name)
            }
            None => String::new(),
        };
        // Byte ranges of `text` the query matches (in `kind name`, after
        // the indent and marker).
        let hits: Vec<(usize, usize)> = match (&search, text.get(lead..)) {
            (Some(re), Some(body)) if !body.is_empty() => re
                .find_iter(body)
                .filter_map(Result::ok)
                .filter(|m| m.end() > m.start())
                .map(|m| (lead + m.start(), lead + m.end()))
                .collect(),
            _ => Vec::new(),
        };
        let kind_color = outline.nodes.get(node_idx).map(|n| {
            let class = match n.kind {
                "fn" | "method" | "constructor" => crate::syntax::HlClass::Keyword,
                "struct" | "class" | "interface" | "enum" | "trait" | "type" => {
                    crate::syntax::HlClass::String
                }
                "var" | "const" | "field" | "property" => crate::syntax::HlClass::Number,
                _ => crate::syntax::HlClass::Comment,
            };
            ed.theme.syntax(class)
        });
        // Highlighted independent of pane focus: follow-cursor (see
        // `Editor::ensure_outline_follow`) tracks the buffer's cursor while
        // the buffer pane, not the sidebar, has focus, and the highlight is
        // the whole point of that feature. The blinking terminal cursor
        // itself still only appears when this pane actually has focus.
        let selected = outline.cursor == node_idx;
        if selected {
            if active {
                cursor = Some((rect.x + 1, rect.y + y));
            }
            queue!(
                row,
                MoveTo(rect.x as u16, (rect.y + y) as u16),
                SetForegroundColor(kind_color.unwrap_or(Color::Reset)),
                SetAttribute(Attribute::Reverse),
                Print(pad(&text, rect.width)),
                SetAttribute(Attribute::NoReverse),
                ResetColor
            )?;
        } else if hits.is_empty() {
            queue!(
                row,
                MoveTo(rect.x as u16, (rect.y + y) as u16),
                SetForegroundColor(kind_color.unwrap_or(Color::Reset)),
                Print(pad(&text, rect.width))
            )?;
            queue!(row, ResetColor)?;
        } else {
            // Draw the row in pieces so each match gets the search colors.
            let padded = pad(&text, rect.width);
            queue!(row, MoveTo(rect.x as u16, (rect.y + y) as u16))?;
            let mut at = 0;
            for (a, z) in hits.iter().copied().filter(|(a, _)| *a < padded.len()) {
                let z = z.min(padded.len());
                if !padded.is_char_boundary(a) || !padded.is_char_boundary(z) || a < at {
                    continue;
                }
                queue!(
                    row,
                    SetForegroundColor(kind_color.unwrap_or(Color::Reset)),
                    Print(&padded[at..a]),
                    SetBackgroundColor(fixed_bg(ed.theme.search_bg)),
                    SetForegroundColor(contrast_on(ed.theme.search_bg)),
                    Print(&padded[a..z]),
                    ResetColor
                )?;
                at = z;
            }
            queue!(
                row,
                SetForegroundColor(kind_color.unwrap_or(Color::Reset)),
                Print(&padded[at..]),
                ResetColor
            )?;
        }
    }
    Ok(cursor)
}

/// Renders the quickfix window (`crate::quickfix_pane`): a header with the
/// list's title and position, then one row per entry as Vim shows them
/// (`path|line col N| text`). The current entry is reversed while the pane
/// has focus and tinted otherwise, so `:cnext` from the code shows where
/// it is.
fn draw_quickfix_pane(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    rect: Rect,
    active: bool,
) -> io::Result<Option<(usize, usize)>> {
    use crate::quickfix_pane::{row_parts, HEADER_ROWS};
    let list = ed.quickfix.as_ref();
    let entries = list.map_or(&[][..], |r| r.entries.as_slice());
    let current = list.map_or(0, |r| r.cursor);
    let header = match list {
        Some(r) if !entries.is_empty() => format!(
            " Quickfix · {} · {}/{}",
            r.title,
            current + 1,
            entries.len()
        ),
        _ => " Quickfix · empty — :vimgrep, :make or Ctrl-Q fill it".to_string(),
    };
    plain_row(
        frame,
        rect.y,
        rect.x,
        rect.width,
        &header,
        if active {
            ed.theme.statusline_active_bg
        } else {
            ed.theme.statusline_inactive_bg
        },
    )?;
    let mut cursor = None;
    for y in HEADER_ROWS..rect.height {
        let Some(row) = frame.get_mut(rect.y + y) else {
            continue;
        };
        let idx = ed.qf_pane.top + y - HEADER_ROWS;
        queue!(row, MoveTo(rect.x as u16, (rect.y + y) as u16))?;
        let Some(entry) = entries.get(idx) else {
            queue!(row, Print(" ".repeat(rect.width)))?;
            continue;
        };
        let (location, text) = row_parts(entry, &ed.project_root);
        let location = clip(&location, rect.width);
        let used = UnicodeWidthStr::width(location.as_str());
        let rest = pad(&format!(" {text}"), rect.width.saturating_sub(used));
        if idx == current {
            if active {
                cursor = Some((rect.x, rect.y + y));
            }
            let bg = fixed_bg(ed.theme.selection_bg);
            queue!(
                row,
                SetBackgroundColor(bg),
                SetForegroundColor(ed.theme.accent),
                Print(&location),
                SetForegroundColor(ed.theme.fg),
                Print(&rest),
                ResetColor
            )?;
        } else {
            queue!(
                row,
                SetForegroundColor(ed.theme.accent),
                Print(&location),
                SetForegroundColor(ed.theme.fg),
                Print(&rest),
                ResetColor
            )?;
        }
    }
    Ok(cursor)
}

/// Renders the review screen's table of contents (`crate::review_toc`): a
/// header with the review and its totals, one row per changed file, and a
/// key hint. The cursor row is reversed while the pane has focus, tinted
/// otherwise.
fn draw_review_toc_pane(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    toc: &crate::review_toc::ReviewToc,
    rect: Rect,
    active: bool,
) -> io::Result<Option<(usize, usize)>> {
    use crate::review_toc::Role;
    let layout = toc.layout(rect.width, rect.height);
    // Open comments per file, when the active review is this screen's.
    let mut comments: std::collections::HashMap<&std::path::Path, usize> =
        std::collections::HashMap::new();
    if let Some(v) = ed.reviews.view().filter(|_| ed.reviews.root == toc.root) {
        for c in v.comments.iter().filter(|c| c.is_open()) {
            *comments.entry(c.file.as_path()).or_default() += 1;
        }
    }
    let color = |role: Role| -> Color {
        match role {
            Role::Badge => contrast_on(ed.theme.accent),
            Role::Title | Role::Current | Role::Comment => ed.theme.accent,
            Role::Muted | Role::Rule => ed.theme.muted,
            Role::Text => ed.theme.fg,
            Role::Added => ed.theme.git_add,
            Role::Removed => ed.theme.git_delete,
            Role::Viewed => ed.theme.success,
            Role::Status('A') => ed.theme.git_add,
            Role::Status('D') => ed.theme.git_delete,
            Role::Status('R' | 'C') => ed.theme.accent,
            Role::Status(_) => ed.theme.git_change,
        }
    };
    let mut cursor = None;
    let footer_y = layout.footer.as_ref().map(|_| rect.height - 1);
    for y in 0..rect.height {
        let Some(row) = frame.get_mut(rect.y + y) else {
            continue;
        };
        let file = y
            .checked_sub(layout.header.len())
            .filter(|r| *r < layout.body)
            .map(|r| toc.top + r)
            .filter(|i| *i < toc.files.len());
        let segments = if let Some(seg) = layout.header.get(y) {
            seg.clone()
        } else if footer_y == Some(y) {
            layout.footer.clone().unwrap_or_default()
        } else if let Some(i) = file {
            let n = comments
                .get(toc.files[i].path.as_path())
                .copied()
                .unwrap_or(0);
            // Across a wide top/bottom pane, keep each row's counts near its
            // path instead of at the far edge.
            let width = if toc.side.vertical() {
                rect.width
            } else {
                rect.width.min(80)
            };
            toc.file_row(i, width, n)
        } else if y == layout.header.len() && toc.files.is_empty() {
            vec![(" No changes yet".to_string(), Role::Muted)]
        } else {
            Vec::new()
        };
        let selected = file.is_some_and(|i| i == toc.cursor);
        queue!(row, MoveTo(rect.x as u16, (rect.y + y) as u16))?;
        if selected && active {
            cursor = Some((rect.x + 1, rect.y + y));
            queue!(row, SetAttribute(Attribute::Reverse))?;
        } else if selected {
            queue!(row, SetBackgroundColor(ed.theme.cursorline_bg))?;
        }
        let mut used = 0;
        for (text, role) in segments {
            if used >= rect.width {
                break;
            }
            let shown = clip(&text, rect.width - used);
            used += shown.width();
            if role == Role::Badge {
                queue!(row, SetBackgroundColor(ed.theme.accent))?;
            }
            if matches!(role, Role::Title | Role::Badge) {
                queue!(row, SetAttribute(Attribute::Bold))?;
            }
            queue!(row, SetForegroundColor(color(role)), Print(shown))?;
            if matches!(role, Role::Title | Role::Badge) {
                queue!(row, SetAttribute(Attribute::NormalIntensity))?;
            }
            if role == Role::Badge {
                if selected && !active {
                    queue!(row, SetBackgroundColor(ed.theme.cursorline_bg))?;
                } else {
                    queue!(row, SetBackgroundColor(Color::Reset))?;
                }
            }
        }
        queue!(
            row,
            Print(" ".repeat(rect.width.saturating_sub(used))),
            ResetColor,
            SetAttribute(Attribute::Reset)
        )?;
    }
    Ok(cursor)
}

fn vt100_color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::AnsiValue(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb { r, g, b },
    }
}

/// The part of a terminal pane's rect its program draws into: all of it,
/// less the last row for the pane's statusline (unless zen or a global
/// statusline hides per-pane statuslines, or the pane is one row tall).
/// The PTY is sized to this, so programs never draw under the statusline.
pub(crate) fn terminal_body_rect(ed: &Editor, r: Rect) -> Rect {
    if ed.zen || ed.config.global_statusline || r.height < 2 {
        r
    } else {
        Rect {
            height: r.height - 1,
            ..r
        }
    }
}

/// Statusline for a terminal pane: mode, the session's name, whether the
/// program exited, and, when scrolled into history, how far and how to get
/// back.
pub(crate) fn terminal_statusline_label(
    ed: &Editor,
    pty: &crate::pty::PtySession,
    width: usize,
    active: bool,
) -> String {
    let mode = if active { ed.mode.label() } else { "TERM" };
    let name = pty.display_name();
    let status = match pty.exit_status() {
        Some(Some(code)) => format!(" · exited ({code})"),
        Some(None) => " · exited".to_string(),
        None => String::new(),
    };
    let offset = pty.scroll_offset();
    let right = if offset > 0 {
        let total = pty.scrollback_len();
        format!(
            "↑ {offset}/{total} lines back · {} ",
            if active && ed.mode == Mode::Terminal {
                "type to return"
            } else {
                "G returns"
            }
        )
    } else if active && ed.terminal_literal_next {
        "next key is literal ".to_string()
    } else if active && ed.mode == Mode::Terminal {
        "Esc normal · Ctrl-\\ literal key ".to_string()
    } else if active {
        "i type · Ctrl-u/d scroll · / search ".to_string()
    } else {
        String::new()
    };
    let left = format!(" {mode} {name}{status}");
    // A narrow pane drops the key hint before the session's name.
    let right = if left.width() + right.width() > width {
        String::new()
    } else {
        right
    };
    let left = clip(&left, width.saturating_sub(right.width()));
    let gap = width.saturating_sub(left.width() + right.width());
    format!("{left}{}{right}", " ".repeat(gap))
}

/// Renders an embedded PTY's current screen into `rect`, returning the
/// pane-relative cursor position if the terminal's own cursor is visible.
/// Colors/bold/underline/inverse come straight from `vt100`'s parsed
/// attributes; this is a real terminal emulator's output, not a guess.
fn draw_terminal_pane(
    frame: &mut [Vec<u8>],
    pty: &crate::pty::PtySession,
    rect: Rect,
    hover: Option<(&[crate::termlinks::Segment], Color)>,
    selection: Option<(crate::termselect::Span, Color)>,
) -> io::Result<Option<(usize, usize)>> {
    let hovered = |y: usize, x: usize| {
        hover.and_then(|(segments, color)| {
            segments
                .iter()
                .any(|s| s.row == y as isize && (s.start as usize..s.end as usize).contains(&x))
                .then_some(color)
        })
    };
    let mut cursor = None;
    pty.with_screen(|screen| -> io::Result<()> {
        let (rows, cols) = screen.size();
        let limit = rect.width.min(cols as usize);
        for y in 0..rect.height.min(rows as usize) {
            if let Some(row) = frame.get_mut(rect.y + y) {
                queue!(row, MoveTo(rect.x as u16, (rect.y + y) as u16))?;
                for x in 0..limit {
                    let Some(cell) = screen.cell(y as u16, x as u16) else {
                        queue!(row, Print(" "))?;
                        continue;
                    };
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    if cell.is_wide() && x + 1 >= limit {
                        // A double-width glyph at the last column would spill
                        // past the pane into the divider / neighbouring pane;
                        // blank it instead.
                        queue!(row, Print(" "))?;
                        continue;
                    }
                    let text = if cell.contents().is_empty() {
                        " ".to_string()
                    } else {
                        cell.contents().to_string()
                    };
                    // A hovered link: accent colour, underlined.
                    let link = hovered(y, x);
                    let selected = selection
                        .filter(|(span, _)| {
                            crate::termselect::span_contains(*span, y as u16, x as u16)
                        })
                        .map(|(_, bg)| bg);
                    queue!(
                        row,
                        SetForegroundColor(link.unwrap_or_else(|| vt100_color(cell.fgcolor()))),
                        SetBackgroundColor(selected.unwrap_or_else(|| vt100_color(cell.bgcolor()))),
                        SetAttribute(if cell.bold() {
                            Attribute::Bold
                        } else if cell.dim() {
                            Attribute::Dim
                        } else {
                            Attribute::NormalIntensity
                        }),
                        SetAttribute(if cell.italic() {
                            Attribute::Italic
                        } else {
                            Attribute::NoItalic
                        }),
                        SetAttribute(if cell.underline() || link.is_some() {
                            Attribute::Underlined
                        } else {
                            Attribute::NoUnderline
                        }),
                        SetAttribute(if cell.inverse() && selected.is_none() {
                            Attribute::Reverse
                        } else {
                            Attribute::NoReverse
                        }),
                        Print(&text)
                    )?;
                }
                queue!(row, ResetColor, SetAttribute(Attribute::Reset))?;
            }
        }
        // Scrolled into history, the live cursor is not on screen.
        if !screen.hide_cursor() && screen.scrollback() == 0 {
            let (cy, cx) = screen.cursor_position();
            if (cy as usize) < rect.height && (cx as usize) < rect.width {
                cursor = Some((rect.x + cx as usize, rect.y + cy as usize));
            }
        }
        Ok(())
    })?;
    Ok(cursor)
}

fn draw_preview_pane(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    b: &Buffer,
    w: &Window,
    r: Rect,
    images: &mut Vec<crate::graphics::ImageRow>,
) -> io::Result<()> {
    if r.height == 0 || r.width == 0 {
        return Ok(());
    }
    let mut previews = ed.preview_panes.borrow_mut();
    if previews.len() > 128 {
        previews.clear();
    }
    let width = r.width.saturating_sub(2).max(1);
    let preview = previews
        .entry((b.id, width, w.preview_zoom))
        .or_insert_with(crate::markdown::Preview::new);
    let mut service = ed.mermaid.borrow_mut();
    let mut image_service = ed.markdown_images.borrow_mut();
    let context = ed.markdown_context(w.preview_zoom);
    // Descriptions are scratch buffers; resolve their relative assets from
    // the project root without assigning a save path to the buffer.
    let tour_document = ed
        .is_tour_description(b.id)
        .then(|| ed.project_root.join("tour-description.md"));
    let document = tour_document.as_deref().or(b.path.as_deref());
    if preview.needs_refresh(
        b.edit_seq,
        width,
        (service.revision, image_service.revision),
        context,
        document,
    ) {
        preview.refresh(
            &b.rope.to_string(),
            b.edit_seq,
            width,
            crate::markdown::Services {
                diagrams: &mut service,
                images: &mut image_service,
            },
            context,
            document,
        );
    } else {
        preview.touch(&mut service, &mut image_service);
    }
    paint_preview(
        frame,
        ed,
        preview,
        w.preview_scroll,
        w.preview_left,
        r,
        images,
    )?;
    if ed.is_tour_description(b.id) || ed.tour_visuals.preview_buffer == Some(b.id) {
        let active = ed.buf().id == b.id;
        let label = statusline_label(ed, b, w, r.width, active);
        selectable_row(
            frame,
            ed,
            r.y + r.height - 1,
            r.x,
            r.width,
            &label,
            if active {
                ed.theme.statusline_active_bg
            } else {
                ed.theme.statusline_inactive_bg
            },
        )
    } else {
        preview_footer(frame, ed, b, r, w.preview_zoom, preview.max_left(width) > 0)
    }
}

fn paint_preview(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    preview: &crate::markdown::Preview,
    scroll: usize,
    left: usize,
    r: Rect,
    images: &mut Vec<crate::graphics::ImageRow>,
) -> io::Result<()> {
    let width = r.width.saturating_sub(2).max(1).min(r.width);
    let scroll = scroll.min(preview.max_scroll(r.height.saturating_sub(1)));
    let left = left.min(preview.max_left(width));
    for row in 0..r.height.saturating_sub(1) {
        let y = r.y + row;
        let mut used = 0;
        queue!(frame[y], MoveTo(r.x as u16, y as u16))?;
        if r.width > 2 {
            queue!(frame[y], Print(" "))?;
            used = 1;
        }
        if let Some(line) = preview.lines.get(scroll + row) {
            let mut offset = if line.iter().any(|s| s.style.diagram) {
                left
            } else {
                0
            };
            for span in line {
                let room = (width + usize::from(r.width > 2)).saturating_sub(used);
                if let Some(cell) = span.style.image {
                    if offset < usize::from(cell.columns) && room > 0 {
                        images.push(cell);
                        used += crate::graphics::draw_row(&mut frame[y], cell, offset, room)?;
                    }
                    queue!(frame[y], ResetColor, SetAttribute(Attribute::Reset))?;
                    continue;
                }
                let text = preview_slice(&span.text, offset, room);
                offset = offset.saturating_sub(span.text.width());
                used += text.width();
                let color = if let Some(class) = span.style.syntax {
                    ed.theme.syntax(class)
                } else if span.style.heading > 0 {
                    ed.theme.accent
                } else if span.style.code_block || span.style.inline_code {
                    ed.theme.string
                } else if span.style.dim {
                    ed.theme.muted
                } else {
                    Color::Reset
                };
                queue!(frame[y], SetForegroundColor(color))?;
                if span.style.bold {
                    queue!(frame[y], SetAttribute(Attribute::Bold))?;
                }
                if span.style.italic {
                    queue!(frame[y], SetAttribute(Attribute::Italic))?;
                }
                if span.style.strike {
                    queue!(frame[y], SetAttribute(Attribute::CrossedOut))?;
                }
                queue!(
                    frame[y],
                    Print(text),
                    ResetColor,
                    SetAttribute(Attribute::Reset)
                )?;
            }
        }
        queue!(frame[y], Print(" ".repeat(r.width.saturating_sub(used))))?;
    }
    Ok(())
}

/// Crop fixed geometry in display cells without bisecting wide graphemes.
fn preview_slice(text: &str, left: usize, width: usize) -> String {
    let mut out = String::new();
    let mut cell = 0;
    for glyph in text.graphemes(true) {
        let end = cell + glyph.width();
        if cell >= left.saturating_add(width) {
            break;
        }
        if end > left {
            if cell < left || end > left.saturating_add(width) {
                out.push_str(
                    &" ".repeat(
                        end.min(left.saturating_add(width))
                            .saturating_sub(cell.max(left)),
                    ),
                );
            } else {
                out.push_str(glyph);
            }
        }
        cell = end;
    }
    out
}

fn preview_footer(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    b: &Buffer,
    r: Rect,
    zoom: u16,
    overflow: bool,
) -> io::Result<()> {
    selectable_row(
        frame,
        ed,
        r.y + r.height - 1,
        r.x,
        r.width,
        &format!(
            " PREVIEW · {}{}{}",
            b.path
                .as_ref()
                .and_then(|p| p.file_name())
                .unwrap_or_default()
                .to_string_lossy(),
            if zoom == 100 {
                String::new()
            } else {
                format!(" · {zoom}%")
            },
            if overflow { " · h/l pan" } else { "" }
        ),
        ed.theme.bar_bg,
    )?;
    Ok(())
}
fn draw_full_preview(
    frame: &mut [Vec<u8>],
    ed: &Editor,
    width: usize,
    height: usize,
    images: &mut Vec<crate::graphics::ImageRow>,
) -> io::Result<()> {
    if let Some(preview) = &ed.markdown_preview {
        preview.touch(
            &mut ed.mermaid.borrow_mut(),
            &mut ed.markdown_images.borrow_mut(),
        );
        let r = Rect {
            x: 0,
            y: 0,
            width,
            height: height.saturating_sub(1),
        };
        if r.height > 0 {
            paint_preview(frame, ed, preview, preview.scroll, preview.left, r, images)?;
            preview_footer(
                frame,
                ed,
                ed.buf(),
                r,
                preview.zoom,
                preview.max_left(width.saturating_sub(2).max(1)) > 0,
            )?;
        }
    }
    plain_row(
        frame,
        height - 1,
        0,
        width,
        "q/Esc close · j/k scroll · h/l pan · +/- zoom · 0 reset",
        Color::Reset,
    )
}
pub fn setup_terminal() -> io::Result<()> {
    crossterm::terminal::enable_raw_mode()?;
    if let Err(e) = execute!(
        io::stdout(),
        crossterm::terminal::EnterAlternateScreen,
        crossterm::event::EnableBracketedPaste,
        crossterm::event::EnableMouseCapture,
        crossterm::event::EnableFocusChange,
        Hide
    ) {
        let _ = crossterm::terminal::disable_raw_mode();
        return Err(e);
    }
    Ok(())
}
pub fn teardown_terminal() -> io::Result<()> {
    let result = execute!(
        io::stdout(),
        Show,
        crossterm::event::DisableMouseCapture,
        crossterm::event::DisableBracketedPaste,
        crossterm::event::DisableFocusChange,
        crossterm::terminal::LeaveAlternateScreen
    );
    let raw = crossterm::terminal::disable_raw_mode();
    result.and(raw)
}

/// Which part of the gutter a click landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GutterPart {
    /// The fold column (`:set foldcolumn`).
    Fold,
    /// Line numbers and signs.
    Line,
}

/// The pane, buffer line and gutter part under `(x, y)` when it is a
/// buffer pane's gutter. Same layout as `locate_click`.
pub fn gutter_at(
    ed: &Editor,
    cols: usize,
    rows: usize,
    x: usize,
    y: usize,
) -> Option<(usize, usize, GutterPart)> {
    if !matches!(ed.mode, Mode::Normal | Mode::Insert | Mode::Visual(_)) {
        return None;
    }
    let rects = ed.pane_rects(cols, rows);
    let (pane, rect) = rects
        .iter()
        .enumerate()
        .find(|(_, r)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)?;
    let w = if ed.windows.is_empty() {
        ed.capture_window()
    } else {
        ed.windows[pane].clone()
    };
    if w.preview || w.terminal.is_some() || w.file_tree || w.outline || w.review_toc || w.quickfix {
        return None;
    }
    let b = ed.buffers.iter().find(|b| b.id == w.buffer)?;
    let d = pane_dims(ed, b, *rect);
    if d.gw < 2 || x >= rect.x + d.gw {
        return None;
    }
    let row = y.checked_sub(rect.y + d.top_off)?;
    if row >= d.rows {
        return None;
    }
    let (display, _) = layout(ed, b, &w, d.width, d.rows);
    let line = display.get(row)?.line;
    // The fold column's cell, by the same arithmetic `draw_pane` uses.
    let comps = parse_statuscolumn(&ed.config.statuscolumn, ed.config.foldcolumn);
    let single = comps.iter().filter(|c| **c != GutterComp::Num).count();
    let num_width = d.gw.saturating_sub(1 + single);
    let mut cx = rect.x;
    let mut part = GutterPart::Line;
    for comp in &comps {
        let cw = if *comp == GutterComp::Num {
            num_width
        } else {
            1
        };
        if *comp == GutterComp::Fold && x >= cx && x < cx + cw {
            part = GutterPart::Fold;
        }
        cx += cw;
    }
    Some((pane, line, part))
}

/// The screen rect pane `pane`'s text is drawn in (no gutter, winbar,
/// minimap or statusline).
pub fn content_rect(ed: &Editor, cols: usize, rows: usize, pane: usize) -> Option<Rect> {
    let rect = *ed.pane_rects(cols, rows).get(pane)?;
    let w = if ed.windows.is_empty() {
        ed.capture_window()
    } else {
        ed.windows.get(pane)?.clone()
    };
    let b = ed.buffers.iter().find(|b| b.id == w.buffer)?;
    let d = pane_dims(ed, b, rect);
    Some(Rect {
        x: rect.x + d.gw,
        y: rect.y + d.top_off,
        width: d.width,
        height: d.rows,
    })
}

/// Maps a terminal cell (`x`, `y`, both 0-based) to the pane index, buffer
/// line and char column it displays, or `None` if it's outside any pane
/// (a border, the message line, or a non-editing mode like Results). Reuses
/// the exact layout `draw` uses, so a click always lands where the
/// character it's drawn on top of actually is.
pub fn locate_click(
    ed: &Editor,
    cols: usize,
    rows: usize,
    x: usize,
    y: usize,
) -> Option<(usize, usize, usize)> {
    if !matches!(ed.mode, Mode::Normal | Mode::Insert | Mode::Visual(_)) {
        return None;
    }
    let rects = ed.pane_rects(cols, rows);
    let (pane, rect) = rects
        .iter()
        .enumerate()
        .find(|(_, r)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)?;
    let w = if ed.windows.is_empty() {
        ed.capture_window()
    } else {
        ed.windows[pane].clone()
    };
    let b = ed.buffers.iter().find(|b| b.id == w.buffer)?;
    if w.preview {
        return (y < rect.y + rect.height.saturating_sub(1))
            .then_some((pane, w.cursor.0, w.cursor.1));
    }
    // Match draw_pane exactly (minimap, winbar, zen/global statusline)
    // so a click maps to the glyph actually under the pointer.
    let PaneDims {
        gw,
        width: pane_width,
        top_off,
        rows: content_rows,
        ..
    } = pane_dims(ed, b, *rect);
    let (display, _) = layout(ed, b, &w, pane_width, content_rows);
    let row_in_pane = y.checked_sub(rect.y + top_off)?;
    if row_in_pane >= content_rows {
        return None;
    }
    let Some(d) = display.get(row_in_pane) else {
        return Some((pane, b.line_count().saturating_sub(1), 0));
    };
    // A diagnostic line: its diagnostic's own position.
    if let Some(v) = &d.virt {
        return Some((pane, d.line, v.col));
    }
    // `x_off` is pane-relative but each glyph's `cell` is absolute within
    // the source line, so offset the click by the row's own start cell --
    // otherwise wrapped continuation rows and horizontally-scrolled nowrap
    // rows (w.left > 0) map clicks `d.start` columns too far left.
    let x_off = x.saturating_sub(rect.x + gw) + d.start;
    let mut col = d
        .glyphs
        .iter()
        .find(|g| x_off < g.cell + g.width)
        .map(|g| g.col);
    if col.is_none() {
        col = d.glyphs.last().map(|g| g.col + 1);
    }
    Some((pane, d.line, col.unwrap_or(0)))
}
#[cfg(test)]
mod tests {

    #[test]
    fn diagnostic_lines_draw_under_their_line_and_keep_the_cursor_on_text() {
        let mut ed = crate::editor::Editor::new(crate::config::Config::default());
        ed.config.winbar = false;
        let path = std::path::PathBuf::from("/tmp/vaayu-diaglines-test.rs");
        ed.buf_mut().path = Some(path.clone());
        let text = "fn main() {\n    let x = foo(bar);\n}";
        ed.buf_mut().insert_str_at(0, text);
        let diag = |col: usize, message: &str| crate::lsp::Diagnostic {
            line: 1,
            col,
            end_line: 1,
            end_col: col + 3,
            severity: crate::lsp::Severity::Error,
            message: message.into(),
            raw: serde_json::Value::Null,
        };
        ed.diagnostics
            .insert(path, vec![diag(12, "no foo"), diag(16, "no bar")]);
        ed.set_cursor(2, 0);
        let (cols, rows) = (60, 12);
        prepare_view(&mut ed, cols, rows);
        let rect = ed.pane_rects(cols, rows)[0];
        let dims = pane_dims(&ed, ed.buf(), rect);
        let lines = |ed: &Editor| {
            let (display, cursor) =
                layout(ed, ed.buf(), &ed.capture_window(), dims.width, dims.rows);
            let shown: Vec<String> = display
                .iter()
                .map(|d| match &d.virt {
                    Some(v) => v.segs.iter().map(|(s, _)| s.as_str()).collect(),
                    None => d.text.to_string(),
                })
                .collect();
            (shown, cursor)
        };
        // Off by default: the code only.
        assert_eq!(lines(&ed).0.len(), 3);
        ed.config.diagnostics_virtual_lines = true;
        let (shown, cursor) = lines(&ed);
        assert_eq!(
            shown,
            [
                "fn main() {",
                "    let x = foo(bar);",
                "            │   └──── Error: no bar",
                "            └──── Error: no foo",
                "}",
            ]
        );
        assert_eq!(
            cursor.map(|c| c.0),
            Some(4),
            "the cursor skips the diagnostic rows"
        );
        // Clicking a diagnostic row lands on its diagnostic.
        let y = rect.y + dims.top_off + 3;
        let x = rect.x + dims.gw + 20;
        assert_eq!(locate_click(&ed, cols, rows, x, y), Some((0, 1, 12)));
        let mut out = Vec::new();
        draw(
            &mut out,
            &ed,
            cols as u16,
            rows as u16,
            &mut FrameCache::new(),
        )
        .unwrap();
        assert!(String::from_utf8_lossy(&out).contains("└──── Error: no foo"));
    }

    #[test]
    fn wrap_detail_wraps_at_spaces_and_keeps_blank_lines() {
        let out = wrap_detail("alpha beta gamma delta\n\nPath:    /x", 12);
        assert_eq!(out, ["alpha beta", "  gamma", "  delta", "", "Path:    /x"]);
        assert_eq!(
            wrap_detail("abcdefghijklmnop", 8),
            ["abcdefgh", "  ijklmn", "  op"]
        );
    }

    use super::*;

    fn render_row(bg: Color) -> Vec<u8> {
        let mut rows = vec![Vec::new()];
        plain_row(&mut rows, 0, 0, 5, "hi", bg).unwrap();
        rows.into_iter().next().unwrap()
    }

    #[test]
    fn underline_color_uses_colon_sub_parameters() {
        // `58;5;N` would read as "slow blink" (5) on a terminal that skips 58.
        assert_eq!(sgr(UnderlineColor(Color::Yellow)), b"\x1b[58:5:11m");
        assert_eq!(
            sgr(UnderlineColor(Color::AnsiValue(203))),
            b"\x1b[58:5:203m"
        );
        assert_eq!(
            sgr(UnderlineColor(Color::Rgb { r: 1, g: 2, b: 3 })),
            b"\x1b[58:2::1:2:3m"
        );
        assert_eq!(sgr(UnderlineColor(Color::Reset)), b"\x1b[59m");
    }

    #[test]
    fn paint_base_repoints_default_colors_at_the_theme() {
        let bg = sgr(SetBackgroundColor(Color::Rgb { r: 1, g: 2, b: 3 }));
        let fg = sgr(SetForegroundColor(Color::Rgb { r: 4, g: 5, b: 6 }));
        // The sequences crossterm writes for the defaults paint_base matches.
        assert_eq!(sgr(ResetColor), b"\x1b[0m");
        assert_eq!(sgr(SetAttribute(Attribute::Reset)), b"\x1b[0m");
        assert_eq!(sgr(SetBackgroundColor(Color::Reset)), b"\x1b[49m");
        assert_eq!(sgr(SetForegroundColor(Color::Reset)), b"\x1b[39m");
        let mut row = Vec::new();
        queue!(
            row,
            SetBackgroundColor(Color::Reset),
            SetForegroundColor(Color::Reset),
            Print("a"),
            SetBackgroundColor(Color::DarkBlue),
            Print("b"),
            ResetColor,
            Print("c")
        )
        .unwrap();
        let mut out = Vec::new();
        paint_base(&row, &bg, &fg, &mut out);
        let mut want = Vec::new();
        want.extend_from_slice(&bg);
        want.extend_from_slice(&fg);
        want.extend_from_slice(b"a");
        want.extend_from_slice(&sgr(SetBackgroundColor(Color::DarkBlue)));
        want.extend_from_slice(b"b\x1b[0m");
        want.extend_from_slice(&bg);
        want.extend_from_slice(&fg);
        want.extend_from_slice(b"c");
        assert_eq!(out, want);
        // Text that merely looks like an escape is copied verbatim.
        let mut out = Vec::new();
        paint_base(b"[0m 49m \x1b[1m", &bg, &fg, &mut out);
        assert_eq!(out, b"[0m 49m \x1b[1m");
    }

    #[test]
    fn plain_row_leaves_the_default_foreground_alone_on_a_reset_background() {
        let mut parser = vt100::Parser::new(1, 5, 0);
        parser.process(&render_row(Color::Reset));
        let cell = parser.screen().cell(0, 0).unwrap();
        assert_eq!(cell.fgcolor(), vt100::Color::Default);
        assert_eq!(cell.bgcolor(), vt100::Color::Default);
    }

    #[test]
    fn plain_row_forces_a_contrasting_foreground_on_an_explicit_background() {
        for (bg, want_bg, want_fg) in [
            (Color::DarkCyan, (0, 128, 128), (255, 255, 255)),
            (
                Color::Rgb {
                    r: 139,
                    g: 187,
                    b: 153,
                },
                (139, 187, 153),
                (0, 0, 0),
            ),
        ] {
            let mut parser = vt100::Parser::new(1, 5, 0);
            parser.process(&render_row(bg));
            let cell = parser.screen().cell(0, 0).unwrap();
            assert_eq!(
                cell.bgcolor(),
                vt100::Color::Rgb(want_bg.0, want_bg.1, want_bg.2)
            );
            assert_eq!(
                cell.fgcolor(),
                vt100::Color::Rgb(want_fg.0, want_fg.1, want_fg.2)
            );
        }
    }

    #[test]
    fn pane_dims_reserve_winbar_row_and_minimap_strip() {
        // The geometry `prepare_view`/the scroll path use must match what
        // `draw_pane` renders: a winbar row and a minimap strip both shrink the
        // content region. (Regression: scroll math ignored both, so the cursor
        // could scroll off-screen.)
        let cfg = crate::config::Config {
            clipboard_unnamedplus: false,
            jk_escape: false,
            winbar: false,
            ..crate::config::Config::default()
        };
        let mut ed = Editor::new(cfg);
        ed.buf_mut().rope = ropey::Rope::from_str("hello\nworld\n");
        let r = crate::windows::Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 30,
        };
        let base = pane_dims(&ed, ed.buf(), r);
        assert_eq!(base.top_off, 0);
        assert_eq!(base.map_w, 0);

        ed.config.winbar = true;
        let wb = pane_dims(&ed, ed.buf(), r);
        assert_eq!(wb.top_off, 1);
        assert_eq!(wb.rows, base.rows - 1, "winbar reserves one content row");
        ed.config.winbar = false;

        ed.config.minimap = true;
        let mm = pane_dims(&ed, ed.buf(), r);
        assert_eq!(mm.map_w, ed.config.minimap_width);
        assert_eq!(
            mm.width,
            base.width - ed.config.minimap_width,
            "minimap narrows the content column"
        );
    }

    #[test]
    fn mouse_wheel_scrolling_at_eof_matches_a_fresh_frame() {
        use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};

        for (cols, rows) in [(80, 18), (118, 42)] {
            for (zen, global_statusline, winbar) in [
                (false, false, false),
                (false, false, true),
                (false, true, false),
                (false, true, true),
                (true, false, true),
                (true, true, false),
            ] {
                // The scroll-region fast path must also run below a winbar.
                let mut region_scrolled = false;
                let mut ed = Editor::new(crate::config::Config {
                    clipboard_unnamedplus: false,
                    jk_escape: false,
                    watch: false,
                    global_statusline,
                    winbar,
                    ..crate::config::Config::default()
                });
                let text: String = (1..=377).map(|i| format!("line {i:03}\n")).collect();
                ed.buf_mut().rope = ropey::Rope::from_str(&text);
                ed.buf_mut().mark_saved();
                ed.zen = zen;
                ed.set_cursor(363, 0);
                ed.buf_mut().top_line = 363 - rows / 2;
                let mut cache = FrameCache::new();
                let mut terminal = vt100::Parser::new(rows as u16, cols as u16, 0);

                for step in 0..=40 {
                    if step > 0 {
                        // Unmodelled rows such as EOF filler must repaint even
                        // when the viewport and their appearance change together.
                        if step == 7 {
                            ed.config.fillchars = "eob:·".into();
                        }
                        crate::mouse::handle(
                            &mut ed,
                            MouseEvent {
                                kind: if step <= 20 {
                                    MouseEventKind::ScrollDown
                                } else {
                                    MouseEventKind::ScrollUp
                                },
                                column: 10,
                                row: (rows - 3) as u16,
                                modifiers: KeyModifiers::NONE,
                            },
                        );
                    }
                    prepare_view(&mut ed, cols, rows);
                    let mut out = Vec::new();
                    draw(&mut out, &ed, cols as u16, rows as u16, &mut cache).unwrap();
                    let top = if winbar && !zen { 2 } else { 1 };
                    // DECSTBM: `ESC [ top ; bottom r`, as opposed to a
                    // cursor move (`... H`).
                    let text = String::from_utf8_lossy(&out);
                    let prefix = format!("\x1b[{top};");
                    region_scrolled |= text.match_indices(&prefix).any(|(at, _)| {
                        let rest = &text[at + prefix.len()..];
                        let digits = rest.chars().take_while(char::is_ascii_digit).count();
                        digits > 0 && rest[digits..].starts_with('r')
                    });
                    terminal.process(&out);

                    let mut fresh = vt100::Parser::new(rows as u16, cols as u16, 0);
                    out.clear();
                    draw(
                        &mut out,
                        &ed,
                        cols as u16,
                        rows as u16,
                        &mut FrameCache::new(),
                    )
                    .unwrap();
                    fresh.process(&out);
                    for y in 0..rows as u16 {
                        for x in 0..cols as u16 {
                            assert_eq!(
                                terminal.screen().cell(y, x),
                                fresh.screen().cell(y, x),
                                "{cols}x{rows}, zen={zen}, global_statusline={global_statusline}, \
                                 winbar={winbar}, step={step}, cell=({x}, {y})"
                            );
                        }
                    }
                    assert_eq!(
                        terminal.screen().cursor_position(),
                        fresh.screen().cursor_position()
                    );
                }
                assert!(
                    region_scrolled,
                    "{cols}x{rows}, zen={zen}, winbar={winbar}: no scroll region was used"
                );
            }
        }
    }

    fn tour_editor(description: &str) -> Editor {
        let mut ed = Editor::new(crate::config::Config {
            clipboard_unnamedplus: false,
            jk_escape: false,
            number: false,
            progress: false,
            watch: false,
            ..crate::config::Config::default()
        });
        ed.buf_mut().rope = ropey::Rope::from_str(&"source line\n".repeat(200));
        ed.active_tour = Some((
            crate::tour::Tour {
                title: "Scrolling".into(),
                steps: vec![crate::tour::TourStep {
                    file: String::new(),
                    line: 40,
                    end_line: None,
                    pattern: None,
                    description: description.into(),
                    vaayu: None,
                }],
            },
            0,
        ));
        ed.tour_goto(0);
        ed
    }

    #[test]
    fn tour_scrolling_keeps_the_cursor_inside_the_source_split() {
        for (cols, rows) in [(80, 14), (120, 24), (180, 50)] {
            for description in ["short", "one\ntwo\nthree\nfour\nfive\nsix"] {
                let mut ed = tour_editor(description);
                ed.config.winbar = true;
                prepare_view(&mut ed, cols, rows);
                for motion in ['j', 'k'] {
                    for _ in 0..rows + 3 {
                        let rects = ed.pane_rects(cols, rows);
                        let rect = rects[ed.active_window];
                        let dims = pane_dims(&ed, ed.buf(), rect);
                        let (_, cursor) =
                            layout(&ed, ed.buf(), &ed.capture_window(), dims.width, dims.rows);
                        let (y, _) = cursor.expect("tour cursor must remain visible");
                        assert!(rect.y + dims.top_off + y < rect.y + rect.height);
                        assert_eq!(ed.screen_rows, dims.rows);
                        ed.feed_key(crate::key::Key::Char(motion));
                        prepare_view(&mut ed, cols, rows);
                    }
                }
                assert_eq!(ed.cursor().0, 39);
            }
        }
    }

    #[test]
    fn tour_split_geometry_survives_focus_and_command_modes() {
        let mut ed = tour_editor("one\ntwo\nthree\nfour\nfive\nsix");
        ed.config.winbar = false;
        prepare_view(&mut ed, 120, 24);
        let source_rows = ed.screen_rows;
        let source_rect = ed.pane_rects(120, 24)[0];
        let explanation_rect = ed.pane_rects(120, 24)[1];
        assert!(locate_click(&ed, 120, 24, 3, source_rect.height - 2).is_some());
        assert!(locate_click(&ed, 120, 24, 3, source_rect.height).is_none());
        assert_eq!(
            locate_click(&ed, 120, 24, 3, explanation_rect.y).unwrap().0,
            1
        );

        ed.toggle_tour_explanation();
        prepare_view(&mut ed, 120, 24);
        assert_eq!(ed.screen_rows, explanation_rect.height - 1);
        ed.toggle_tour_explanation();
        prepare_view(&mut ed, 120, 24);
        assert_eq!(ed.screen_rows, source_rows);

        ed.pending.awaiting = Some(crate::normal::Awaiting::ZPrefix);
        prepare_view(&mut ed, 120, 24);
        assert_eq!(ed.screen_rows, source_rows);
        ed.pending.reset();
        ed.mode = Mode::Command(crate::mode::CommandKind::Ex);
        prepare_view(&mut ed, 120, 24);
        assert_eq!(ed.screen_rows, source_rows);
        ed.enter_normal();
        ed.tour_end();
        prepare_view(&mut ed, 120, 24);
        assert_eq!(ed.screen_rows, 22);
    }

    #[test]
    fn tour_split_handles_wrapping_and_tiny_terminals() {
        let mut ed = tour_editor(&"long description ".repeat(80));
        ed.config.winbar = true;
        for (cols, rows) in [(80, 14), (80, 5), (80, 7), (9, 14), (1, 2)] {
            prepare_view(&mut ed, cols, rows);
            let mut output = Vec::new();
            draw(
                &mut output,
                &ed,
                cols as u16,
                rows as u16,
                &mut FrameCache::new(),
            )
            .unwrap();
            let rect = ed.pane_rects(cols, rows)[ed.active_window];
            let dims = pane_dims(&ed, ed.buf(), rect);
            let (_, cursor) = layout(&ed, ed.buf(), &ed.capture_window(), dims.width, dims.rows);
            if dims.rows > 0 {
                assert!(cursor.is_some());
            } else {
                assert!(cursor.is_none());
            }
        }
    }

    #[test]
    fn parse_statuscolumn_orders_gutter_components() {
        use GutterComp::*;
        assert_eq!(parse_statuscolumn("", false), vec![Diag, Git, Num]);
        assert_eq!(parse_statuscolumn("", true), vec![Fold, Diag, Git, Num]);
        assert_eq!(
            parse_statuscolumn("num git diag", false),
            vec![Num, Git, Diag]
        );
        // `fold` is dropped when the foldcolumn is off (it owns no cell).
        assert_eq!(parse_statuscolumn("fold num", false), vec![Num]);
        assert_eq!(parse_statuscolumn("fold num", true), vec![Fold, Num]);
    }
    #[test]
    fn parse_fillchars_reads_eob_and_vert() {
        assert_eq!(parse_fillchars("eob: ,vert:┃"), (' ', '┃'));
        assert_eq!(parse_fillchars("vert:|"), ('~', '|'));
        assert_eq!(parse_fillchars(""), ('~', '│'));
    }
    #[test]
    fn contrast_on_picks_readable_text_for_a_swatch() {
        // Light chip -> black text; dark chip -> white text.
        assert_eq!(
            contrast_on(Color::Rgb {
                r: 255,
                g: 255,
                b: 0
            }),
            Color::Rgb { r: 0, g: 0, b: 0 },
            "yellow is bright, use black text"
        );
        assert_eq!(
            contrast_on(Color::Rgb { r: 0, g: 0, b: 255 }),
            Color::Rgb {
                r: 255,
                g: 255,
                b: 255
            },
            "blue is dark, use white text"
        );
        // Saturated red needs black text: white only reaches 4:1, despite
        // red having a low Rec. 601 luma (the previous selection heuristic).
        assert_eq!(
            contrast_on(Color::Rgb { r: 255, g: 0, b: 0 }),
            Color::Rgb { r: 0, g: 0, b: 0 }
        );
        assert_eq!(contrast_on(Color::Reset), Color::Reset);
    }

    #[test]
    fn dim_toward_blends_by_percentage_and_leaves_unresolvable_colors_alone() {
        let fg = Color::Rgb {
            r: 255,
            g: 200,
            b: 0,
        };
        let bg = Color::Rgb { r: 0, g: 0, b: 0 };
        assert_eq!(dim_toward(fg, bg, 0), fg, "0% is unchanged");
        assert_eq!(dim_toward(fg, bg, 100), bg, "100% is fully the background");
        assert_eq!(
            dim_toward(fg, bg, 50),
            Color::Rgb {
                r: 127,
                g: 100,
                b: 0
            },
            "50% is the midpoint"
        );
        // A percentage over 100 clamps rather than overshooting past bg.
        assert_eq!(dim_toward(fg, bg, 200), bg);
        // Reset can't be resolved to RGB to blend against -- left alone so
        // the caller's attribute-only fallback still applies.
        assert_eq!(dim_toward(fg, Color::Reset, 80), fg);
        assert_eq!(dim_toward(Color::Reset, bg, 80), Color::Reset);
    }

    #[test]
    fn highlight_pairs_meet_text_contrast_in_every_palette() {
        let luminance = |c| {
            let Color::Rgb { r, g, b } = c else {
                panic!("highlight must be true color: {c:?}")
            };
            let linear = |n: u8| {
                let n = f64::from(n) / 255.0;
                if n <= 0.04045 {
                    n / 12.92
                } else {
                    ((n + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        };
        let check = |bg| {
            let a = luminance(fixed_bg(bg));
            let b = luminance(contrast_on(bg));
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= 4.5, "{bg:?}: contrast {ratio}");
        };
        for n in 0..=255 {
            check(Color::AnsiValue(n));
        }
        for name in crate::theme::NAMES {
            let t = crate::theme::builtin(name).unwrap();
            for bg in [
                t.bar_bg,
                t.selection_bg,
                t.panel_bg,
                t.float_bg,
                t.statusline_active_bg,
                t.statusline_inactive_bg,
                t.search_bg,
                t.winbar_bg,
                t.sticky_bg,
                t.fold_bg,
                t.inccommand_bg,
                t.tour_bg,
                t.doc_highlight_bg,
                t.word_diff_bg,
                t.tree_cursor_bg,
            ] {
                check(bg);
            }
        }
    }
    #[test]
    fn parse_listchars_reads_tab_and_trail() {
        assert_eq!(parse_listchars("tab:▸·,trail:•"), ('▸', '·', '•'));
        // A single tab char sets both lead and fill.
        assert_eq!(parse_listchars("tab:>"), ('>', '>', '·'));
        // Missing keys fall back to defaults; unknown keys are ignored.
        assert_eq!(parse_listchars("eol:¬"), ('>', '-', '·'));
        assert_eq!(parse_listchars(""), ('>', '-', '·'));
    }
    #[test]
    fn cached_preview_source_reuses_content_while_the_files_mtime_is_unchanged() {
        let dir = std::env::temp_dir().join(format!(
            "vaayu-preview-cache-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\n").unwrap();
        let mtime = std::fs::metadata(&file).unwrap().modified().unwrap();

        let ed = crate::editor::Editor::new(crate::config::Config::default());
        let mut cache = FrameCache::new();
        assert_eq!(
            cached_preview_source(&ed, &mut cache, &file),
            vec!["one".to_string()]
        );

        // Overwrite the content but pin the mtime back to what it was --
        // the cache should still serve the old content rather than
        // re-reading a file whose stat says nothing changed.
        std::fs::write(&file, "two\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        assert_eq!(
            cached_preview_source(&ed, &mut cache, &file),
            vec!["one".to_string()],
            "an unchanged mtime should reuse the cached content"
        );

        // Now genuinely bump the mtime forward -- the cache must
        // invalidate and pick up the new content.
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(mtime + std::time::Duration::from_secs(2))
            .unwrap();
        assert_eq!(
            cached_preview_source(&ed, &mut cache, &file),
            vec!["two".to_string()],
            "a changed mtime should invalidate the cache"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cached_preview_source_always_reads_an_open_buffer_fresh() {
        // An open buffer's unsaved edits should show up immediately,
        // never served from a stale disk-backed cache entry -- even one
        // for the same path from before the buffer was opened.
        let dir = std::env::temp_dir().join(format!(
            "vaayu-preview-cache-buf-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("b.txt");
        std::fs::write(&file, "on disk\n").unwrap();

        let mut ed = crate::editor::Editor::new(crate::config::Config::default());
        let mut cache = FrameCache::new();
        assert_eq!(
            cached_preview_source(&ed, &mut cache, &file),
            vec!["on disk".to_string()]
        );

        ed.open_file(file.clone()).unwrap();
        ed.buf_mut().rope = ropey::Rope::from_str("unsaved edit\n");
        assert_eq!(
            cached_preview_source(&ed, &mut cache, &file),
            // ropey counts a trailing newline as an extra final empty line.
            vec!["unsaved edit".to_string(), String::new()],
            "an open buffer's live content should never be served from the disk cache"
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
