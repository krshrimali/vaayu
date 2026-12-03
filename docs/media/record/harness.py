"""Drive `vaayu --web` in headless Chromium and turn the steps into captioned frames.

A scene script calls Rec methods; every step takes a screenshot and records how
long it should stay on screen plus the caption (key chips and a sentence) that
explains it. compose.py later turns the frames into a GIF or PNG.
"""
import json, os, pathlib, signal, subprocess, time

from playwright.sync_api import sync_playwright

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
WORK = pathlib.Path(os.environ.get("VAAYU_REC_WORK", "/tmp/vaayu-record"))
BINARY = os.environ.get("VAAYU_BIN", str(REPO / "target/release/vaayu"))
VIEW_W, VIEW_H, DPR = 1120, 660, 2


def env(cwd):
    return dict(os.environ, VAAYU_REC_WORK=str(WORK), HOME="/home/asha", USER="asha", NS_CWD=str(cwd), SHELL="/bin/bash",
                TERM="xterm-256color", HISTFILE="/dev/null")


class Rec:
    def __init__(self, name, args=(), cwd=None, reset=True, setup=None):
        self.name = name
        self.out = WORK / "frames" / name
        if reset:
            subprocess.run([str(HERE / "reset_demo.sh")], check=True, stdout=subprocess.DEVNULL)
        if setup:
            setup()
        subprocess.run(["rm", "-rf", str(self.out)])
        self.out.mkdir(parents=True)
        self.frames = []
        self.caption = ("", [])
        cwd = cwd or "/home/asha/code/breeze"
        self.proc = subprocess.Popen([str(HERE / "nsrun.sh"), BINARY, "--web", "--no-open", "--port", "0", *args], env=env(cwd),
                                     stdout=subprocess.PIPE, text=True, start_new_session=True)
        url = self.proc.stdout.readline().strip()
        self.pw = sync_playwright().start()
        self.browser = self.pw.chromium.launch()
        self.page = self.browser.new_page(viewport={"width": VIEW_W, "height": VIEW_H}, device_scale_factor=DPR)
        self.page.goto(url)
        self.page.wait_for_function("window.__vaayu && __vaayu.stats.frames > 0")
        self.settle(800)
        self.quiet_ex("echo ''")  # clear the first-run Ctrl-W hint

    # ---- screen state -------------------------------------------------
    def screen(self):
        return self.page.evaluate("Array.from({length: __vaayu.grid.rows}, (_, y) => __vaayu.rowText(y)).join('\\n')")

    def settle(self, quiet=180, limit=4000):
        """Wait until no new frame has arrived for `quiet` ms."""
        start = time.monotonic()
        last = self.page.evaluate("__vaayu.stats.frames")
        changed = time.monotonic()
        while time.monotonic() - start < limit / 1000:
            time.sleep(0.03)
            now = self.page.evaluate("__vaayu.stats.frames")
            if now != last:
                last, changed = now, time.monotonic()
            elif time.monotonic() - changed > quiet / 1000:
                break
        self.page.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")

    def wait_text(self, text, timeout=20):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if text in self.screen():
                self.settle()
                return True
            time.sleep(0.1)
        print(f"[{self.name}] WARNING: never saw {text!r}")
        print(self.screen())
        return False

    # ---- input ----------------------------------------------------------
    def cap(self, text, keys=()):
        self.caption = (text, list(keys))

    def snap(self, ms):
        path = self.out / f"{len(self.frames):04d}.png"
        w, h = self.page.evaluate("[__vaayu.grid.cols * __vaayu.metrics.css.w, __vaayu.grid.rows * __vaayu.metrics.css.h]")
        self.page.screenshot(path=str(path), clip={"x": 0, "y": 0, "width": min(w, VIEW_W), "height": min(h, VIEW_H)})
        self.frames.append({"png": path.name, "ms": ms, "caption": self.caption[0], "keys": self.caption[1]})

    def hold(self, ms):
        self.frames[-1]["ms"] += ms

    def press(self, key, ms=500, settle=180, snap=True):
        self.page.keyboard.press(key)
        self.settle(settle)
        if snap:
            self.snap(ms)

    def keys(self, seq, ms=120, last_ms=600, settle=150):
        """Press a space-free key list one by one, e.g. ["Escape", "g", "g"]."""
        for i, k in enumerate(seq):
            self.press(k, ms=last_ms if i == len(seq) - 1 else ms, settle=settle)

    def type(self, text, ms=70, last_ms=600, settle=60):
        for i, ch in enumerate(text):
            self.page.keyboard.type(ch)
            self.settle(settle, limit=1500)
            self.snap(last_ms if i == len(text) - 1 else ms)

    def ex(self, command, ms=500, last_ms=900, settle=250, wait=None):
        """Type an Ex command visibly, then run it."""
        self.press(":", ms=ms // 2, settle=80)
        self.type(command, ms=45, last_ms=450)
        self.page.keyboard.press("Enter")
        if wait:
            self.wait_text(wait)
        self.settle(settle)
        self.snap(last_ms)

    def quiet(self, key, settle=150):
        """Press without recording a frame."""
        self.page.keyboard.press(key)
        self.settle(settle)

    def quiet_ex(self, command, wait=None):
        self.quiet(":", 60)
        self.page.keyboard.type(command)
        self.quiet("Enter", 250)
        if wait:
            self.wait_text(wait)

    # ---- finish ---------------------------------------------------------
    def done(self):
        (self.out / "frames.json").write_text(json.dumps(self.frames, indent=1))
        self.browser.close()
        self.pw.stop()
        # The whole group: language servers and shells vaayu started too.
        os.killpg(self.proc.pid, signal.SIGTERM)
        try:
            self.proc.wait(5)
        except subprocess.TimeoutExpired:
            pass
        time.sleep(0.5)
        try:
            os.killpg(self.proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        print(f"[{self.name}] {len(self.frames)} frames, {sum(f['ms'] for f in self.frames) / 1000:.1f}s")
