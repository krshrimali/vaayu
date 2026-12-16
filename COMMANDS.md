# Command and leader reference

Reviewed against `4f1b81d` on 2026-10-08. The tables cover every entry in [the Ex discovery registry](src/command.rs) and [the leader action registry](src/actions.rs). Descriptions are quoted from those registries, except `:taskadd` and `:colorscheme`, whose older registry descriptions are corrected against their current dispatch. This is a discovery inventory: argument/range syntax, aliases, modes, and context-specific keys are explained in [HELP.md](HELP.md) and [GUIDE.md](GUIDE.md). `:commands` fills the Ex line; `:keymaps` runs the selected leader action.

## Ex discovery commands

| Command | Description |
| --- | --- |
| `:gitdiff` | Current file's saved diff as navigable results |
| `:gitstage` | Saved unstaged hunks; Enter stages one hunk |
| `:gitunstage` | Staged hunks; Enter unstages one hunk |
| `:gitblame` | Current file's blame as navigable results |
| `:gitstash` | Stash list; Enter shows a stash's diff |
| `:gitstashpush` | Stash all current tracked changes |
| `:gitstatus` | Git workspace: staged/unstaged/untracked/conflicts |
| `:gitcommit` | Commit staged changes with a message |
| `:gitcommitamend` | Amend the last commit |
| `:gitlog` | Commit log; Enter shows a commit's diff |
| `:gitfilehistory` | Current file's commit history; Enter shows a commit |
| `:gitrevert` | Revert a commit (default HEAD) as a new commit |
| `:gitcherrypick` | Cherry-pick a commit onto the current branch |
| `:gitbranch` | Local branches; Enter checks one out |
| `:gitpush` | Push the current branch |
| `:gitpull` | Pull the current branch |
| `:gitfetch` | Fetch from the remote |
| `:lazygit` | Open lazygit in an embedded terminal |
| `:web` | Open this project in the browser editor (optional file) |
| `:ghprs` | GitHub pull requests (gh); Enter opens one |
| `:ghpr` | GitHub PR overview (default: current branch's PR) |
| `:ghcheckout` | Check out a GitHub PR locally (gh pr checkout) |
| `:ghdiff` | GitHub PR diff as navigable results |
| `:ghthreads` | GitHub PR review threads as jumpable results |
| `:ghchecks` | GitHub PR CI checks; Enter opens a job's log |
| `:ghissues` | GitHub issues; Enter shows one |
| `:prs` | GitHub pull requests with gh-style filters (author:/label:/base:/search:/draft:); Enter reviews one in a worktree |
| `:pr` | Review a GitHub PR in its own worktree (default: current branch's); creates the worktree if needed |
| `:branch` | Review a branch in its own worktree, creating the worktree (and the branch, from HEAD) if needed |
| `:claude` | Start/toggle a long-lived Claude terminal session |
| `:codex` | Start/toggle a long-lived Codex terminal session |
| `:agent` | Start/toggle a long-lived agent terminal session by name |
| `:agents` | List running agent sessions; Enter attaches one |
| `:ai` | AI prompt to the configured agent sidebar (code/selection + cursor + diagnostics) |
| `:aistart` | Open or focus the configured AI agent sidebar (switches to the tab showing it, if another tab does) |
| `:ainew [instruction]` | Start another session of the configured agent (`claude #2`, …) stacked with the running ones; with an instruction (same flags as `:ai`), send it there. `:ai` then targets the agent pane focused last |
| `:vert ai` / `:hor ai` | Open the agent pane (`:ai`, `:aistart`, `:claude`, ...) in a vertical / horizontal split this time (default: `ai_split`) |
| `:aistop` | Stop the current AI agent session (the one focused last) and close its pane |
| `:aistop!` | Stop every session of the configured AI agent |
| `:airestart` | Restart the configured AI agent in the sidebar |
| `:agentstop` | Stop a named agent session and close its pane |
| `:termcapture` | Open the focused terminal's output (with history) in a buffer |
| `:permalink` | Copy a GitHub permalink for the cursor line |
| `:recover` | Browse source drafts from interrupted sessions |
| `:reviewrun` | Send the selected (or all open) review comments to the configured agent |
| `:reviewcancel` | Cancel an in-progress agent review |
| `:reviewresolve` | Toggle resolved on the selected review comments |
| `:reviewresults` | Show the latest agent review output |
| `:reviewruns` | Browse past agent review runs |
| `:reviewexport` | Write the agent review packet to a file without running |
| `:reviews` | List the reviews in this folder; Enter switches |
| `:reviewnew` | Start a new review: [--base REV] [title] |
| `:reviewswitch` | Switch to a review by title or id |
| `:reviewrename` | Rename the active review |
| `:reviewclose` | Close the active review |
| `:reviewreopen` | Reopen the active review |
| `:reviewbase` | Set (or clear) the Git revision the review compares against |
| `:reviewfiles` | Files changed since the review base, with comment counts |
| `:reviewpublish` | Publish open comments as a pending GitHub PR review |
| `:reviewimport` | Import a GitHub PR's review threads as a new review |
| `:reviewstart` | Review screen: changed files beside the code, the rest dimmed [REV] |
| `:reviewstop` | Close the review screen (its comments stay) |
| `:reviewtoc` | Move the review contents: left, right, top or bottom |
| `:reviewfocus` | Dim the lines a change left alone: on, off or toggle |
| `:reviewmarks` | Show or hide review comments and highlights in the code: on, off or toggle |
| `:reviewcopy` | Copy the open review comments as an agent prompt (all: every comment) |
| `:reviewhunk` | The change at the cursor against the review base, removed lines too |
| `:reviewsplit` | Toggle a pane beside the file showing its content at the review base |
| `:reviewcommits` | Commits since the review base; Enter shows one's diff (GitHub's Commits tab) |
| `:worktrees` | Git worktrees and what each was made for; Enter reviews one |
| `:sessionsave` | Save the current tab/window layout |
| `:sessionload` | Restore the last saved session |
| `:help` | Search this editor's own help text |
| `:keymaps` | List leader-key bindings; Enter runs one |
| `:commands` | List ex commands; Enter fills the command line |
| `:everything` | Keymaps, commands and recent projects combined |
| `:comments` | List the active review's comments |
| `:comment` | Add a comment on the cursor line or Visual lines |
| `:commentfile` | Add a comment on the whole file |
| `:commentreply` | Reply to the comment on the cursor line |
| `:commentview` | Show the comment thread on the cursor line |
| `:commentmove` | Re-anchor a comment to the cursor line / Visual lines |
| `:commentresolve` | Resolve or reopen the comment on the cursor line |
| `:commentswrite` | Retry pending comment writes and reload other sessions' changes |
| `:commentsreload` | Reload comments changed by other sessions |
| `:copen` | Reopen the quickfix list |
| `:make` | Run a build/test command; output → quickfix |
| `:test` | Run tests: :test [nearest\|file\|suite\|last\|output\|stop\|clear] |
| `:testnearest` | Run the test under the cursor |
| `:testfile` | Run the current file's tests |
| `:testsuite` | Run the whole test suite |
| `:testlast` | Re-run the last test command |
| `:testoutput` | Show the last test run's output |
| `:teststop` | Stop the running tests |
| `:testclear` | Clear the test pass/fail gutter marks |
| `:taskwatch` | Re-run a command into the quickfix on every save |
| `:today` | Open today's personal task log |
| `:taskview` | Open today's editable task log |
| `:ystd` | Open yesterday's personal task log |
| `:week` | Browse this week's task and activity entries |
| `:tasklist` | Browse every saved task and activity entry, including future dates |
| `:on` | Open a task log date: :on YYYY-MM-DD |
| `:taskadd` | Open a task draft when bare; otherwise add [date] [time] [--priority=N] text |
| `:tasknote` | Add a timestamped activity note |
| `:tasknotes` | Browse all saved activity notes |
| `:taskdone` | Mark the task entry under the cursor as done |
| `:termsend` | Send the current line (or range) to a terminal (REPL) |
| `:diffthis` | Mark this buffer for diff mode (compare two buffers) |
| `:diffoff` | Turn off diff mode |
| `:difffold` | Collapse unchanged regions in diff mode (:difffold [N]) |
| `:conflictours` | Resolve the merge conflict here keeping our side |
| `:conflicttheirs` | Resolve the merge conflict here keeping their side |
| `:conflictboth` | Resolve the merge conflict here keeping both sides |
| `:conflictnext` | Jump to the next merge conflict |
| `:conflictprev` | Jump to the previous merge conflict |
| `:normal` | Run normal-mode keys (:normal[!] {keys}) |
| `:global` | Run a command on matching lines (:g/pat/cmd) |
| `:vglobal` | Run a command on non-matching lines (:v/pat/cmd) |
| `:delete` | Delete the range or current line (:[range]d) |
| `:sort` | Sort lines (:[range]sort[!] [u][n][i]) |
| `:move` | Move lines after {addr} (:[range]m {addr}) |
| `:copy` | Copy lines after {addr} (:[range]t {addr}) |
| `:join` | Join the range lines into one (:[range]j[!]) |
| `:yank` | Yank the range/current line into a register (:[range]y [reg]) |
| `:put` | Put a register's lines below the range/current line (:[range]put [reg]) |
| `:colorpick` | Report the hex color under the cursor |
| `:colorlighten` | Lighten the hex color under the cursor (:colorlighten [pct]) |
| `:colordarken` | Darken the hex color under the cursor (:colordarken [pct]) |
| `:colorscheme` | Open a live theme picker when bare; apply a named theme directly |
| `:zen` | Toggle zen/focus mode (hide gutter + status line) |
| `:tours` | List .tours/*.tour code tours; Enter starts one |
| `:tour` | Start a code tour (:tour [name]) |
| `:tournew` | Describe a tour; the AI agent generates it (:tournew [name] + :toursave) |
| `:toursave` | Send the :tournew prompt to the AI agent to generate the .tour |
| `:tourend` | Stop the active code tour (hide the step panel) |
| `:tourrestart` | Restart the active code tour at its first step |
| `:toursteps` | List the active tour's steps; Enter jumps to one |
| `:tourexplain` | Ask the AI agent to explain the current tour step's code |
| `:tournext` | Next code-tour step |
| `:tourprev` | Previous code-tour step |
| `:tourresume [name]` | Resume the last visited step of a named or last tour |
| `:tourhelp` | Show contextual tour actions and scratch-edit help |
| `:tourfocus` | Switch Source / Lesson focus (K) |
| `:tourretry` | Retry the current source without discarding lesson edits |
| `:touredit` | End the tour and edit its JSON definition |
| `:tourexample` | Create and open a minimal .tours/example.tour |
| `:tourlayout auto\|horizontal\|vertical` | Set the session tour layout |
| `:tourcopystep` / `:tourcopyall` | Copy step metadata / entire tour JSON |
| `:tourview` | Switch the active step's Source / Diff / Flow view |
| `:tourmarkdown` | Toggle rendered Markdown / raw description (:tourmarkdown [on\|off\|toggle]) |
| `:tourhnext` | Next highlight within the current tour step (]h) |
| `:tourhprev` | Previous highlight within the current tour step ([h) |
| `:tourindicators` | Toggle tour callouts and additional highlights |
| `:tourjump` | Jump to a structured annotation (:tourjump id) |
| `:tourfollow` | Follow a connection to its target (:tourfollow 1) |
| `:tourcheck` | Validate tour paths, anchors, connections and diffs (:tourcheck [name]) |
| `:lopen` | Reopen the location list |
| `:lnext` | Next location-list entry |
| `:lprev` | Previous location-list entry |
| `:ldiagnostics` | Fill the location list from this buffer's diagnostics |
| `:lgrep` | Grep the project into the location list (:lgrep <pattern>) |
| `:cclose` | Close the quickfix list |
| `:cnext` | Next quickfix location |
| `:cprev` | Previous quickfix location |
| `:colder` | Switch to the previous quickfix list |
| `:cnewer` | Switch to the next quickfix list |
| `:cfirst` | First quickfix entry (`:lfirst` for the location list) |
| `:clast` | Last quickfix entry (`:llast`) |
| `:cc` | Quickfix entry N, or the current one (`:ll N`) |
| `:cwindow` | Open the quickfix list if it has entries (`:lwindow`) |
| `:cdo` | Run a command at every quickfix entry (`:ldo`); `:wa` saves |
| `:cfdo` | Run a command once in every quickfix file (`:lfdo`) |
| `:echo` | Evaluate an expression (`6*7`, `'a' . "b"`) or show the words |
| `:grep` | Live grep for a pattern |
| `:fold` | Fold a line range (:{range}fold); za/zo/zc/zd/zR/zM manage folds |
| `:foldindent` | Auto-fold by indentation into a nested overview |
| `:foldsyntax` | Auto-fold functions/classes via tree-sitter |
| `:foldlsp` | Auto-fold via the language server's foldingRange |
| `:far` | Reviewed project-wide search & replace screen (toggle matches, then R) |
| `:cfar` | Find/replace across every file in the results list (cfar/pat/repl/g) |
| `:cfarpreview` | Preview cfar changes across the results files without applying |
| `:todo` | Index TODO/FIXME/HACK/XXX comments |
| `:diagnostics` | Shared diagnostics list |
| `:workspacediagnostics` | Pull project-wide diagnostics from the language server |
| `:outline` | Document symbols as navigable results |
| `:documentlinks` | Document links; Enter opens or copies one |
| `:codelens` | Code lenses; Enter runs one (also shown as virtual text) |
| `:inlayhints` | Show inlay hints inline; Esc clears them |
| `:projects` | Recently launched-from directories; Enter switches |
| `:cd` | Change directory and project root (~, - and Tab work) |
| `:pwd` | Show the current working directory |
| `:references` | References to the symbol under the cursor |
| `:callers` | Incoming calls (callers) of the function under the cursor |
| `:callees` | Outgoing calls of the function under the cursor |
| `:linkededit` | Rename all linked ranges to a new name (no name = live) |
| `:linkedlive` | Live linked editing: type in one range, mirror the others |
| `:supertypes` | Supertypes of the type under the cursor |
| `:subtypes` | Subtypes of the type under the cursor |
| `:typedefinition` | Type definition of the symbol under the cursor |
| `:implementation` | Implementation of the symbol under the cursor |
| `:declaration` | Declaration of the symbol under the cursor |
| `:workspacesymbols` | Workspace symbol search |
| `:format` | Format the buffer (or Visual selection) |
| `:rename` | Rename the symbol under the cursor across files |
| `:renameapply` | Apply a previewed rename (refactor_preview) |
| `:renamecancel` | Discard a previewed rename (refactor_preview) |
| `:codeactions` | List and apply a code action |
| `:organizeimports` | Apply the server's organize-imports action |
| `:signature` | Signature help at the cursor |
| `:lsprestart` | Restart language servers for this buffer |
| `:lspinfo` | Show language server status |
| `:tools` | Known language servers: health, and Enter to install one |
| `:lspcancel` | Cancel outstanding language requests |
| `:spellcheck` | Toggle spell-check underlines |
| `:indentinfo` | Show detected/configured indent settings |
| `:terminal` | Open an embedded terminal pane |
| `:tree` | Toggle the file tree sidebar |
| `:treefind` | Reveal the current file in the file tree |
| `:treeroot` | Re-root the file tree (default: project root) |
| `:treenew` | Create a new file/directory in the file tree |
| `:treerename` | Rename the file tree's selected path |
| `:tabnew` | Open a new tab |
| `:tabclose` | Close the current tab |
| `:tabonly` | Close every tab except this one |
| `:tabnext` | Next tab |
| `:tabprevious` | Previous tab |
| `:chistory` | Command-line history; Enter reruns one |
| `:shistory` | Search history; Enter reruns one |
| `:jumps` | Jump list as navigable results |
| `:registers` | Show registers |
| `:marks` | Show marks (Enter jumps) |
| `:messages` | Show recent messages |
| `:sp` / `:vs` / `:new` / `:vnew` | Split (short forms of `:split` / `:vsplit`), split with a new empty buffer |
| `:enew` / `:tabe [file]` | New empty buffer here / new tab (with a file) |
| `:wa` / `:update` / `:saveas {file}` | Write all modified buffers / write if modified / write to a new name |
| `:w !cmd` / `:w >> file` | Pipe the buffer (or range) to a command / append it to a file |
| `:r file` / `:r !cmd` | Insert a file or a command's output below the cursor |
| `:e#` / `:undo` / `:redo` | Alternate buffer / undo / redo |
| `:&` `:&&` `:~` | Repeat the last `:s` (`&&` keeps its flags, `~` uses the last search) |
| `:retab[!] [n]` | Tabs to spaces (`expandtab`), or leading spaces to tabs with `!` |
| `:center` `:right` `:left` | Align lines (width from the argument or `textwidth`) |
| `:bufdo` `:windo` `:tabdo` | Run a command in every buffer / window / tab |
| `:changes` / `:mark` `:k` / `:delmarks` | Change list / set a mark at a line / delete marks |
| `:args` `:next` `:prev` `:first` `:last` `:wn` | The argument list (files from the command line) |
| `:vimgrep /pat/ [% or globs]` | Regex matches as a quickfix list (`:lvimgrep` as a list) |
| `:cbuffer` `:cfile` `:cnfile` `:cpfile` | Quickfix from the buffer / a file; next / previous file |
| `:resize [+-]n` / `:vertical resize` | Pane height / width |
| `:vertical {cmd}` / `:horizontal {cmd}` | Run `{cmd}`, opening its split vertically / horizontally |
| `:wincmd {c}` / `:checktime` / `:cq [n]` | Run a Ctrl-W command / reload files changed on disk / quit with an error status |
| `:map` `:nnoremap` `:unmap` … | Session mappings (single keys and `<leader>` sequences, like `[[keymap]]`) |
| `:abbreviate` `:unabbreviate` | Insert-mode abbreviations |
| `:source {file}` / `:execute` / `:echo` | Run Ex commands from a file / from a string / show text |
| `:silent` `:keepjumps` `:keeppatterns` `:tab` … | Command modifiers |
| `:file [name]` / `:=` / `:print` `:number` `:list` / `:goto n` | File info or rename / last line number / show lines / go to byte n |
| `:startinsert` `:stopinsert` / `:Explore` / `:spellgood` / `:mksession` / `:oldfiles` | Mode changes, file tree, dictionary, session, recent files |
| `:Log` | Open every logged message, from all sessions and rotated files, oldest first, in a buffer |
| `:checkhealth` | Health: external tools, LSP servers, grammars |
| `:earlier` | Undo N changes (:earlier [N]) |
| `:later` | Redo N changes (:later [N]) |
| `:undolist` | Undo history viewer (Enter jumps to a state) |
| `:resume` | Reopen the last picker or Results/quickfix list |
| `:treebookmarks` | List file tree bookmarks |
| `:treesort` | Sort the file tree: name, type, mtime, size (none: next) |
| `:treetrash` | List .vaayu/trash; Enter restores an item |
| `:tabs` | List open tabs |
| `:vsplit` | Split the window vertically |
| `:vpreview` | Open a Markdown preview split |
| `:close` | Close the current window/pane |
| `:only` | Close every window except this one |
| `:set` | Toggle wrap/number (nowrap/nonumber to disable) |
| `:configreload` | Reload config.toml and restart servers |
| `:buffer` | Switch to buffer N, or list buffers |
| `:write` | Save the current buffer (or Save As <path>) |
| `:quit` | Close the window, or quit if it's the last one |
| `:wq` | Save and quit |
| `:quitall` | Quit, refusing if any buffer is unsaved |
| `:wqall` | Save every buffer, then quit |
| `:nohlsearch` | Clear search-match highlighting |
| `:edit` | Open a file by path |
| `:buffers` | List open buffers |
| `:blines` | Current buffer's non-blank lines as navigable results |
| `:b#` | Switch to the alternate buffer |
| `:bnext` | Next buffer |
| `:bprevious` | Previous buffer |
| `:bdelete` | Close the current buffer |

## Leader actions

Default leader is `,`; replace it with your configured leader. Keys are literal and case-sensitive.

| Binding | Action ID | Description |
| --- | --- | --- |
| `,rc` | `review.note` | Comment on the line / Visual lines |
| `,rf` | `review.note_file` | Comment on the whole file |
| `,rl` | `review.list` | List the review's comments |
| `,rr` | `review.reply` | Reply to the comment on this line |
| `,rv` | `review.view` | Show the comment thread on this line |
| `,rm` | `review.move` | Move (re-anchor) a comment to this line / Visual lines |
| `,rx` | `review.resolve` | Resolve / reopen the comment on this line |
| `,rs` | `review.reviews` | Reviews in this folder (switch / new / close) |
| `,rn` | `review.new` | Start a new review |
| `,ra` | `review.agent` | Send open comments to the review agent |
| `,ro` | `review.results` | Show the latest agent review output |
| `,rw` | `review.save` | Retry comment writes and reload other sessions' changes |
| `,rt` | `review.screen` | Review screen: show / hide the changed-files contents |
| `,rd` | `review.focus` | Review screen: dim / undim the lines the change left alone |
| `,rV` | `review.marks` | Show / hide review comments and highlights in the code |
| `,ry` | `review.copy` | Copy the open review comments as an agent prompt |
| `,rh` | `review.hunk` | Review screen: the change at the cursor, removed lines too |
| `,rW` | `review.worktrees` | Git worktrees and what each was made for |
| `,cq` | `quickfix.open` | Open quickfix |
| `,ld` | `lsp.diagnostics` | Diagnostics list |
| `,le` | `lsp.diagnostic_lines` | Toggle diagnostics as lines under the code |
| `,lf` | `lsp.format` | Format buffer (or Visual selection) |
| `,lh` | `lsp.document_highlight` | Highlight other occurrences of the symbol under the cursor |
| `,ll` | `lsp.document_links` | Document links; Enter opens or copies one |
| `,lC` | `lsp.document_color` | Colorize color literals in the buffer (documentColor) |
| `,lc` | `lsp.code_lens` | Code lenses; Enter runs one (also shown as virtual text) |
| `,li` | `lsp.inlay_hints` | Show inlay hints inline; Esc clears them |
| `,lr` | `lsp.rename` | Rename symbol |
| `,la` | `lsp.actions` | Code actions |
| `,lI` | `lsp.organize_imports` | Organize imports (applies directly, no picker) |
| `,lo` | `lsp.outline` | Document outline sidebar |
| `,lO` | `lsp.outline_sidebar` | Toggle outline sidebar |
| `,lR` | `lsp.references` | References |
| `,ls` | `lsp.signature` | Signature help |
| `,lw` | `lsp.workspace_symbols` | Workspace symbols |
| `,pd` | `peek.definition` | Peek definition in a floating window |
| `,pt` | `peek.type_definition` | Peek type definition in a floating window |
| `,pi` | `peek.implementation` | Peek implementation in a floating window |
| `,pr` | `peek.references` | Peek references (list + preview) in a floating window |
| `,pk` | `peek.hover` | Hover documentation in a floating window |
| `,pf` | `peek.focus` | Focus the open floating window |
| `,pc` | `peek.close` | Close the floating window |
| `,ms` | `window.vsplit_preview` | Vertical split + Markdown preview |
| `,kv` | `window.vsplit` | Open a vertical split |
| `,ks` | `window.split` | Open a horizontal split |
| `,w` | `file.write` | Write current buffer |
| `,q` | `file.quit` | Close split or buffer (quit if it is the last one) |
| `,Q` | `file.quit_force` | Quit without saving |
| `,h` | `search.clear_highlight` | Clear search highlight |
| `,d` | `edit.delete_blackhole` | Delete to black-hole register |
| `,ow` | `option.toggle_wrap` | Toggle line wrap |
| `,or` | `option.toggle_relativenumber` | Toggle relative line numbers |
| `,ol` | `option.cursorline_info` | Show cursorline hint |
| `,R` | `config.reload` | Reload config + restart LSP |
| `,ft` | `explorer.toggle` | Toggle file tree sidebar |
| `,e` | `explorer.focus` | File tree: open / focus / close |
| `,fe` | `explorer.find` | Reveal current file in the file tree |
| `,fr` | `file.recent` | Recent files |
| `,ff` | `file.picker_alt` | Project file picker |
| `,ma` | `cursors.add_all` | Multiple cursors: every occurrence of the word |
| `,mj` | `cursors.add_below` | Multiple cursors: add a cursor below |
| `,mk` | `cursors.add_above` | Multiple cursors: add a cursor above |
| `,mc` | `cursors.clear` | Multiple cursors: collapse to one |
| `,mp` | `markdown.preview_toggle` | Toggle Markdown preview |
| `,b` | `buffer.list` | Buffer list |
| `,/` | `search.grep` | Live grep |
| `,sr` | `search.replace` | Search & replace across the project (reviewed) |
| `,sw` | `search.replace_word` | Replace word under cursor / selection across the project |
| `,gp` | `git.permalink` | Copy GitHub permalink (cursor line / Visual selection) |
| `,gh` | `git.hunk_preview` | Preview the saved hunk under the cursor |
| `,gB` | `git.blame_toggle` | Toggle line-blame virtual text |
| `,gd` | `git.diff_overlay_toggle` | Toggle the diff overlay (deleted lines, changed-word highlight) |
| `,gS` | `git.status` | Open the Git workspace (staged/unstaged/untracked/conflicts) |
| `,gl` | `git.lazygit` | Open lazygit in an embedded terminal |
| `,Gp` | `github.prs` | GitHub: pull requests |
| `,Gv` | `github.pr` | GitHub: current branch's PR overview |
| `,Gd` | `github.diff` | GitHub: current branch's PR diff |
| `,Gr` | `github.threads` | GitHub: current branch's PR review threads |
| `,Gc` | `github.checks` | GitHub: current branch's PR CI checks |
| `,Gi` | `github.issues` | GitHub: issues |
| `,gW` | `git.diff_ignore_whitespace_toggle` | Toggle ignoring whitespace in :gitdiff's view |
| `,gx` | `git.hunk_reset` | Reset the saved hunk under the cursor to HEAD (or the Visual selection's lines) |
| `,gs` | `git.hunk_stage` | Stage the saved hunk under the cursor (or the Visual selection's lines) |
| `,gw` | `search.grep_word` | Live grep word under cursor / selection |
| `,fw` | `search.find_word` | Find word under cursor / selection (live grep) |
| `,f.` | `search.repeat_last` | Resume the last buffer search |
| `,fb` | `search.grep_current_buffer` | Live grep scoped to the current buffer |
| `,fB` | `search.grep_open_buffers` | Live grep scoped to every open buffer |
| `,a` | `edit.select_all` | Select entire buffer |
| `,z` | `ui.zen_toggle` | Toggle zen (line numbers) |
| `,cx` | `agent.context_send` | Send context to an agent (file/selection/clipboard/symbol/diagnostics) |
| `,ca` | `ai.prompt` | AI prompt to the configured agent sidebar (code/selection + cursor + diagnostics) |
| `,td` | `tasks.view` | Tasks: open today's editable task log (:taskview) |
| `,un` | `tabs.new` | Tabs: open a new tab (:tabnew) |
| `,u]` | `tabs.next` | Tabs: move to the next tab (:tabnext / gt) |
| `,u[` | `tabs.previous` | Tabs: move to the previous tab (:tabprevious / gT) |
| `,uq` | `tabs.close` | Tabs: close the current tab (:tabclose) |
| `,tL` | `tasks.list` | Tasks: browse all saved entries, including future dates (:tasklist) |
| `,tl` | `tasks.add` | Tasks: write a new task in a buffer; :wq saves it (:taskadd) |
| `,ta` | `tasks.add_alias` | Tasks: write a new task in a buffer; :wq saves it (:taskadd) |
| `,tN` | `tasks.note` | Tasks: log an activity note (:tasknote) |
| `,tn` | `tasks.notes` | Tasks: browse activity notes (:tasknotes) |
| `,tD` | `tasks.close` | Tasks: mark the task under the cursor done (:taskdone) |
| `,ty` | `tasks.yesterday` | Tasks: open yesterday's task log (:ystd) |
| `,tw` | `tasks.week` | Tasks: browse this week's entries (:week) |
| `,tO` | `tasks.on_date` | Tasks: open a date (:on YYYY-MM-DD) |
| `,vs` | `tour.start` | Code tours: pick one to start (:tours) |
| `,vn` | `tour.next` | Code tour: next step (:tournext) |
| `,vp` | `tour.prev` | Code tour: previous step (:tourprev) |
| `,ve` | `tour.end` | Code tour: end (:tourend) |
| `,v]` | `tour.highlight_next` | Code tour: next highlight in this step (]h / :tourhnext) |
| `,v[` | `tour.highlight_prev` | Code tour: previous highlight in this step ([h / :tourhprev) |
| `,vr` | `tour.restart` | Code tour: restart from the first step (:tourrestart) |
| `,vy` | `tour.copy_step` | Code tour: copy this step and source metadata |
| `,vY` | `tour.copy_all` | Code tour: copy the complete tour as JSON |
| `,vo` | `tour.steps` | Code tour: jump to a step (:toursteps) |
| `,vx` | `tour.explain` | Code tour: explain this step with the AI agent (:tourexplain) |
| `,vc` | `tour.new` | Code tour: describe a new one for the AI agent to generate (:tournew) |
| `,vd` | `tour.diff` | Code tour: show this step's diff |
| `,vS` | `tour.source` | Code tour: return to source |
| `,vf` | `tour.flow` | Code tour: show this step's connections |
| `,vi` | `tour.indicators` | Code tour: toggle visual indicators |
| `,vm` | `tour.markdown` | Code tour: toggle rendered Markdown / raw description |
| `,v?` | `tour.help` | Contextual tour actions and help |
| `,vR` | `tour.retry` | Retry current source |
| `,vE` | `tour.edit` | End tour and edit definition |
| `,vk` | `tour.check` | Code tour: validate anchors and visuals |
| `,Tn` | `test.nearest` | Test: run the test under the cursor (:testnearest) |
| `,Tf` | `test.file` | Test: run this file's tests (:testfile) |
| `,Ts` | `test.suite` | Test: run the whole suite (:testsuite) |
| `,Tl` | `test.last` | Test: re-run the last test command (:testlast) |
| `,To` | `test.output` | Test: show the last run's output (:testoutput) |
| `,Tx` | `test.stop` | Test: stop the running tests (:teststop) |
| `,Tc` | `test.clear` | Test: clear the pass/fail gutter marks (:testclear) |
| `,=` | `select.expand` | Expand selection to the enclosing syntax node |
| `,-` | `select.shrink` | Shrink incremental selection |

## Additional dispatch and aliases

The registry is not the full Ex parser. Ordinary Vim-style commands include `:w[rite]`, `:w!`, `:wq`, `:x`, `:q[uit]`, `:qa[ll]`, `:e[dit]`, `:e!`, `:bd[!]`, `:bn`/`:bp`, splits/tabs, search/substitution, ranges, and `:set`. See [run_ex](src/command.rs) and [help](HELP.md) for the authoritative parser and documented forms. Task aliases include `:taskview`/`:today`, `:ystd`/`:yesterday`, and `:taskdone`/`:taskclose`; bare `:taskadd` opens the draft. `:term` aliases `:terminal`; `Ctrl-\` is the floating-shell toggle. `:tour` without a name resumes the last tour; `:tourrestart` restarts at step one.

Task keys use `,t...`, tabs use `,u...`, tours use `,v...`, and tests use `,T...`. Obsolete `,tt`/`,t]`/`,t[`/`,tq` and tour `,ts`/`,tn`/`,tp`/`,te`/`,to`/`,tx`/`,tc` should be migrated to the current registry. Results use `?` for help and `g?` for backward search. `,lo`/`,lO` toggle the sidebar; `:outline` opens a transient list. The registered `,z` action currently toggles line numbers, while `:zen` hides editor chrome; [the parity plan](NEOVIM_PARITY_PLAN.md) tracks that mismatch.
