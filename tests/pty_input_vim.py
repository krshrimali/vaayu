#!/usr/bin/env python3
"""Vim Normal and Visual sub-modes in every one-line input field, driven
through a real PTY: the `:` command line and `/` search line, the file
picker query, a Results list's `f` filter, the live-grep query, the file
tree's `/` filter and the `:far` fields. Checks what is on screen: the edited
text, the cursor column, the mode label, the footer hint and the Visual
selection's highlight."""
import codecs, fcntl, os, pathlib, pty, select, signal, struct, sys, tempfile, termios, time
import pyte

binary = str(pathlib.Path(sys.argv[1]).resolve())


def run(cols, rows, config_extra=""):
    with tempfile.TemporaryDirectory(prefix="vaayu-inputvim-") as tmp:
        root = pathlib.Path(tmp)
        (root / "config/vaayu").mkdir(parents=True)
        (root / "config/vaayu/config.toml").write_text(
            "jk_escape=false\nclipboard_unnamedplus=false\nnumber=false\n" + config_extra
        )
        file = root / "notes.txt"
        file.write_text("alpha\nbeta\ngamma\ndelta\n")
        (root / "apple.txt").write_text("apple\n")
        (root / "banana.txt").write_text("banana\n")
        (root / "src").mkdir()
        (root / "src/main.rs").write_text("fn main() { let oldname = 1; }\n")
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(root)
            os.environ.update(TERM="xterm-256color", XDG_CONFIG_HOME=str(root / "config"))
            os.execv(binary, [binary, str(file)])
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        screen = pyte.Screen(cols, rows)
        stream = pyte.Stream(screen)
        decoder = codecs.getincrementaldecoder("utf-8")("replace")

        def drain(seconds=.2):
            end = time.monotonic() + seconds
            while time.monotonic() < end:
                ready, _, _ = select.select([fd], [], [], min(.02, max(0, end - time.monotonic())))
                if ready:
                    try:
                        data = os.read(fd, 65536)
                    except OSError:
                        break
                    if not data:
                        break
                    stream.feed(decoder.decode(data))

        def key(s, seconds=.15):
            os.write(fd, s.encode())
            drain(seconds)

        def text():
            return "\n".join(screen.display)

        def row(y):
            return screen.display[y]

        def wait_for(pred, what, timeout=5.0):
            end = time.monotonic() + timeout
            while time.monotonic() < end:
                if pred():
                    return
                drain(.1)
            raise AssertionError(f"{what} ({cols}x{rows})\n{text()}")

        def last():
            return row(rows - 1)

        def highlighted(y, x0, x1):
            """Whether cells x0..x1 on row y have a background unlike the
            cells right before and after (the Visual selection)."""
            line = screen.buffer[y]
            sel = {line[x].bg for x in range(x0, x1)}
            return len(sel) == 1 and line[x0].bg not in ("default",) and \
                (x0 == 0 or line[x0 - 1].bg != line[x0].bg) and line[x1].bg != line[x0].bg

        def esc():
            # A lone Esc must not merge with the next key into an Alt chord.
            key("\x1b", .25)

        try:
            drain(.5)
            wait_for(lambda: "alpha" in text(), "buffer should open")

            # --- 1. The command line ---------------------------------------
            key(':echo "hello wrold"')
            wait_for(lambda: last().startswith(':echo "hello wrold"'), "typed command line")
            esc()
            assert last().startswith(':echo "hello wrold"'), ("the first Esc keeps the line\n" + text())
            wait_for(lambda: "COMMAND·N" in text(), "status line should show the line's Normal sub-mode")
            # Cursor on the last char (block cursor, Normal).
            assert screen.cursor.y == rows - 1 and screen.cursor.x == len(':echo "hello wrold"') - 1, \
                (f"cursor {screen.cursor.x},{screen.cursor.y}\n" + text())
            key("b")
            assert screen.cursor.x == len(':echo "hello '), (f"b: cursor {screen.cursor.x}\n" + text())
            key("cwworld")
            wait_for(lambda: last().startswith(':echo "hello world"'), "cw should change the word")
            assert "COMMAND·N" not in text(), ("cw enters Insert again\n" + text())
            esc()
            # Visual: select `hello`, check the highlight, then upper-case it.
            key("bb")
            key("ve")
            x0 = len(':echo "')
            wait_for(lambda: "COMMAND·V" in text(), "v should show the Visual sub-mode")
            assert highlighted(rows - 1, x0, x0 + 5), ("`hello` should be highlighted\n" + text())
            key("U")
            wait_for(lambda: last().startswith(':echo "HELLO world"'), "U should upper-case the selection")
            assert not highlighted(rows - 1, x0, x0 + 5), ("the highlight ends with the operator\n" + text())
            key("u")
            wait_for(lambda: last().startswith(':echo "hello world"'), "u should undo")
            key("\r", .3)
            wait_for(lambda: "hello world" in last() and not last().startswith(":"),
                     "Enter in Normal sub-mode should run the command")
            # A second Esc cancels; Ctrl-C cancels at once.
            key(":abc")
            esc()
            esc()
            wait_for(lambda: not last().startswith(":abc"), "Esc Esc should cancel the command line")
            assert "NORMAL" in text()
            key(":abc")
            key("\x03")
            wait_for(lambda: not last().startswith(":abc"), "Ctrl-C should cancel the command line")

            # --- 2. The search line -----------------------------------------
            key("gg")
            key("/gamna")
            esc()
            wait_for(lambda: "SEARCH·N" in text(), "search Normal sub-mode label")
            key("hrm")
            wait_for(lambda: last().startswith("/gamma"), "r should fix the pattern")
            key("\r", .3)
            wait_for(lambda: "3:1" in text() or ":3" in text() or " 3:" in text(),
                     "Enter should jump to gamma (line 3)")
            # `.` repeats on the search line too: dw then .
            key("/one two three")
            esc()
            key("0dw.")
            wait_for(lambda: last().startswith("/three"), "dw. should delete two words")
            key("\x03")

            # --- 3. The file picker query -----------------------------------
            key(",ff", .4)
            wait_for(lambda: row(0).startswith(">"), "file picker should open")
            key("apple banana")
            wait_for(lambda: row(0).startswith("> apple banana"), "typed query")
            esc()
            wait_for(lambda: "-- NORMAL --" in text(), "picker footer should show Normal sub-mode")
            key("0dw")
            wait_for(lambda: row(0).startswith("> banana") and not row(0).startswith("> banana b"),
                     "dw should delete the first word")
            wait_for(lambda: "banana.txt" in text(), "the list should refilter to banana.txt")
            key("u")
            wait_for(lambda: row(0).startswith("> apple banana"), "u should restore the query")
            key("viw")
            wait_for(lambda: "-- VISUAL --" in text(), "picker footer should show Visual")
            assert highlighted(0, 2, 7), ("`apple` should be highlighted in the query\n" + text())
            key("c")
            key("src")
            esc()
            wait_for(lambda: row(0).startswith("> src banana"), "c in Visual should change the selection")
            # Leader still works from Normal sub-mode, and a pending `f`
            # keeps the next key even when it is the leader.
            key("0f,")
            assert row(0).startswith("> src banana"), ("f, with no comma is a no-op\n" + text())
            key("Vd")
            wait_for(lambda: row(0).rstrip() == ">", "Vd should clear the query")
            key("imain")
            esc()
            wait_for(lambda: "main.rs" in text(), "query should match main.rs")
            esc()
            wait_for(lambda: not row(0).startswith(">"), "Esc from Normal sub-mode closes the picker")

            # --- 4. A Results filter ----------------------------------------
            key(":commands\r", .4)
            wait_for(lambda: "results ·" in text(), "commands list should open")
            key("f")
            wait_for(lambda: "Filter:" in text(), "f opens the filter")
            key("gitblme")
            esc()
            key("hia")
            wait_for(lambda: "Filter: gitblame" in text(), "i should insert mid-word")
            wait_for(lambda: ":gitblame" in text(), "filter should match :gitblame")
            esc()
            key("0dtb")
            wait_for(lambda: row(1).startswith("Filter: blame"), "dtb should delete up to the b")
            # `j` in Normal sub-mode moves the list, not the text.
            before = text()
            key("j")
            assert row(1).startswith("Filter: blame"), ("j must not edit the filter\n" + text())
            key("\x1b\x1b", .3)
            key("q", .3)

            # --- 5. The live-grep query -------------------------------------
            key(",/", .4)
            wait_for(lambda: any(r.startswith("/") for r in screen.display[:3]), "live grep should open")
            key("oldnmae")
            esc()
            key("hhxp")
            wait_for(lambda: "/oldname" in text(), "xp should swap the transposed letters")
            wait_for(lambda: "main.rs" in text(), "grep should find main.rs")
            esc()
            key("q", .3)

            # --- 6. The file tree filter ------------------------------------
            key(",ft", .4)
            wait_for(lambda: "apple.txt" in text() and "banana.txt" in text(), "tree should open")
            key("/")
            key("banxx")
            esc()
            key("xx")
            wait_for(lambda: "/ban" in text() and "/banx" not in text(), "x should edit the tree filter")
            assert "apple.txt" not in text(), ("filter still applies in Normal sub-mode\n" + text())
            esc()
            wait_for(lambda: "apple.txt" in text(), "Esc from Normal sub-mode clears the filter")
            key("q", .3)

            # --- 7. The :far fields -----------------------------------------
            key(",sr", .4)
            wait_for(lambda: "▸Search:" in text(), "replace screen should open")
            key("let oldname")
            esc()
            key("0dw")
            wait_for(lambda: "-- NORMAL --" in text(), "far footer should show the field's Normal sub-mode")
            wait_for(lambda: row(1).split() == ["▸Search:", "oldname"], "dw in the search field")
            wait_for(lambda: "1 match(es)" in text(), "the field edit should rescan")
            esc()
            key("q", .3)

            key(":qa!\r")
            end = time.monotonic() + 3
            while time.monotonic() < end:
                done, status = os.waitpid(pid, os.WNOHANG)
                if done:
                    assert os.waitstatus_to_exitcode(status) == 0
                    pid = None
                    break
                drain(.05)
            assert pid is None, "Editor failed to exit"
        finally:
            if pid:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
            os.close(fd)


def run_vim_esc(cols, rows):
    """`cmdline_esc_normal = false`: a single Esc cancels, as in Vim."""
    with tempfile.TemporaryDirectory(prefix="vaayu-inputvim-") as tmp:
        root = pathlib.Path(tmp)
        (root / "config/vaayu").mkdir(parents=True)
        (root / "config/vaayu/config.toml").write_text(
            "jk_escape=false\nclipboard_unnamedplus=false\ncmdline_esc_normal=false\n"
        )
        file = root / "a.txt"
        file.write_text("x\n")
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(root)
            os.environ.update(TERM="xterm-256color", XDG_CONFIG_HOME=str(root / "config"))
            os.execv(binary, [binary, str(file)])
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        screen = pyte.Screen(cols, rows)
        stream = pyte.Stream(screen)
        decoder = codecs.getincrementaldecoder("utf-8")("replace")

        def drain(seconds=.2):
            end = time.monotonic() + seconds
            while time.monotonic() < end:
                ready, _, _ = select.select([fd], [], [], min(.02, max(0, end - time.monotonic())))
                if ready:
                    try:
                        data = os.read(fd, 65536)
                    except OSError:
                        break
                    if not data:
                        break
                    stream.feed(decoder.decode(data))
        try:
            drain(.5)
            os.write(fd, b":abc")
            drain(.2)
            assert screen.display[rows - 1].startswith(":abc"), "\n".join(screen.display)
            os.write(fd, b"\x1b")
            drain(.4)
            assert not screen.display[rows - 1].startswith(":abc"), \
                ("with cmdline_esc_normal=false one Esc cancels\n" + "\n".join(screen.display))
            os.write(fd, b":qa!\r")
            drain(.5)
        finally:
            try:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
            except ProcessLookupError:
                pass
            os.close(fd)


for cols, rows in [(60, 16), (100, 24), (180, 50)]:
    run(cols, rows)
    print(f"Input-field Vim modes PTY passed: {cols}x{rows}")
run_vim_esc(80, 24)
print("cmdline_esc_normal=false PTY passed")
