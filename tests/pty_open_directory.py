#!/usr/bin/env python3
"""A directory on the command line (`vy .`, `vy /abs/project`, `vy rel/dir`)
opens as the project instead of failing with "Is a directory": Vaayu changes
into it, so :pwd, the file picker and a language server started from it all
see that directory, and the file tree opens there. `:e DIR` explains itself
instead of showing an OS error, and `--web DIR` keeps its session in DIR.
Driven through a real PTY against a real (mock) language server."""
import codecs, fcntl, json, os, pathlib, pty, select, signal, struct, subprocess, sys, tempfile, termios, time
import pyte

binary = str(pathlib.Path(sys.argv[1]).resolve())
mock_lsp = str((pathlib.Path(__file__).parent / "mock_lsp.py").resolve())
UNDERLINE_COLOR_HINTS = ("TMUX", "KITTY_WINDOW_ID", "WEZTERM_PANE", "ALACRITTY_WINDOW_ID",
                         "GHOSTTY_RESOURCES_DIR", "WT_SESSION", "VTE_VERSION", "TERM_PROGRAM")


def session(cwd, argv, cfg, cols, rows):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.environ.update(TERM="xterm-256color", XDG_CONFIG_HOME=str(cfg))
        # pyte is the terminal here: don't let the outer terminal's variables
        # turn on underline colors (SGR 58), which pyte prints as text.
        for name in UNDERLINE_COLOR_HINTS:
            os.environ.pop(name, None)
        os.execv(binary, [binary, *argv])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    screen = pyte.Screen(cols, rows)
    stream = pyte.Stream(screen)
    decoder = codecs.getincrementaldecoder("utf-8")("replace")

    class S:
        pass

    s = S()
    s.pid, s.fd, s.screen = pid, fd, screen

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

    def key(text, seconds=.2):
        os.write(fd, text.encode())
        drain(seconds)

    def text():
        return "\n".join(screen.display)

    def flat():
        return "".join(line.rstrip() for line in screen.display)

    def wait_for(pred, timeout=5.0):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if pred():
                return True
            drain(.1)
        return False

    def quit():
        key("\x1b\x1b:qa!\r")
        end = time.monotonic() + 3
        while time.monotonic() < end:
            done, status = os.waitpid(pid, os.WNOHANG)
            if done:
                assert os.waitstatus_to_exitcode(status) == 0, "editor exited with an error\n" + text()
                s.pid = None
                return
            drain(.05)
        raise AssertionError("editor failed to exit\n" + text())

    def close():
        if s.pid:
            try:
                os.kill(s.pid, signal.SIGKILL)
                os.waitpid(s.pid, 0)
            except (ProcessLookupError, ChildProcessError):
                pass  # already exited (and reaped by a check)
        os.close(fd)

    s.drain, s.key, s.text, s.flat, s.wait_for, s.quit, s.close = drain, key, text, flat, wait_for, quit, close
    return s


def check(label, ok, detail=""):
    if not ok:
        raise AssertionError(f"{label}\n{detail}")


for cols, rows in [(60, 14), (100, 24), (180, 50)]:
    with tempfile.TemporaryDirectory(prefix="vaayu-opendir-proj-") as proj, \
         tempfile.TemporaryDirectory(prefix="vaayu-opendir-elsewhere-") as elsewhere, \
         tempfile.TemporaryDirectory(prefix="vaayu-opendir-cfg-") as cfg:
        root = pathlib.Path(proj).resolve()
        elsewhere = pathlib.Path(elsewhere).resolve()
        cfg = pathlib.Path(cfg)
        (cfg / "vaayu").mkdir(parents=True)
        log = elsewhere / "lsp.jsonl"
        (cfg / "vaayu/config.toml").write_text(
            "winbar=false\njk_escape=false\nclipboard_unnamedplus=false\nnumber=false\n"
            "[lsp.fixture]\n"
            f'cmd = ["python3", "{mock_lsp}", "{log}"]\n'
            'filetypes = ["rust"]\n'
        )
        (root / "Cargo.toml").write_text('[package]\nname = "fixture"\n')
        (root / "aamain.rs").write_text("fn main() {}\n")
        (root / "zzproject_marker.txt").write_text("marker contents\n")
        (root / "subproject_dir").mkdir()
        (root / "subproject_dir/inner.txt").write_text("inner\n")
        (elsewhere / "elsewhere_only.txt").write_text("x\n")

        # 1. An absolute path, launched from an unrelated directory.
        s = session(elsewhere, [str(root)], cfg, cols, rows)
        try:
            s.drain(.5)
            check("the editor starts instead of failing with 'Is a directory'",
                  s.pid and os.waitpid(s.pid, os.WNOHANG) == (0, 0) and "os error" not in s.text(), s.text())
            check("the file tree opens on the named directory",
                  s.wait_for(lambda: "zzproject_marker" in s.text() and "aamain.rs" in s.text()), s.text())
            check("the tree is at the named directory, not the launch directory",
                  "elsewhere_only" not in s.text(), s.text())
            s.key("\x17l", .2)  # leave the tree for the editor pane
            s.key(":pwd\r", .3)
            check(":pwd reports the named directory",
                  s.wait_for(lambda: root.name in s.screen.display[-1]), s.text())
            s.key("\x10", .5)
            s.key("zzproj", .5)
            check("the file picker lists the named directory",
                  s.wait_for(lambda: "zzproject_marker" in s.text()), s.text())
            s.key("\x1b", .2)
            s.key("\x1b", .2)
            check("the picker never shows the launch directory", "elsewhere_only" not in s.text(), s.text())

            # A relative :e resolves inside the project, and the language
            # server for it starts at the project root.
            s.key(":e aamain.rs\r", .5)
            check("a relative :e opens a file from the named directory",
                  s.wait_for(lambda: "fn main()" in s.text()), s.text())
            def initialize():
                if not log.exists():
                    return None
                for line in log.read_text().splitlines():
                    message = json.loads(line)
                    if message.get("method") == "initialize":
                        return message["params"]
                return None
            check("the language server starts", s.wait_for(lambda: initialize() is not None), s.text())
            check("the language server's root is the named directory",
                  initialize()["rootUri"] == root.as_uri(), initialize())

            # :e on a directory explains itself instead of an OS error.
            s.key(":e subproject_dir\r", .4)
            check(":e DIR says it is a directory",
                  s.wait_for(lambda: "is a directory" in s.text()), s.text())
            check(":e DIR shows no raw OS error", "os error" not in s.text(), s.text())
            s.key(":args\r", .3)
            check("the directory is not in the argument list", str(root) not in s.flat(), s.text())
            s.quit()
        finally:
            s.close()

        # 2. `vy .` and a relative directory, from inside and above.
        for cwd, arg in [(root, "."), (root.parent, root.name), (root, "subproject_dir")]:
            expected = (cwd / arg).resolve()
            s = session(cwd, [arg], cfg, cols, rows)
            try:
                s.drain(.5)
                check(f"`vy {arg}` from {cwd} starts", "os error" not in s.text(), s.text())
                s.key("\x17l", .2)
                s.key(":pwd\r", .3)
                check(f"`vy {arg}` makes {expected} the working directory",
                      s.wait_for(lambda: expected.name in s.screen.display[-1]), s.text())
                s.quit()
            finally:
                s.close()

        # 3. A directory that can't be entered fails cleanly, naming it.
        locked = elsewhere / "locked"
        locked.mkdir()
        locked.chmod(0)
        try:
            if not os.access(locked, os.X_OK):  # not running as root
                run = subprocess.run([binary, str(locked)], cwd=elsewhere, capture_output=True, text=True,
                                     timeout=10, env={**os.environ, "XDG_CONFIG_HOME": str(cfg)})
                check("an unenterable directory is an error", run.returncode != 0, run)
                check("the error names the directory", str(locked) in run.stderr, run.stderr)
        finally:
            locked.chmod(0o755)

        # 4. --web DIR keeps its session state in DIR, not the launch directory.
        if cols == 100:
            web = subprocess.Popen([binary, "--web", "--no-open", "--port", "0", str(root)],
                                   cwd=elsewhere, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   env={**os.environ, "XDG_CONFIG_HOME": str(cfg), "BROWSER": "true"})
            try:
                end = time.monotonic() + 10
                while time.monotonic() < end and not (root / ".vaayu/web.json").exists():
                    if web.poll() is not None:
                        break
                    time.sleep(.1)
                check("--web DIR starts its session in DIR", (root / ".vaayu/web.json").exists(),
                      web.poll() is not None and web.stderr.read().decode())
                check("--web DIR leaves the launch directory alone", not (elsewhere / ".vaayu/web.json").exists())
            finally:
                web.send_signal(signal.SIGINT)
                try:
                    web.wait(5)
                except subprocess.TimeoutExpired:
                    web.kill()
                    web.wait()
    print(f"open-directory PTY passed: {cols}x{rows}")
