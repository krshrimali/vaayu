use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub review_command: Vec<String>,
    pub review_timeout_secs: u64,
    /// Instructions sent to the agent in every review packet. Empty uses the
    /// built-in instructions, which also describe the reply format.
    pub review_instructions: String,
    /// Name recorded on comments and replies. Empty uses `git config
    /// user.name`, then `$USER`.
    pub review_author: String,
    /// Comment text after the commented line: `"all"` (every open comment),
    /// `"cursor"` (only the cursor line) or `"off"`.
    pub review_virtual_text: String,
    /// Agent runs kept per review under `.vaayu/reviews/runs/`; older ones
    /// are removed when a new run starts.
    pub review_run_history: usize,
    /// Edge the review screen's table of contents (`:reviewstart`) opens
    /// at: `"left"`, `"right"`, `"top"` or `"bottom"`. `:reviewtoc` moves it.
    pub review_toc: String,
    /// How strongly the review screen's focus mode (`,rd`) dims the lines a
    /// change left alone, 0-100: the percentage its text blends toward the
    /// background, on top of the SGR "faint" attribute (which many
    /// terminals render as barely different from normal text, hence the
    /// blend). `:set reviewdim=N`. 0 keeps just the SGR attribute.
    pub review_dim_pct: u8,
    /// Named CLI used by AI prompts and code tours. Defaults to `claude`;
    /// `agent_commands` can override its executable path and arguments.
    pub ai_agent: String,
    /// Extra `:ai` / `,ca` prompt templates, listed after the built-in
    /// ones (`[[ai_prompts]]` tables with `label`, `instruction` and an
    /// optional `context`: `auto`, `file`, `selection`, `diff`, `buffers` or
    /// `none`). A template whose label matches a built-in replaces it.
    pub ai_prompts: Vec<AiPromptTemplate>,
    /// After `:ai` sends a prompt, focus the agent sidebar in Terminal mode
    /// so Enter submits it (default on).
    pub ai_focus_on_send: bool,
    /// Press Enter in the agent for you after `:ai` pastes a prompt
    /// (default off: you review the prompt and submit it yourself).
    pub ai_auto_submit: bool,
    /// Animate scrolling in terminal and agent panes (mouse wheel,
    /// `Ctrl-u`/`Ctrl-d`/`Ctrl-b`/`Ctrl-f`) over a few frames instead of
    /// jumping. Default on.
    pub smooth_scroll: bool,
    /// Where agent panes (`:ai`, `:aistart`, `:claude`, `:codex`,
    /// `:agent`) open: `"vertical"` (a split to the right, the default) or
    /// `"horizontal"` (a split below). `:vert`/`:hor` before the command
    /// override it once. Unknown values mean vertical.
    pub ai_split: String,
    /// `:claude`/`:codex`/`:agent <name>`: argv for each named long-lived
    /// agent terminal session. A name with no entry here falls back to
    /// running its own bare name as the command (so `:claude`/`:codex`
    /// work out of the box when those CLIs are already on `PATH`,
    /// without requiring any config at all); this map only exists for
    /// overriding that (a wrapper script, extra flags, a different
    /// binary name entirely).
    pub agent_commands: std::collections::BTreeMap<String, Vec<String>>,
    pub lsp: std::collections::BTreeMap<String, LspServer>,
    pub leader: String,
    pub tabstop: usize,
    pub shiftwidth: usize,
    pub expandtab: bool,
    /// When on (the default), a new line opened by Enter/`o`/`O` after a line
    /// ending in an opening bracket (`{`/`(`/`[`) gains one extra indent
    /// level. When off, the new line only copies the source line's indent.
    pub smartindent: bool,
    /// Automatically highlight other occurrences of the symbol under the
    /// cursor (LSP `documentHighlight`) once it rests for `updatetime_ms`.
    /// Default on; silently does nothing without a capable language server.
    pub illuminate: bool,
    /// Idle time (ms) the cursor must rest before the `CursorHold` event
    /// fires (and, if enabled, illuminate requests document highlights).
    pub updatetime_ms: u64,
    /// Column width used by the `gq`/`gw` reflow operator. 0 (the default,
    /// matching Vim's `textwidth=0`) falls back to 79 columns when reflowing.
    pub textwidth: usize,
    pub number: bool,
    pub relativenumber: bool,
    /// Tint the background of the line the cursor is on (Vim's `cursorline`).
    /// Only the active window's cursor line; default off.
    pub cursorline: bool,
    /// Draw a vertical ruler at this 1-based text column (Vim's
    /// `colorcolumn`). 0 (the default) disables it.
    pub colorcolumn: usize,
    /// Reveal tabs (`>`, `-`) and trailing whitespace (`·`) — Vim's `list`.
    /// Default off.
    pub list: bool,
    /// Glyphs used by `list`, Vim-style `tab:xy,trail:z` (x=tab lead, y=tab
    /// fill, z=trailing-space marker). Default `tab:>-,trail:·`.
    pub listchars: String,
    /// UI fill glyphs, Vim-style `eob:x,vert:y` (x=end-of-buffer marker,
    /// y=vertical split separator). Default `eob:~,vert:│`.
    pub fillchars: String,
    /// Gutter component order, space-separated from `fold`, `diag`, `git`,
    /// `num`. Empty (the default) uses the built-in `fold diag git num` order.
    pub statuscolumn: String,
    /// Colorize matching brackets `()[]{}` by nesting depth. Default off.
    pub rainbow: bool,
    /// Paint LSP `documentColor` literals as background swatch chips (their own
    /// RGB as the background, with a contrasting foreground) instead of only
    /// tinting the foreground. Needs document colors live (`,lC`). Default off.
    pub colorswatch: bool,
    /// Underline misspelled words inline (Vim's `spell`) and enable `]s`/`[s`
    /// navigation. Default off; needs a system/user dictionary.
    pub spell: bool,
    /// Mirror messages as transient toast notifications in the top-right
    /// corner (they fade after a few seconds). Default off.
    pub notifications: bool,
    /// Append every new message to a log file in the per-user state
    /// directory (`~/.local/state/vaayu/vaayu.log` on Linux); `:Log` shows
    /// every logged line. Default on; set false to opt out.
    pub persist_messages: bool,
    /// Rotate the message log once it grows past this many KB; 0 never rotates.
    pub log_max_kb: u64,
    /// Rotated message logs kept (`vaayu.log.1` .. `vaayu.log.N`).
    pub log_keep: usize,
    /// Show running jobs (LSP `$/progress`, grep, git, `:make`, formatting,
    /// the file scan) as a fading stack in the bottom-right corner. Default on.
    pub progress: bool,
    /// Markdown images and Mermaid preview: auto probes terminal graphics;
    /// unicode, kitty, or off select text, graphics, or source. Mermaid stays
    /// local; Markdown image URLs load over HTTP(S) in graphics mode.
    pub mermaid_preview: crate::mermaid::Mode,
    /// Watch the project for changes on disk (inotify/FSEvents): the file
    /// tree refreshes, the file index re-scans and open buffers autoread
    /// without polling. Default on; off falls back to polling.
    pub watch: bool,
    /// Reload an open buffer when its file changes on disk and it has no
    /// unsaved edits (a modified buffer is only flagged). Default on.
    pub autoread: bool,
    /// Pin the enclosing function/class declaration lines at the top of the
    /// pane when they've scrolled off (sticky scroll). Default off.
    pub sticky_scroll: bool,
    /// Show a compressed file overview in a strip on the right of the pane
    /// (a minimap), with the current viewport region highlighted. Default off.
    pub minimap: bool,
    /// Minimap strip width in cells, including its git lane and overview
    /// lane (4..=60). Default 14.
    pub minimap_width: usize,
    /// Source columns the minimap body spans; longer lines are cut off
    /// (VS Code `editor.minimap.maxColumn`). Default 120.
    pub minimap_max_column: usize,
    /// `"proportional"` (fixed density, scrolls with the editor), `"fit"`
    /// (shrink a tall file to fit) or `"fill"` (stretch or shrink to fill
    /// the pane height). VS Code `editor.minimap.size`. Default proportional.
    pub minimap_size: String,
    /// Draw Braille "characters" (4 lines per row) rather than half blocks
    /// (2 lines per row). VS Code `editor.minimap.renderCharacters`.
    /// Default on.
    pub minimap_render_characters: bool,
    /// `"always"` or `"mouseover"`: when the viewport slider is shown.
    /// VS Code `editor.minimap.showSlider`. Default always.
    pub minimap_show_slider: String,
    /// Show `MARK:` comments and `#region` markers as labels in the
    /// minimap. VS Code `showMarkSectionHeaders` /
    /// `showRegionSectionHeaders`. Default on.
    pub minimap_section_headers: bool,
    /// Preview an LSP rename's edits as a diff list and require `:renameapply`
    /// to commit, instead of applying the rename immediately. Default off.
    pub refactor_preview: bool,
    /// Show LSP hover docs when the mouse pointer rests on a word.
    /// `:set mousehover`. Default off.
    pub mouse_hover: bool,
    /// Show a winbar: a per-pane top row of clickable breadcrumbs, the file's
    /// folders, its name and (with a parsed tree) the enclosing declarations.
    /// Default on.
    pub winbar: bool,
    /// Use one global statusline at the bottom for the active window instead of
    /// a status line per split (Vim's `laststatus=3`). Default off.
    pub global_statusline: bool,
    /// File tree sidebar (`,e`): width in cells, which edge it's pinned to
    /// (`"left"` or `"right"`), whether to draw Nerd Font file icons
    /// (needs a patched font; `false` falls back to plain arrows), and
    /// whether it follows the current buffer, revealing its file.
    pub tree_width: usize,
    pub tree_position: String,
    pub tree_icons: bool,
    pub tree_follow: bool,
    /// Initial entry order in the file tree: `"name"` (default), `"type"`
    /// (extension), `"mtime"` (newest first) or `"size"` (largest first).
    /// `O` / `:treesort` change it for the session.
    pub tree_sort: String,
    /// Show a foldcolumn: a one-cell gutter marker (`+` closed fold, `-` open
    /// fold start) indicating where folds are. Default off.
    pub foldcolumn: bool,
    /// Run LSP formatting before writing the buffer (format-on-save). Default
    /// off; a bounded synchronous pump falls back to a plain save on timeout.
    pub format_on_save: bool,
    /// Highlight TODO/FIXME/HACK/XXX/NOTE/BUG/WARNING keywords inside comments
    /// with a distinct color. Default off.
    pub todo_highlight: bool,
    /// Inline ghost-text suggestions (Copilot-style) from buffer context, shown
    /// dimmed after the cursor and accepted with Tab. Default off.
    pub ghost_text: bool,
    /// Above this size (in KiB) a buffer enters "large-file mode": tree-sitter
    /// parsing, spell, TODO, and rainbow scans are skipped to stay responsive.
    /// 0 disables the cutoff (always full features). Default 5120 (5 MiB).
    pub large_file_kb: usize,
    /// Custom statusline format (Vim-like `%f %l %c %m %y %p %M %C`). `%C`
    /// expands to the enclosing-symbol breadcrumb. Empty (the default) uses
    /// the built-in `MODE name [+]` layout. The `line:col` ruler is always
    /// shown on the right.
    pub statusline: String,
    /// Colorscheme name (`default`, `mono`, `warm`, `cool`, `gruvbox`,
    /// `gruvbox-light`, `flexoki`, `flexoki-light`, `tokyonight`,
    /// `tokyonight-day`, `github-dark`, `github-light`). See `src/theme.rs`.
    pub colorscheme: String,
    /// CSS font-family stack for `vaayu --web`. Empty uses a built-in stack
    /// of common Nerd Fonts and monospace system fonts.
    pub web_font_family: String,
    /// Font size for `vaayu --web`, in CSS pixels.
    pub web_font_size: u16,
    /// Keep the terminal's own background instead of the colorscheme's
    /// (`:set transparent`). Only matters for schemes that paint one.
    pub transparent: bool,
    /// Overlay LSP semantic-token colors on top of tree-sitter highlighting.
    /// Default off; needs a server with `semanticTokensProvider`.
    pub semantic_tokens: bool,
    /// Remember each file's cursor position across sessions (stored per project
    /// in `.vaayu/shada.json`) and restore it when the file is reopened.
    /// Default on; VCS message files are always left at the top.
    pub restore_cursor: bool,
    pub scrolloff: usize,
    pub timeoutlen_ms: u64,
    /// Delay before the which-key prefix popup appears after a leader
    /// sequence like `,l` is typed with no continuation yet. Kept separate
    /// from `timeoutlen_ms`: unlike `jk` escape or ambiguous-motion
    /// timeouts, showing this popup never changes what a completed mapping
    /// does, so it can default independently.
    pub whichkey_delay_ms: u64,
    pub wrap: bool,
    /// The marker shown in the gutter of soft-wrapped continuation rows
    /// (Vim's `showbreak`). Empty -- the default -- shows nothing, so a
    /// wrapped line's continued rows have a blank gutter; set e.g. "↪" or
    /// "> " to mark them. Only applies when `wrap` is on.
    pub showbreak: String,
    pub swap_0_and_caret: bool,
    /// Ctrl-A selects the whole buffer in Normal, Visual and Insert mode, as
    /// in other editors. Set false for Vim's Ctrl-A: increment the number
    /// under the cursor in Normal mode, insert the last inserted text in
    /// Insert mode.
    pub ctrl_a_select_all: bool,
    /// Esc on the `:`/`/`/`?` command line goes to a Normal sub-mode for
    /// Vim editing of the line (a second Esc, or Ctrl-C, cancels). Set
    /// false for Vim's own behavior: Esc cancels at once.
    pub cmdline_esc_normal: bool,
    pub jk_escape: bool,
    pub ignorecase: bool,
    pub smartcase: bool,
    /// Mirrors `vim.opt.clipboard = "unnamedplus"`: the unnamed register
    /// reads/writes the system clipboard, same as explicit `"+`/`"*` always
    /// do. Set false to keep yanks purely internal, like plain Vim.
    pub clipboard_unnamedplus: bool,
    pub autopairs: bool,
    /// Disables the completion popup (both the buffer-word and LSP
    /// sources) entirely when false; `update_completion` becomes a no-op.
    /// Manual insertion still works fine -- this only stops the automatic
    /// as-you-type popup, matching an editor-wide "I find this
    /// distracting" preference rather than per-source tuning.
    pub completion_enabled: bool,
    /// How long the completion popup waits, after the triggering
    /// keystroke, before actually appearing -- `0` (the default) shows
    /// it instantly, matching this editor's existing behavior. The
    /// candidates are still computed immediately either way; this only
    /// gates when the popup is *painted*, the same render-time delay
    /// technique `whichkey_delay_ms` already uses, so raising it doesn't
    /// change what shows up, only how long a fast typist goes without
    /// the popup flashing in and out on every keystroke.
    pub completion_delay_ms: u64,
    /// Whether a line's real (non-gutter-marker) diagnostic message shows
    /// as virtual text after its own content, the current line only (to
    /// avoid cluttering every line with an error/warning tail). The
    /// gutter's E/W/I marker and the underline on the diagnostic's own
    /// range are unaffected by this -- only the extra text tail.
    pub diagnostics_virtual_text: bool,
    /// Draw every diagnostic as virtual lines under its own line, with a
    /// connector pointing at its column (lsp_lines.nvim). While on, the
    /// cursor line's `diagnostics_virtual_text` tail is not drawn, so the
    /// message isn't shown twice. `,le` or `:set [no]diagnosticlines`
    /// toggles it. Default off.
    pub diagnostics_virtual_lines: bool,
    /// Whether newly published diagnostics update what's shown while in
    /// Insert mode. `false` (the default, matching Neovim's own default)
    /// means new diagnostics are still recorded but the visible set
    /// doesn't change mid-typing -- it catches up the moment Insert
    /// mode ends -- so a fast typist isn't distracted by error
    /// underlines/messages flickering on every keystroke.
    pub diagnostics_update_in_insert: bool,
    /// On `:w`, remove trailing spaces/tabs from every line (opt-in).
    pub trim_trailing_whitespace: bool,
    /// On `:w`, ensure a non-empty buffer ends with exactly one `\n` (opt-in).
    pub insert_final_newline: bool,
    /// Declarative autocommands: run an Ex `command` when `event` fires on a
    /// buffer whose name matches the glob `pattern` (default `*`). Parsed from
    /// `[[autocmd]]` tables. See `event.rs` for the supported event names.
    pub autocmd: Vec<Autocmd>,
    /// User key remaps, parsed from `[[keymap]]` tables. See `keymap.rs`.
    pub keymap: Vec<KeymapCfg>,
    /// Conceal: replace regex matches with a single char (or hide them) on
    /// every line except the one the cursor is on. Toggled with `:set conceal`;
    /// the rules come from `[[conceal_rules]]` tables. Default off.
    pub conceal: bool,
    pub conceal_rules: Vec<ConcealRule>,
}

/// One `[[conceal_rules]]` entry: matches of `pattern` render as `cchar` (its
/// first character), or are hidden entirely when `cchar` is empty.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ConcealRule {
    pub pattern: String,
    pub cchar: String,
}

/// One `[[keymap]]` entry: remap `lhs` to `rhs` in the given `mode`(s).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct KeymapCfg {
    /// Any combination of `n` (normal), `i` (insert), `v` (visual).
    pub mode: String,
    pub lhs: String,
    pub rhs: String,
}

impl Default for KeymapCfg {
    fn default() -> Self {
        KeymapCfg {
            mode: "n".into(),
            lhs: String::new(),
            rhs: String::new(),
        }
    }
}

/// One `[[autocmd]]` entry from the config.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Autocmd {
    pub event: String,
    pub pattern: String,
    pub command: String,
}

impl Default for Autocmd {
    fn default() -> Self {
        Autocmd {
            event: String::new(),
            pattern: "*".into(),
            command: String::new(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            review_command: Vec::new(),
            review_timeout_secs: 300,
            review_instructions: String::new(),
            review_author: String::new(),
            review_virtual_text: "all".into(),
            review_run_history: 20,
            review_toc: "left".into(),
            review_dim_pct: 55,
            ai_agent: "claude".into(),
            ai_prompts: Vec::new(),
            ai_focus_on_send: true,
            ai_auto_submit: false,
            smooth_scroll: true,
            ai_split: "vertical".into(),
            agent_commands: Default::default(),
            lsp: Default::default(),
            leader: ",".to_string(),
            tabstop: 4,
            shiftwidth: 4,
            expandtab: true,
            smartindent: true,
            illuminate: true,
            updatetime_ms: 250,
            textwidth: 0,
            number: true,
            relativenumber: false,
            cursorline: false,
            colorcolumn: 0,
            list: false,
            listchars: "tab:>-,trail:·".to_string(),
            fillchars: "eob:~,vert:│".to_string(),
            statuscolumn: String::new(),
            rainbow: false,
            colorswatch: false,
            spell: false,
            notifications: false,
            persist_messages: true,
            log_max_kb: 1024,
            log_keep: 3,
            progress: true,
            mermaid_preview: crate::mermaid::Mode::Auto,
            watch: true,
            autoread: true,
            sticky_scroll: false,
            minimap: false,
            minimap_width: 14,
            minimap_max_column: 120,
            minimap_size: "proportional".to_string(),
            minimap_render_characters: true,
            minimap_show_slider: "always".to_string(),
            minimap_section_headers: true,
            refactor_preview: false,
            mouse_hover: false,
            winbar: true,
            global_statusline: false,
            tree_width: 32,
            tree_position: "left".to_string(),
            tree_icons: true,
            tree_follow: true,
            tree_sort: "name".to_string(),
            foldcolumn: false,
            format_on_save: false,
            todo_highlight: false,
            ghost_text: false,
            large_file_kb: 5120,
            statusline: String::new(),
            colorscheme: "default".to_string(),
            web_font_family: String::new(),
            web_font_size: 14,
            transparent: false,
            semantic_tokens: false,
            restore_cursor: true,
            scrolloff: 8,
            timeoutlen_ms: 300,
            whichkey_delay_ms: 500,
            wrap: true,
            showbreak: String::new(),
            swap_0_and_caret: true,
            ctrl_a_select_all: true,
            cmdline_esc_normal: true,
            jk_escape: true,
            ignorecase: true,
            smartcase: true,
            clipboard_unnamedplus: true,
            autopairs: true,
            completion_enabled: true,
            completion_delay_ms: 0,
            diagnostics_virtual_text: true,
            diagnostics_virtual_lines: false,
            diagnostics_update_in_insert: false,
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            autocmd: Vec::new(),
            keymap: Vec::new(),
            conceal: false,
            conceal_rules: Vec::new(),
        }
    }
}

impl Config {
    pub fn ai_agent(&self) -> &str {
        match self.ai_agent.trim() {
            "" => "claude",
            kind => kind,
        }
    }

    /// Whether agent panes open in a vertical split (`ai_split`).
    pub fn ai_split_vertical(&self) -> bool {
        !matches!(
            self.ai_split.trim().to_ascii_lowercase().as_str(),
            "horizontal" | "hor" | "h" | "hsplit" | "split" | "below"
        )
    }

    pub fn ai_agent_label(&self) -> &str {
        match self.ai_agent() {
            "claude" => "Claude",
            "codex" => "Codex",
            kind => kind,
        }
    }

    /// The user's config, or why it could not be used: a file that exists
    /// but does not parse is an error, so callers can say so instead of
    /// silently running on the defaults. No file at all is the defaults.
    pub fn load_checked() -> Result<Config, String> {
        let Some(path) = Self::config_path() else {
            return Ok(Config::default());
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Ok(Config::default());
        };
        match toml::from_str::<Config>(&text) {
            Ok(mut cfg) => {
                cfg.tabstop = cfg.tabstop.clamp(1, 32);
                cfg.shiftwidth = cfg.shiftwidth.clamp(1, 32);
                if cfg.leader.chars().count() != 1 {
                    cfg.leader = ",".into();
                }
                Ok(cfg)
            }
            Err(e) => {
                let line = e
                    .span()
                    .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
                Err(format!(
                    "config error in {}{}: {}",
                    path.display(),
                    line.map(|l| format!(" line {l}")).unwrap_or_default(),
                    e.message().trim()
                ))
            }
        }
    }

    fn config_path() -> Option<PathBuf> {
        let base = dirs::config_dir()?;
        Some(base.join("vaayu").join("config.toml"))
    }
}

/// A user-defined `:ai` prompt template (see `Config::ai_prompts`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AiPromptTemplate {
    pub label: String,
    pub instruction: String,
    /// What code goes with the instruction: `auto` (the selection, else the
    /// whole file), `file`, `selection`, `diff` (uncommitted changes to this
    /// file, unsaved edits included), `buffers` (every open file) or `none`.
    pub context: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LspServer {
    pub request_timeout_ms: u64,
    pub cmd: Vec<String>,
    pub filetypes: Vec<String>,
    pub root_markers: Vec<String>,
    pub settings: serde_json::Value,
    pub init_options: serde_json::Value,
    pub capabilities: serde_json::Value,
    pub env: std::collections::BTreeMap<String, String>,
    pub enabled: bool,
}
impl Default for LspServer {
    fn default() -> Self {
        Self {
            request_timeout_ms: 15000,
            cmd: Vec::new(),
            filetypes: Vec::new(),
            root_markers: vec![
                "Cargo.toml".into(),
                "pyproject.toml".into(),
                "package.json".into(),
                "go.mod".into(),
                ".git".into(),
            ],
            settings: serde_json::json!({}),
            init_options: serde_json::Value::Null,
            capabilities: serde_json::Value::Null,
            env: Default::default(),
            enabled: true,
        }
    }
}
