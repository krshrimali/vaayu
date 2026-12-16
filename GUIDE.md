# Vaayu user guide

Reviewed against `4f1b81d` on 2026-10-08. See [change coverage](CHANGELOG.md) for all changes since the prior broad refresh, [architecture](ARCHITECTURE.md) for implementation, and [configuration](CONFIGURATION.md) for every setting.

A modal terminal editor in Rust: Vim-style editing, project review notes,
language servers, searchable results, and Markdown preview in one compiled core.

## Build and run

```sh
cargo install --path . --locked
vaayu 'path/to/file'     # `vy` is an equivalent command
vaayu --help             # every option, first steps, files and examples
```

Install `ripgrep` for project file discovery and live grep, Git for Git features,
the GitHub CLI (`gh`, logged in) for the GitHub workspace, and the language
servers you configure. Clipboard integration uses `wl-copy` /
`wl-paste` or X11 tools; SSH copying can use OSC52.

## Browser editor

`vaayu --web [file]` runs Vaayu as a local web application and opens it in your default browser. `:web [file]` does the same from inside the terminal editor, which keeps running beside it. Either way you get a normal browser tab with no extension or install step, and no connection to anything but this machine.

It is one editor core with two displays, not a second implementation: panes, LSP, tree-sitter, Git, tours, tasks, notes, embedded terminals, agents, Markdown and Mermaid previews all run in the same code as the terminal, and your `config.toml` and keymaps apply unchanged.

| Flag | Effect |
| --- | --- |
| `--host ADDR` | Listen on this IP address, such as `0.0.0.0` for every network interface (default: `127.0.0.1`). Read the warning below first. |
| `--port N` | Listen on this port (default: first free from 7420). A busy port is an error. |
| `--no-open` | Print the link without starting a browser. |

**Sessions.** One project has one session. Running `vaayu --web other.rs` or `:web other.rs` again opens that file in the running session and shows its tab; a second session is not started. The editor lives on the server side, so reloading the tab, closing it, or losing the connection loses nothing: open the link again and you are back, unsaved text included. Opening the link in a second tab moves the session there, and the first tab offers to take it back. `:web` inside a browser session copies its link.

A session ends with `:q`/`:qa` in the tab, or Ctrl-C/SIGTERM in the terminal that runs `vaayu --web`. Sessions started by `:web` outlive that terminal. A session with no tab attached stops by itself after 30 minutes if nothing could be lost: no unsaved buffers or comments and no embedded terminals. If a signal ends a session with unsaved edits, they are offered on the next start through `:recover`.

**Keys.** Keys reach the editor as they do in a terminal, including `Ctrl-V`, `Ctrl-R`, `Ctrl-P`, `Ctrl-F` and `Ctrl-[`. Browsers do not let any page have a few of them:

| Instead of | Press | Or |
| --- | --- | --- |
| `Ctrl-W` | `Alt-W` | `F11` for page fullscreen; in Chromium browsers real `Ctrl-W`/`Ctrl-T`/`Ctrl-N` then work, and holding `Esc` exits |
| `Ctrl-T` | `Alt-T` | as above |
| `Ctrl-N` | `Alt-N` | as above |

The tab asks before closing, so a reflexive `Ctrl-W` costs a click, not your place. The browser keeps `Ctrl-+`/`Ctrl--`/`Ctrl-0` zoom (the grid re-fits), `F5`, `F12`, and `Ctrl-Shift-I`/`J`/`R`.

**Clipboard.** `"+y` (and everything else that copies) writes to the browser's clipboard, and also to the local tool when there is one. `Ctrl-Shift-V` or `Cmd-V` pastes through the browser. `"+p` reads the local clipboard tool; without one, as over a tunnel, it uses the last text copied from or pasted into this tab, or the live clipboard if you have granted the page clipboard access. `Shift`+drag selects text on the display as in a terminal and copies it on release; `Ctrl-Shift-C` copies that selection again.

**Display.** `web_font_family` and `web_font_size` set the font. Vaayu's file icons need a Nerd Font installed on the machine running the browser, as they do in a terminal; without one the page draws a plain folder or dot in the icon's colour rather than boxes. Line-drawing and block characters are drawn directly, so borders join under any font. Images and Mermaid diagrams show whenever `mermaid_preview = "auto"`, with no terminal-graphics requirement.

**Security and remote use.** By default the server binds only to `127.0.0.1` and refuses any request whose `Host` is not loopback or whose `Origin` is not its own, and every page and socket needs the session's random token, so another website or local user cannot reach a session that can run commands. The safest way to work on a remote machine is an SSH tunnel: run `vaayu --web --no-open` there, forward the port with `ssh -L 7420:127.0.0.1:7420 host`, and open the printed link locally. The link is the password: treat it like one. It is stored in `.vaayu/web.json`, readable only by you.

**Listening on the network.** `vaayu --web --host 0.0.0.0` makes the session reachable from other machines and prints a link for them. The `Origin` and token checks stay on, but the `Host` check is off, and the connection is plain HTTP: anyone who can watch the network can read the link and then read your files and run commands as you. Use it only on a network you trust. Browsers also treat a plain HTTP address other than `localhost` as insecure, so in those tabs copying from the editor does not reach your system clipboard and F11 cannot capture Ctrl-W. Pasting into the tab still works. If a session is already running for the project, quit it before asking for a different `--host`.

## Buffer close and theme selection

`,q` closes the current clean buffer while preserving its pane if another buffer exists; all panes showing that buffer move to its replacement. Closing the last buffer quits after unsaved-work checks. `:q` closes a pane or quits through the usual checks; `:bd!` explicitly discards a dirty buffer.

Bare `:colorscheme` opens a live theme picker: navigation previews colors, Enter applies, and `q`/Esc restores the original theme. `:colorscheme name` applies directly; Tab completes names. Runtime selection does not rewrite the config file.

## Private review comments

`,rc` on a line or Visual selection (or `,rf` for the whole file) opens a
comment below the code, ready to type, with the commented lines tinted. Press
Esc, then `:w` to save, `:wq` to save and close, or `:q!` to discard; `:q`
closes only the comment and never quits Vaayu. Empty drafts are never saved.

Saved comments show in the gutter (`●` open, `│` the rest of a range, `◌`
the code changed, `○` resolved) and as text after the line
(`:set reviewtext=all|cursor|off`); the status line counts the open comments
in the file and the minimap marks them. `]r`/`[r` jump between open comments
across files; `,rv` shows the thread on the line, `,rr` replies, `,rx`
resolves or reopens, and `,rm` re-anchors a comment to the cursor line or
Visual lines.

`,rl` / `:comments` lists the active review sorted by file and line. The
detail pane shows the thread, the code when commented and, if it changed,
the code there now. `o` cycles open → needs attention → resolved → all;
`e` edits, `r` replies, `R` resolves (saved at once), `d` deletes after a
`y`/`n` confirmation, `m` moves (then `,rm` on the new lines, or Esc to cancel), `A` sends the
selection to the review agent, and `s` lists reviews. `?` shows all keys.

A folder can hold any number of reviews. `:reviews` / `,rs` lists them:
Enter switches, `n` starts one, `r` renames, `c` closes or reopens and `D`
deletes after confirmation. `:reviewnew [--base REV] [title]`,
`:reviewswitch NAME`, `:reviewrename`, `:reviewclose`, `:reviewreopen` and
`:reviewbase REV` do the same from the command line; `:reviewfiles` lists
the files changed since the base with their comment counts. The first
comment in a folder starts a review named after the Git branch.

Comments are stored per review in `.vaayu/reviews/<id>.json` at the Git work
tree root (or the project folder outside Git), with owner-only permissions and
a Git ignore rule; source files are never modified. Every change is written
at once and merged under a file lock, so several editors can work in the same
review: each sees the others' comments within a second, and comment numbers
are never reused. Anchors follow unsaved edits and undo live; when a file
changes on disk, comments are re-found using the surrounding lines, and
anything ambiguous or changed is marked for a person to check. Unsaved
comments are recovered by `:recover`. Version-1 `.vaayu/comments.json` notes
are imported once into a review named "Imported comments". This is local
OS-account privacy, not encryption.

### Reviewing an agent's worktree

An agent can write its change in a Git worktree of its own and say what it is
for in a record at the main checkout's root:

```text
code-reviews/
    fix-parser/          a `git worktree add` of the repository
    fix-parser.json      {"title": ..., "description": ..., "base": "<sha>", ...}
```

The `review-worktree` Claude skill does both, and adds `/code-reviews/` to
`.git/info/exclude`. `:worktrees` (`,rW`) lists every worktree of the
repository: those with a record first, newest first, with their title, size
(`+42 −3 · 2 files`), branch and, in the detail pane, the description, base,
status, notes and last revision. A worktree without a record shows its
`git branch --edit-description` text if it has one. Enter makes the worktree
the project (like `:cd`) and opens the review screen.

`:reviewstart [REV]` opens the review screen anywhere in a Git work tree. The
base is REV, else the active review's base, else the worktree record's `base`,
else where the branch left `main`/`master` (or `origin/HEAD`), else `HEAD`, so
that only uncommitted work shows. It joins the open review with that base, or
starts one titled after the record, and pins a table of contents to the left
(`review_toc` picks another edge; `:reviewtoc left|right|top|bottom`, or `m`
in the pane, moves it; the divider drags). Each row shows the Git status, the
path, `+added −removed` and the file's open comments; untracked files count as
added, and binary ones show `bin`. Enter, `o` or a click opens the file in the
code pane at its first change; `p` opens it and stays in the list, `v` marks a
file viewed, `r` re-reads the list (it also refreshes on its own every few
seconds while open, so an agent's edits appear as you read).

In a file of the review, every line the change left alone is dimmed (SGR 2,
blended toward the background in the browser), the cursor line and the line
under the mouse pointer are lit, and so are the lines being selected or
commented on. The gutter signs, changed-word highlights and the removed-lines
note (`-2 lines: ...`) compare with the base rather than `HEAD`. `]c`/`[c`
step between those changes, `]F`/`[F` between files, and `:reviewhunk` (`,rh`)
lists the change at the cursor with its removed lines. A deleted file opens as
its content at the base. `:reviewfocus off` (`,rd`) undims; `:reviewmarks off` (`,rV`) hides the comment marks and highlights in the code; `:reviewstop`
closes the screen and keeps the review.

Comment as usual with `,rc`. `:reviewcopy` (`,ry`) then copies the open
comments, each with its place, the code it is on and its thread, under a short
instruction to address them and answer per comment number, ready to paste into
the agent. `:reviewcopy all` includes resolved comments.

### Reviewing a GitHub PR or a branch

`:pr [N]` (default: the current branch's PR) and `:branch <name>` give PRs
and branches the same worktree-isolated review `:worktrees` gives an agent's
change, without touching the current checkout: the first time, `:pr` creates
`code-reviews/pr-<N>/` and runs `gh pr checkout` *inside it* (never in the
main worktree), and `:branch` creates `code-reviews/branch-<name>/`, attaching
an existing local or `origin/<name>` branch or, if the branch exists nowhere
yet, creating it from `HEAD`. Either way vaayu writes the same kind of record
`:worktrees` already reads, switches into the worktree and opens the review
screen (`:reviewstart`) on it, so the files changed, comments, `,rc`,
`:reviewsplit` and the rest of the review screen above all work unchanged. A
repeat `:pr`/`:branch` for the same PR or branch reuses its worktree (and
re-runs `gh pr checkout` to pick up new commits) instead of making a second
one. Because the worktree is a real checkout, editing a file in it is an
ordinary edit, not a read-only preview.

`:prs [state] [key:value ...]` lists pull requests with `gh pr list`'s own
filter vocabulary (`author:`, `label:`, `assignee:`, `base:`,
`search:"..."`, `draft:true`, plus a bare `open`/`closed`/`merged`/`all`);
its first row, "✎ Refine filters…", reopens the command line with the
current filters to edit. Enter on a PR runs `:pr` on it.

`:branch` completes branch names on the command line (local and
`origin/*`, Tab/Ctrl-N as usual). `:reviewcommits` lists the commits since
the review's base -- GitHub's "Commits" tab -- Enter shows one with `git
show`. While a review is open, the minimap highlights lines changed since
the review's base (not just uncommitted ones), so a PR whose commits are
already committed still shows where the diff is.

## Personal task tracker

`:today` / `:taskview` opens today's editable task document; `:ystd`,
`:on YYYY-MM-DD`, and `:week` navigate other dates and the current
Monday–Sunday week. `:tasklist` browses every saved entry, including past and
future dates. Open tasks scheduled before today move into today's document at
startup and when opening the task views; completed tasks stay in their original
day. Running bare `:taskadd` or pressing `,tl` opens a task draft with an
integer Priority field (default 1), a Task field, and an optional multiline
Notes section. Use `:wq` to save it. Inline form:
`:taskadd [YYYY-MM-DD] [HH:MM] [--priority=N] text`; omitted priority is stored
as 1.
Use `:tasknote [YYYY-MM-DD] [HH:MM] text` to log an activity. Vaayu records
the local capture timestamp automatically, separate from an optional future
date/time. Task shortcuts: `,td` today, `,ty` yesterday, `,tw` this week,
`,tL` all entries, `,tl` or `,ta` open a task draft, `,tN` add a note, `,tO`
opens the date prompt, and `,tD` marks the task block under the cursor done.
The task list sorts higher priorities first. Press `?` to see its keymaps,
`D` to complete the current task, `O` to reopen it, or `dd` to delete the
current entry after confirming with `y` (yes) or `n` (no). These changes save
immediately and also work after sending the list to quickfix with Ctrl-Q.
`:tasknotes` or `,tn` opens the activity notes view. Notes attached to a task
appear in that task row's detail area and its editable day document.
Review comments attached to source files use `:comments` or `,rl`.
Tabs use `,u...` (`un`, `u]`, `u[`, `uq`) and tours use `,v...` (`vs`, `vn`,
`vp`, `ve`, `vo`, `vx`, `vc`, `vr` to restart, `vy` to copy the current step,
and `vY` to copy the full tour as JSON). During a tour, `K` toggles focus between
the lesson and source. Drag the divider with the mouse to resize split panes;
`,vm` switches the rendered lesson to raw scratch editing.
`]t`/`[t` navigate steps, `]q` ends, and `[q` restarts.
Day documents are editable structured TOML buffers
saved with `:w` or Ctrl-S, under the user's Vaayu data directory across
projects.

Task draft labels remain `Priority:`, `Task:`, and `Notes:`. `Priority:` must start the draft and contain an integer; the other labels accept leading whitespace and inline or following multiline content. `:w`, Ctrl-S, `:wq`, and `:x` save a draft and open its day view. `:taskdone` / `:taskclose` complete the task block containing the cursor in a day document.

The version-1 day schema contains `date`, `entries`, and per-entry `id`, `created_at`, `kind`, `status`, `priority`, optional `time`, `text`, optional `notes`, and optional `rollover_id`. Legacy entries without priority read as 1. Writes validate the document date against its filename, unique IDs, timestamp/time fields, and supported kind/status values. Locked, expected-snapshot atomic writes reject external changes and symlinks. Ordinary save hooks cannot bypass validation; day documents must be saved in place. List mutations reject conflicts with unsaved day buffers. Deletion rechecks its captured snapshot after confirmation. Overdue rollover retains a stable identity to avoid duplicates after interruption; it writes two files separately. Unsaved day documents are eligible for project recovery. See [task implementation](src/task_tracker.rs), [save handling](src/notes.rs), and [recovery](src/recovery.rs).

## Navigation and review

Tab shortcuts: `,un` opens a tab, `,u]` moves to the next tab, `,u[` moves to
the previous tab, and `,uq` closes the current tab. The last tab cannot be
closed. Existing Vim-style `gt` / `gT` navigation and `:tabnew`, `:tabnext`,
`:tabprevious`, and `:tabclose` commands remain available.

| Action | Binding / command |
| --- | --- |
| File picker / recent files / buffers | Ctrl-P / `,fr` / `,b` |
| File tree explorer (open / focus / close; `?` inside for keys) | `,e` |
| Tree: sort / floating preview / stage-unstage / restore from trash | `O` (`:treesort`) / `v` / `gs` `gu` / `U` (`:treetrash`) |
| Live grep | `,/` or `:grep pattern`; `,fw` searches the word under the cursor across the project |
| Reviewed project-wide search & replace (toggle matches, `R` applies, `U` undoes) | `,sr` / `:far`; `,sw` for the word under cursor |
| Run nearest test / file / suite / last (failures → quickfix, ✓/✗ gutter marks) | `,Tn` / `,Tf` / `,Ts` / `,Tl` (or `:test …`) |
| Convert current output to quickfix | **Ctrl-Q** |
| Quickfix window (toggle) / next / previous | `,cq` (or `:copen` / `:cclose`) / `:cn` / `:cp` |
| Quickfix window on the right / top / move it | `:vert copen [N]` / `:topleft copen [N]` / `Ctrl-W H` `J` `K` `L` in it |
| Quickfix full-screen (filter, preview, multi-select) | `F` in the quickfix window |
| List keymaps / search | `?` shows keys; `/`, `g?`, `n`, `N` search; `,f.` resumes the last search |
| Marks / jumplist | `ma`, `'a`, `` `a `` / Ctrl-O, Ctrl-I |
| Diagnostics / next / previous | `,ld` / `]d` / `[d` |
| Definition / references / outline sidebar / outline list | `gd` / `,lR` / `,lo` (also `,lO`) / `:outline` |
| Peek definition / type / implementation / references in a float | `gpd` / `gpt` / `gpi` / `gpr` (or `,pd` …) |
| Format / rename / code actions | `,lf` / `:rename name` / `,la` |
| Vertical / horizontal split | Ctrl-W v / Ctrl-W s or `,kv` / `,ks` |
| Focus left / down / up / right | Ctrl-W h / j / k / l (Ctrl can stay held for the direction) |
| Focus / close / only pane | Ctrl-W w / Ctrl-W c / Ctrl-W o |
| Side-by-side / full Markdown preview | `,ms` / `,mp` |
| Toggle soft wrap | `,ow` or `:set wrap` / `:set nowrap` |
| Git changes / blame / stage / unstage | `:gitdiff` / `:gitblame` / `:gitstage` / `:gitunstage` |
| GitHub PRs / current PR / diff / review threads / CI checks / issues | `,Gp` / `,Gv` / `,Gd` / `,Gr` / `,Gc` / `,Gi` (`:ghprs`, `:ghpr`, `:ghcheckout N`, …) |
| Recover interrupted-session drafts | `:recover` |
| Save / restore recursive pane layout | `:sessionsave` / `:sessionload` |
| Run / export agent review | `,ra` / `:reviewrun` / `A` in a list; `:reviewexport` |
| Agent output / past runs / cancellation | `:reviewresults` / `:reviewruns` / `:reviewcancel` |
| Reviews in this folder / next comment | `,rs` / `:reviews`; `]r` / `[r` |

Results share selection, clipboard export, location navigation and quickfix
conversion. Git staging lists saved-file hunks; Enter applies one hunk after
checking it still applies. The GitHub workspace (via `gh`) is read-first: PR
list and overview, checkout, diff, review threads and CI check logs (failed
steps first) and issues, each as a jumpable list. Formatting and language-server edits remain unsaved
and undoable. Recovery snapshots are written privately after an idle interval;
explicit saves remain essential.

## Lists, outline, and terminals

Results, including quickfix, have context-specific `?` help; `q`/Esc returns to the list. Search uses `/` or `g?`, with `n`/`N` repeats. Task lists use `D`, `O`, and confirmed `dd`; comments retain their own edit/delete/resolution commands. Quickfix keeps task identity and action metadata. Help and delete confirmation consume input before global leaders or Ctrl-Q. `Ctrl-W v` / `Ctrl-W s` open any list (`:gitlog`, a commit's diff, `:gitstatus`, grep results) as a read-only buffer in a vertical / horizontal split, where Vim's motions, `/`, Visual mode and yanks work; edits give E21. Enter on a line opens its entry in the other window, and a commit's diff opens there as another such buffer, colored like `git diff`. `q` closes it.

File-picker queries start in Insert submode. Esc leaves query entry; in Normal submode `j/k`, `gg/G`, Ctrl-D/U and PageDown/PageUp move the selection, `:` opens Ex, and leader mappings work. Another Esc dismisses the picker; `i` resumes query entry. Results query/filter fields also support Normal/Insert editing and leader commands outside text entry.

`,lo` / `,lO` toggles the persistent outline sidebar, initially 30% of the current pane width. It selects the enclosing symbol, follows the source cursor while source is focused, and supports hierarchy collapse/expand, kind filtering, hover, paging, `gg/G`, `0/^/$`, and Ctrl-Q export of visible nodes. `/` and `?` search the symbols as you type (Enter keeps the match, Esc goes back) and `n`/`N` repeat. `:outline` opens the transient symbol list. Focused tree and outline panes display a cursor on the selected row.

`:terminal` / `:term` opens `$SHELL` in a split. Esc leaves Terminal input mode for pane navigation; `i` returns, and closing stops its child. Each terminal pane has a statusline with its mode, name, exit status and scroll position. The mouse wheel scrolls its history (programs that ask for mouse reports get the wheel instead, and full-screen programs get arrow keys); in Normal mode `j`/`k`, Ctrl-E/Y, Ctrl-U/D, Ctrl-B/F, PageUp/PageDown, `gg` and `G` scroll it too, as do Shift-PageUp/PageDown while typing. Typing returns to the live screen. `/`, `?`, `v`, `V`, `y` or `:termcapture` open the whole output in a buffer for search, selection and yanking; the key carries over, so `yy`, `Y`, `3yy` or `yip` yank at once. Dragging over an agent pane (or a terminal whose program does not take the mouse) selects and copies to the clipboard; double-click copies a word, triple-click a line. In Terminal mode, Ctrl-\ sends the next key literally, so Esc, Ctrl-W and Ctrl-\ can reach the program; Alt, Shift/Alt+Enter (a newline in agent prompts), modified arrows and F-keys are forwarded. Clicking a terminal pane focuses it for typing; clicking elsewhere leaves it. In Normal mode, `Ctrl-\` opens a floating shell, and the same key hides/reopens that live session. `Ctrl-W` unfocuses the float; Esc/Ctrl-Q closes it and stops the child. Embedded terminal probe replies support interactive shell startup. Named agents use the separate detach/reattach workflow below.

Tours use ordinary source and explanation panes with pinned progress and navigation. Automatic layout uses a single focused pane at ≤16 rows, a horizontal split at ordinary sizes, and side by side panes at ≥140 columns and ≥24 rows. `:tourlayout auto|horizontal|vertical` sets the session preference; extremely short terminals always show the focused tour pane. Wrapped text, winbar/minimap/global-statusline geometry, independent cursors, and mouse divider resizing share the normal viewport code. Tour explanation edits are scratch state; they do not automatically rewrite the `.tour` JSON.

## Editing and display

Normal, Insert, character/line/block Visual, operators, motions, text objects,
registers, undo/redo, bounded macros, dot-repeat, regex search and substitution.
`%` jumps to a matching bracket, C comment boundary or conditional; `50%`
jumps halfway through the file. These motions work with operators and Visual
selections. Visual-block `p` replaces a rectangle with the register's text:
one characterwise line repeats down the selected rows, a block register keeps
its own height, and linewise text goes below the selection. `P` preserves the
source register and puts linewise text above the selection. Counts repeat the
inserted text; `.` repeats the rectangular replacement at the current cursor.
Bracketed paste inserts literal text. Saves use atomic replacement and detect
external changes. Quit checks unsaved buffers. A filesystem watcher (`watch`,
default on) reloads unmodified buffers changed on disk (`autoread`), flags
modified ones `[changed on disk]` instead of clobbering them, and keeps the
file tree and file-picker index current without polling.
Multiple cursors: `Ctrl-N` adds one at the next occurrence of the word (or the
Visual selection), Visual-block `Ctrl-N` makes a column of them, `,ma` puts one
on every occurrence and `,mj`/`,mk` add one below/above; Normal-mode commands
and Insert-mode typing then apply at every cursor as one undo step, and `Esc`
collapses them.

Tree-sitter highlights Rust, Python, JavaScript, TypeScript/TSX, Go, C, Bash,
JSON, TOML, YAML, Lua, Vim, CSS, HTML and Solidity. Markdown renders tables, nested lists, styles, links
and highlighted code fences. Markdown images (`![alt](path-or-url)`, including
reference-style images) render in terminals supporting Kitty Unicode placeholders.
Local paths resolve relative to the Markdown file; absolute paths, `file://`, HTTP,
and HTTPS URLs also work. PNG, JPEG, GIF (first frame), WebP, BMP, ICO, and SVG are
supported. Loading and decoding run in a background worker; local image changes
refresh automatically. Images fit the preview width and share `h/l`, `+/-`, and `0`
pan/zoom controls with diagrams. The `mermaid_preview` setting also controls image
graphics: `auto` detects support, `kitty` forces graphics, and `unicode`/`off` show
alt text and paths without fetching images. Missing or invalid images show a reason.
Images in tables use text fallback, and SVG embedded resources are not loaded.
The mouse wheel scrolls full previews and the split pane under the pointer in
three-line steps, without moving focus or the preview's source cursor.

Mermaid fences render themed graphical diagrams in terminals supporting Kitty
Unicode placeholders, with Unicode diagrams where supported elsewhere. Rendering
runs locally in a background worker, with cached results and source fallback for
unsupported or incomplete diagrams. In either preview, `h/l` pans wide diagrams,
`+/-` zooms graphical diagrams, and `0` resets zoom/pan. Set `mermaid_preview` to `auto` (default),
`unicode`, `kitty`, or `off`; auto uses Unicode in tmux/screen and WezTerm. Try
[the diagram gallery](examples/mermaid.md).

Display handles tabs, wide characters and
combining graphemes; horizontal motions and deletion respect grapheme boundaries,
and block operations use display columns. Cached rows avoid redrawing unchanged content.
Long-running jobs (LSP `$/progress`, grep, git, `:make`, test runs, formatting, the file
scan) show as a fidget-style stack in the bottom-right corner that fades out
when they finish (`progress = false` or `:set noprogress` to hide it).
`:colorscheme` switches between built-in themes -- the terminal-colored
`default`, `mono`, `warm`, `cool` and the true-color `gruvbox`, `flexoki` and
`tokyonight` palettes (each with a light variant: `gruvbox-light`,
`flexoki-light`, `tokyonight-day`), plus `github-dark` and `github-light`.
These palettes theme the background and every UI surface;
`transparent = true` (or `:set transparent`) keeps the terminal's own
background under them.

## Performance

Current measurements, exact commands, hardware, raw results, and historical comparisons are in [BENCHMARKS.md](BENCHMARKS.md). [TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md) explains the implementation choices and what the measurements establish.

## Configuration

Copy [config.example.toml](config.example.toml) to
`~/.config/vaayu/config.toml`. All fields are optional. Named LSP configurations
accept `cmd` argv, `filetypes`, `root_markers`, `env`, `init_options`, `settings`,
and capability overrides. Multiple servers can serve the same language.
Use `:configreload` to reload settings and restart servers. Requests have a
configurable `request_timeout_ms` deadline; `:lspcancel` cancels pending requests.
Completion resolution and common snippet placeholders, choices and linked
fields are supported. File resource edits support ordered create/rename/delete
of regular project files, with preflight checks and rollback on commit failure.

Set `statusline = "%M %f %C"` to include the enclosing-symbol breadcrumb in a
custom statusline. `%C` uses tree-sitter when the current file has a grammar,
and an already-open LSP outline otherwise. The right-side `line:column` ruler
remains visible.

Search supports pattern backreferences, lookarounds and Vim magic/case switches,
with bounded backtracking. Mixed recursive splits support up to 32 panes.
`:sessionsave` persists named-file pane layout and positions; `:sessionload`
restores them without discarding existing buffers.

AI prompts (`:ai` / `,ca`) and code tours (`:toursave` / `:tourexplain`) use
Claude by default. Choose Codex or another interactive CLI with `ai_agent`.
Set executable paths and arguments in `agent_commands`, or omit an entry to
launch that agent by name from `PATH`. For example, place these top-level
options before any TOML tables in `~/.config/vaayu/config.toml`:

```toml
ai_agent = "codex"
agent_commands = { codex = ["/absolute/path/to/codex"], custom = ["/absolute/path/to/agent", "--interactive"] }
```

Use `ai_agent = "custom"` to select the custom command. `:claude`, `:codex`,
and `:agent <name>` open or toggle a specific agent session independently of
this setting; every agent session opens as a right-hand sidebar. Prompts are
pasted into the selected CLI and the sidebar takes focus, so Enter submits
them (`ai_focus_on_send = false` keeps focus in the editor;
`ai_auto_submit = true` presses Enter for you).

`:ai` with no instruction opens a picker: Start/Focus, prompt templates
(including "Review changes", which sends this file's uncommitted diff) and,
while the agent runs, Restart and Stop. From Visual mode (`:'<,'>ai` or
`,ca`) templates send just the selection, character-exact for a
characterwise one. `:ai <instruction>` sends a free-form prompt; prefix it
with `--file`, `--selection`, `--diff`, `--buffers` (every open file) or
`--none` to choose the context. Add or replace templates with
`[[ai_prompts]]` (see [configuration](CONFIGURATION.md#ai-cli-selection)).
An agent that has exited shows `exited` on its statusline and in `:agents`;
the next `:ai`, `:claude`/`:codex`/`:agent` or `:agents` Enter starts a fresh
session. `:aistart`, `:aistop`, `:airestart` and `:agentstop <name>` manage
sessions directly.

For agent review, configure top-level `review_command` as an argv array.
`,ra` / `:reviewrun` (or `A` in a list) starts it in the repository root with a
version-2 JSON packet on stdin: the selected comments (or every open comment)
with their threads, the code when commented and the code there now, plus
`instructions` (`review_instructions` overrides the default). The agent
answers on stdout with JSON Lines such as
`{"comment": 3, "reply": "Renamed it", "resolve": true}`, which become agent
replies on comment #3 — resolving stays your decision, shown as `✓?` — and
`{"file": "src/a.rs", "line": 7, "message": "..."}` or `src/a.rs:7: message`
findings, which are jumpable (`c` turns one into a comment). Other output and
stderr are kept separately. The status line shows a running review; it can be
cancelled (`:reviewcancel`) and stops at `review_timeout_secs`, along with
anything it started. Each run's request, output and outcome are kept under
`.vaayu/reviews/runs/` (newest `review_run_history`); `:reviewresults` opens
the latest and `:reviewruns` the others. `:reviewexport` writes the packet
without running anything.

`:reviewpublish [N]` prepares the review's open comments as a GitHub review on
pull request N (default: the current branch's): comments on lines in the PR's
diff go inline, the rest into the summary. Enter on the first row posts it as
a pending review that you submit on GitHub. `:reviewimport [N]` turns a PR's
review threads into a new local review.

`:help` opens the [keymap guide](HELP.md). See [AUDIT.md](AUDIT.md) for the
re-audit, verified fixes and limitations, and [BENCHMARKS.md](BENCHMARKS.md) for
performance measurements. Vaayu implements a useful Vim subset; it is not a
complete Vim emulator or a Lua-plugin host.

## Code tours and visual explanations

`:tours` lists project `.tours/*.tour` JSON files with step counts, source availability, and resume state; Enter resumes the last visited tour when applicable, `r` starts over, `K` launches with the lesson focused, `e` edits the definition, `n` creates an AI draft, and `R` refreshes. Empty lists offer creation and a minimal editable example (`:tourexample`). Invalid and empty tours open for repair. `:tour name` starts at step one; `:tourresume name` resumes a named tour.
`]t` / `[t` move between steps, `K` switches between source and the editable
explanation split, `]q` ends, and `[q` restarts. A bare `:tour` resumes the last
visited step. `:tournew name`, followed by `:toursave`, asks the configured
agent to create a tour. Generated prompts include the authoring schema and
ask for visuals only when they help explain the step.

Each step accepts `file`, 1-based `line`, optional `endLine`, `pattern`, and
`description`. A unique exact `pattern` follows code when lines move; the
original range length moves with it. An optional `vaayu.context` matches text
on the immediately preceding line to disambiguate repeated patterns, and
`vaayu.endPattern` locates the ending line after changes inside a range.
Ambiguous anchors use the nearest authored location and report a warning;
unresolved or ambiguous annotation targets do not receive confident arrows.

Optional step-level `vaayu` fields add visual explanations:

- `title` and `takeaway` give the step a short heading and main lesson.
- `annotations` contains `{ "id", "label", "line", "pattern" }` objects,
  with optional `endLine`, `endPattern`, `context`, and `file` (defaults to the
  step's file). They draw numbered gutter markers, range backgrounds and
  inline arrow labels. The explanation includes their full labels.
- `connections` contains `{ "from", "to", "label" }`, referencing annotation
  IDs within the same step. Targets can live in other files.
- `diff` contains either `{ "kind": "snippets", "before", "after", "label" }`
  for explicitly labeled illustrative examples, or
  `{ "kind": "git", "base", "target", "label" }` for real comparisons.
  Prefer immutable commit hashes. Git `target` defaults to `"buffer"`, a
  snapshot including unsaved edits; an optional `file` overrides the step's
  path. Both diff types accept `context` (0–20 surrounding lines, default 3).

| Action | Binding / command |
| --- | --- |
| Show the step's unified diff | `,vd` / `:tourview diff` |
| Show its connections | `,vf` / `:tourview flow` |
| Restore the source view and cursor | `,vS` / `:tourview source` |
| Return from Diff / Flow without traversing source jump history | `Ctrl-O` |
| Next / previous highlight within this step | `]h` / `[h`, `,v]` / `,v[`, `:tourhnext` / `:tourhprev` |
| Toggle annotation arrows and extra highlights | `,vi` / `:tourindicators` |
| Toggle rendered Markdown / raw description | `,vm` / `:tourmarkdown [on\|off\|toggle]` |
| Jump to an annotation / connection target | `:tourjump id` / `:tourfollow 1` |
| Check paths, anchors, connections and comparison sources | `,vk` / `:tourcheck [name]` |

Descriptions start as rendered Markdown. `,vm` switches the same scratch pane
to rendered headings, bold/italic text, lists, tables, links and highlighted
code fences. It works from either pane; `,mp` also toggles while the description
is focused. Press `Esc` there to return to raw editing. Toggling preserves
scratch edits, focus, the source cursor and each view's scroll position;
changing steps replaces scratch edits with that step's description. View changes, highlight navigation, indicator toggles, and source retries retain scratch edits and the lesson viewport. Progress, focus, source location, and navigation stay outside the scrollable lesson. The
rendering preference persists across steps and tours for this editor session.
Use `j`/`k`, `Ctrl-D`/`Ctrl-U` or `g`/`G` to read rendered text; `K`, tour
navigation and Ex commands remain available. The statusline identifies
`[Tour Markdown]` and retains the indicator counter. Rendering reuses the
Markdown layout cache; moving through unchanged annotations does not reparse
the description. Relative images resolve from the project root.

Available views appear in the pinned action bar on wide terminals and in `,v?` / `:tourhelp` at every size. The bar supports mouse actions and shows the active view. Diff and Flow reuse
the source pane while preserving its position and the explanation's focus.
`Ctrl-O` returns from either preview to that saved source position, preserving
the current step and indicator; subsequent `Ctrl-O` presses in Source use the
normal jumplist. This also works while the explanation pane is focused.
The statusline shows `Highlight X/N` in Source, Diff, Flow and explanation
panes, including with a custom or global statusline. `Highlights: N` means no annotation
has been selected yet. Highlight navigation follows the JSON annotation order,
including targets in other files, and supports counts such as `2]h`. It skips
broken anchors and stops at the first/last highlight without changing steps.
Direct `:tourjump` and `:tourfollow` commands also update the counter. Steps
without annotations omit it; entering another step resets it.
Missing source files show a read-only recovery view with Retry (`:tourretry` / `,vR`), Skip (`]t`), and Edit definition (`:touredit` / `,vE`). Validation still reports missing disk paths even if an editor buffer exists. Unresolved anchors keep a warning in the header. At the final step, Finish, Restart, and Tours actions remain visible; Next reports completion.

Comparison content is generated in a separate scratch buffer and is never
applied to source files. Reopening Diff after buffer edits refreshes its
snapshot; step changes return to Source. `,vy` copies the step explanation
and indicators, and `,vY` copies the complete JSON including visual fields.
`:tourexplain` includes the original source and structured indicators even
when invoked from the explanation or a comparison view.

Anchor resolutions are reused across steps until the buffer changes.
Annotation ranges/labels are cached; editing hides stale indicators and
relocates them after 180 ms of idle time. Git, diff generation, and full tour
validation run in the background. Comparisons accept at most 2 MiB per side,
use a 500 ms diff algorithm budget, and display up to 4,000 diff lines. Steps
support up to 16 annotations and 24 connections; prefer just a few.

See the [JSON schema](assets/tour.schema.json) and the
[working visual example](examples/visuals.tour). Copy the example into
`.tours/visuals.tour` in this repository, then run `:tour visuals`.

## Validation and development

See [DEVELOPMENT.md](DEVELOPMENT.md) for builds, all test results, isolated-state instructions, and known test limitations. The Rust toolchain is pinned to `1.99.0`.
