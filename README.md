<h1 align="center">vaayu</h1>

<p align="center">
  <b>A fast modal editor in Rust, for the terminal and the browser.</b><br>
  Vim keys, language servers, a review screen for an agent's changes, code tours,<br>
  and Markdown previews with real Mermaid diagrams. One binary, no plugins to install.
</p>

<p align="center">
  <a href="https://github.com/krshrimali/vaayu/actions/workflows/ci.yml"><img src="https://github.com/krshrimali/vaayu/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
</p>

<p align="center">
  <img src="docs/media/hero.png" alt="Vaayu with a file tree on the left, a Rust file with a breadcrumb and a minimap in the middle, and a terminal split below it showing cargo run output" width="100%">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#a-tour-of-the-features">Features</a> ·
  <a href="#in-a-browser-tab">Browser mode</a> ·
  <a href="#documentation">Docs</a>
</p>

## Why vaayu?

I wanted an editor that covers everything my Neovim config does (the third-party
plugins, AI, GitHub support and more) and stays as fast as Helix. Vaayu is that
editor, with all of it built in and written in Rust: there are no plugins to
install or keep in sync.

## Install

```sh
cargo install --path . --locked
vaayu path/to/file        # or: vy path/to/file
vaayu --help              # every option, first steps and examples
```

Optional tools turn on more features: `ripgrep` for the file picker and live
grep, Git for Git features, the GitHub CLI (`gh`) for pull requests, and the
language servers you use (rust-analyzer, gopls, clangd and others). Copy
[config.example.toml](config.example.toml) to `~/.config/vaayu/config.toml` to
customize it. Every setting is optional.

The leader key is `,`, so `,e` below means press `,` and then `e`.

## A tour of the features

Every clip below is the real editor, recorded with a script that presses the
keys. The strip at the bottom of each clip names the key being pressed and
what it does.

### Find any file, search every line

`Ctrl-P` fuzzy-finds files as you type, with an optional preview. `,/` is live
grep across the project: `Enter` moves into the results and `Enter` again jumps
to the line. This clip runs on vaayu's own repository.

<p align="center"><img src="docs/media/find.gif" alt="Ctrl-P finds src/tour_visuals.rs from the letters tourvis and previews it, then live grep lists 19 matches for 'fn draw_' and jumps to one" width="100%"></p>

### Edit like Vim, with multiple cursors

Normal, Insert and Visual modes, operators, text objects, registers, macros,
dot-repeat and regex substitution all work as they do in Vim. `Ctrl-N` adds a
cursor at the next match, and every edit and undo then applies at all of them.

<p align="center"><img src="docs/media/edit.gif" alt="Ctrl-N puts seven cursors on the word readings, ciw renames all of them to rows, and one u undoes the change" width="100%"></p>

### Language servers built in

Hover (`K`), go to definition (`gd`), completion, inline diagnostics, rename,
code actions, formatting and an outline sidebar (`,lo`). rust-analyzer, pylsp or
pyright, gopls, clangd, typescript-language-server and others start on their own
when they are installed.
Tree-sitter highlights Rust, Python, JavaScript, TypeScript, Go, C, CUDA, Bash, JSON,
TOML, YAML, Lua, CSS, HTML and more.

<p align="center"><img src="docs/media/lsp.gif" alt="Hover docs for prevailing_direction, gd to its definition, the outline sidebar, completion after beaufort::co, and an inline E0308 type error" width="100%"></p>

### Review an agent's work before it lands

An AI agent writes its change in a Git worktree and leaves a note saying what
the change is for. `:worktrees` lists the changes waiting for review. `Enter`
opens a review screen: the changed files are on the left, and on the right the
lines the change didn't touch are dimmed, so you read only what changed. `,rc`
comments on a line. `:reviewcopy` copies every open comment, with its file,
line and code, as a prompt you can paste back to the agent. `:pr 123` and
`:branch name` give a GitHub pull request or a branch the same review, in their
own worktree.

<p align="center"><img src="docs/media/review.gif" alt="The worktree list shows an agent's change with its description and status; the review screen dims untouched lines; a comment is written on line 40, saved, copied for the agent and shown in the comments list" width="100%"></p>

### Markdown and Mermaid, previewed as you type

`,ms` opens a live preview beside the source, and `,mp` opens it full screen.
Tables, lists, code blocks and images render, and Mermaid diagrams are drawn as
real graphics. The preview updates as you type, before you save.

<p align="center"><img src="docs/media/markdown.gif" alt="A README with a Mermaid flowchart previewed beside its source; adding a Hurricane row to the source table makes it appear in the preview at once" width="100%"></p>

In a terminal, graphical diagrams and images need Kitty's graphics protocol with
Unicode placeholders, as in Kitty. In tmux, screen, WezTerm and other terminals,
Vaayu draws the diagrams with Unicode characters instead.

### Code tours

A tour walks someone through the code one step at a time. Each step highlights
lines, puts numbered markers on the ones that matter, and explains them in a
pane below. Steps can also show a diff. `:tours` lists a project's tours, and
`]t` / `[t` move between steps. Tours are plain `.tour` JSON, compatible with
VS Code's CodeTour, and `:toursave` can ask your AI agent to write one.

<p align="center"><img src="docs/media/tour.gif" alt="A four-step tour across main.rs, reading.rs, report.rs and beaufort.rs, each with highlighted lines, numbered annotations and an explanation with a takeaway, ending on a diff" width="100%"></p>

### Terminals, floating or split

`Ctrl-\` opens a floating shell over your code, and `:term` opens one in a
split. They are full terminals: colors, scrollback, mouse and full-screen
programs work. `:claude`, `:codex` and `:agent <name>` run an AI agent in a
sidebar, and `:ai` sends it your selection, file or diff with a prompt.

<p align="center"><img src="docs/media/terminal.gif" alt="A floating terminal runs cargo run and shows the wind report; then a split terminal runs cargo test, and both tests pass" width="100%"></p>

### Themes

12 built-in themes, dark and light. `:colorscheme` with no name opens a picker
that previews each theme as you move through the list.

<p align="center"><img src="docs/media/themes.gif" alt="The same file shown in tokyonight, gruvbox, flexoki, github-dark, flexoki-light and github-light" width="100%"></p>

### Also built in

- **Git and GitHub:** a diff gutter, blame, hunk staging, and pull requests, reviews, CI logs and issues through `gh` (`,Gp`, `,Gr`, `,Gc`, `,Gi`).
- **Tests:** run the nearest test, the file or the suite (`,Tn`, `,Tf`, `,Ts`). Failures go to the quickfix list and are marked ✓/✗ in the gutter.
- **Project-wide find and replace** (`,sr`): review every match, toggle the ones you want, apply them, and undo if needed.
- **Tasks and notes:** a personal day planner with priorities, roll-over of open tasks, and an activity log (`:today`, `:week`, `,tl`).
- **Safety nets:** atomic saves, files reloaded when they change on disk, a recovery snapshot of unsaved work (`:recover`), and saved pane layouts (`:sessionsave`).
- **Everything else you expect:** a file tree, an outline, a minimap, splits and tabs, marks, a jumplist and a which-key popup.

## In a browser tab

Run `vaayu --web [path/to/file]` from a shell, or `:web` inside the terminal
editor, and keep working in a Chrome or Firefox tab.

<p align="center"><img src="docs/media/browser.png" alt="Vaayu in a browser tab at 127.0.0.1:7420, showing a Markdown file beside its preview with a Mermaid flowchart" width="100%"></p>

1. **Same editor:** the browser runs the same Rust core as the terminal, so your config, keymaps, language servers, Git, tasks, tours, embedded terminals, and Markdown previews with images and Mermaid diagrams all carry over.
2. **Fast:** a keypress reaches the screen in about 12 ms at the median in headless Chromium, nearly all of it waiting for the next display refresh; see [the measurements](BENCHMARKS.md).
3. **Your session stays:** reloading or closing the tab keeps your work, including unsaved text, and each project has one session.
4. **Private by default:** the server listens only on your own machine unless you pass `--host`, and it requires a random session token.
5. **No extra setup:** no Node, no build step, and nothing to install beyond Vaayu and a browser.

Browsers keep `Ctrl-W`, `Ctrl-T` and `Ctrl-N` for themselves, so use `Alt-W`,
`Alt-T` and `Alt-N` instead. See [the guide](GUIDE.md#browser-editor) for the
details.

## Documentation

1. [User guide](GUIDE.md) covers installation, editing, navigation, tasks, tours, terminals, agents, and limitations.
2. [Keymap help](HELP.md) is also available through `:help` in the editor.
3. [Configuration reference](CONFIGURATION.md) lists every setting; [example configuration](config.example.toml) shows setup.
4. [Command reference](COMMANDS.md) lists Ex commands and registered leader bindings.
5. [Architecture](ARCHITECTURE.md) describes the runtime, modules, storage, integrations, and diagram rendering.
6. [Technical decisions](TECHNICAL_DECISIONS.md) explains algorithms and evidence; [HTML edition](TECHNICAL_DECISIONS.html) provides the same guide.
7. [Development and validation](DEVELOPMENT.md) documents builds, test results, and reproduction.
8. [Performance measurements](BENCHMARKS.md) links raw rerun results, methods, provenance, and historical comparisons.
9. [Change coverage](CHANGELOG.md) accounts for every commit since the previous broad documentation refresh.
10. [Audit report](AUDIT.md) records verified behavior, historical findings, and remaining limits.
11. [Feature roadmap](ROADMAP.md) records delivery and future work.
12. [Neovim parity plan](NEOVIM_PARITY_PLAN.md) tracks implemented capabilities and remaining parity gaps.
13. [Completed scheduled backlog](FEATURE_BACKLOG.md) preserves the earlier feature run and its validation history.
14. [Mermaid implementation report](MERMAID_PREVIEW_PLAN.md) documents graphics, fallback, limits, and verification.
15. [Mermaid gallery](examples/mermaid.md) provides six diagram families to try with `,mp` or `,ms`.

## About the screenshots

The screenshots and clips are recorded from `vaayu --web`, which draws the same
screen as the terminal, using a small demo project. To record them again after a
UI change, run `python3 docs/media/record/record.py` (see
[docs/media/record](docs/media/record/README.md)).
