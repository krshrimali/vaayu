"""Every README visual as a scripted scene. Usage: scenes.py NAME [NAME ...] (or `all`)."""
import sys, time
sys.path.insert(0, __import__("os").path.dirname(__file__))
from harness import Rec

VAAYU = "/home/asha/code/vaayu"
HOLD = 2200  # how long a frame worth reading stays up


def wait_lsp(r, probe_line="30", word="prevailing_direction"):
    """Block until rust-analyzer answers a hover, so the recording never shows it warming up."""
    for _ in range(40):
        r.quiet_ex(probe_line)
        r.quiet("w")
        r.quiet("K", 600)
        if word in r.screen() and "Hover" in r.screen():
            r.quiet("Escape")
            return
        r.quiet("Escape")
        time.sleep(0.5)
    print("WARNING: rust-analyzer never answered")


def hero():
    r = Rec("hero", ["src/report.rs"])
    wait_lsp(r)
    r.quiet_ex("set minimap")
    r.quiet(","); r.quiet("e", 600)
    r.quiet("Control+w"); r.quiet("l")
    r.quiet_ex("term")
    r.wait_text("❯")
    r.page.keyboard.type("clear; cargo run -q"); r.quiet("Enter")
    r.wait_text("from  W")
    r.quiet("Escape")
    r.quiet("Control+w"); r.quiet("k")
    r.quiet_ex("resize +6")
    r.quiet_ex("20")
    r.quiet("z"); r.quiet("z")
    r.quiet_ex("noh")
    r.quiet_ex("echo ''")
    r.snap(1000)
    r.done()


def find():
    r = Rec("find", ["src/main.rs"], cwd=VAAYU)
    r.settle(1500)
    r.cap("vaayu's own repository: 300+ files", [])
    r.snap(1400)
    r.cap("Fuzzy-find any file in the project", ["Ctrl-P"])
    r.press("Control+p", ms=700)
    r.type("tourvis", ms=110, last_ms=1200)
    r.cap("Preview the file before you open it", ["Ctrl-R"])
    r.press("Control+r", ms=HOLD)
    r.cap("Open it", ["Enter"])
    r.press("Enter", ms=1400, settle=400)
    r.cap("Live grep: search every file as you type", [",", "/"])
    r.quiet(","); r.press("/", ms=600)
    r.type("fn draw_", ms=110, last_ms=HOLD)
    r.cap("Move into the results and down the list", ["Enter", "j"])
    r.press("Enter", ms=400)
    r.keys(["j", "j", "j", "j", "j"], ms=350, last_ms=1400)
    r.cap("Jump straight to the line", ["Enter"])
    r.press("Enter", ms=HOLD, settle=400)
    r.done()


def edit():
    r = Rec("edit", ["src/report.rs"])
    r.quiet("/"); r.page.keyboard.type("readings:"); r.quiet("Enter")  # onto the parameter
    r.quiet("z"); r.quiet("t"); r.quiet("Control+y"); r.quiet("Control+y")
    r.quiet_ex("noh")
    r.cap("Vim-style modal editing, with multiple cursors", [])
    r.snap(1600)
    r.cap("Add a cursor at the next match", ["Ctrl-N"])
    for i in range(6):
        r.press("Control+n", ms=420 if i < 5 else 1400)
    r.cap("Change the word under every cursor at once", ["c", "i", "w"])
    r.keys(["c", "i", "w"], ms=250, last_ms=500)
    r.type("rows", ms=160, last_ms=1400)
    r.cap("Every use inside the function renamed in one go", ["Esc"])
    r.press("Escape", ms=HOLD)
    r.cap("Back to one cursor", ["Esc"])
    r.press("Escape", ms=1200)
    r.cap("One undo step reverts every cursor's edit", ["u"])
    r.press("u", ms=HOLD)
    r.done()


def lsp():
    r = Rec("lsp", ["src/report.rs"])
    wait_lsp(r)
    r.quiet_ex("16"); r.quiet("z"); r.quiet("t")
    r.quiet("/"); r.page.keyboard.type("prevailing_direction("); r.quiet("Enter")
    r.quiet_ex("noh")
    r.cap("rust-analyzer, or any language server you configure", [])
    r.snap(1500)
    r.cap("Type and docs for the symbol under the cursor", ["K"])
    r.press("K", ms=2800, settle=500)
    r.press("Escape", ms=300)
    r.cap("Go to definition", ["g", "d"])
    r.keys(["g", "d"], ms=200, last_ms=1800, settle=400)
    r.cap("Outline sidebar that follows the cursor", [",", "l", "o"])
    r.quiet(","); r.quiet("l"); r.press("o", ms=HOLD, settle=600)
    r.quiet(","); r.quiet("l"); r.quiet("o", 400)
    r.quiet_ex("55")
    r.cap("Completions from the server as you type", ["o"])
    r.press("o", ms=400)
    r.type("let compass = beaufort::co", ms=80, last_ms=HOLD)
    r.cap("Accept one", ["Tab"])
    r.press("Tab", ms=800)
    r.type("self.mean_kmh);", ms=80, last_ms=200)
    r.cap("Diagnostics appear inline as you edit", ["Esc"])
    r.press("Escape", ms=300)
    r.wait_text("u16", timeout=15)
    r.snap(2800)
    r.done()


def markdown():
    r = Rec("markdown", ["README.md"])
    r.cap("Markdown, with Mermaid diagrams drawn as real graphics", [])
    r.snap(1400)
    r.cap("Live preview beside the source", [",", "m", "s"])
    r.quiet(","); r.quiet("m"); r.press("s", ms=3200, settle=1500)
    r.cap("Scroll the preview with the mouse wheel", [])
    for _ in range(6):
        r.page.mouse.move(900, 300)
        r.page.mouse.wheel(0, 120)
        r.settle(250)
        r.snap(260)
    r.hold(900)
    r.quiet_ex("26")
    r.cap("Add a row to the table", ["y", "y", "p"])
    r.keys(["y", "y", "p"], ms=200, last_ms=1000, settle=500)
    r.cap("…and edit it: the preview updates as you type, unsaved", ["c", "c"])
    r.keys(["c", "c"], ms=200, last_ms=300)
    r.type("| 12    | Hurricane     | ≥ 118   | Foam and spray |", ms=45, last_ms=600, settle=120)
    r.press("Escape", ms=3200, settle=800)
    r.done()


def review():
    r = Rec("review", ["src/main.rs"])
    r.cap("An agent left its change in a worktree, with a note on what it is for", [])
    r.snap(1200)
    r.cap("List the worktrees waiting for review", [":worktrees"])
    r.ex("worktrees", last_ms=3600)
    r.cap("Open the review screen: changed files left, the change right", ["Enter"])
    r.press("Enter", ms=3600, settle=800)
    r.cap("Lines the change didn't touch are dimmed", [])
    r.quiet_ex("noh")
    r.quiet("/"); r.page.keyboard.type("map(|start|"); r.quiet("Enter")
    r.quiet("z"); r.quiet("z"); r.quiet_ex("noh")
    r.snap(1800)
    r.cap("Comment on the line", [",", "r", "c"])
    r.quiet(","); r.quiet("r"); r.press("c", ms=1000, settle=400)
    r.type("O(n²): every window rescans all readings. Slide one window instead.", ms=35, last_ms=1000)
    r.cap("Save the comment", [":wq"])
    r.press("Escape", ms=200)
    r.ex("wq", last_ms=2800)
    r.cap("Copy every open comment as a prompt for the agent", [":reviewcopy"])
    r.ex("reviewcopy", last_ms=3000)
    r.cap("Every comment in the review, with its code and thread", [":comments"])
    r.ex("comments", last_ms=3600)
    r.done()


def tour():
    r = Rec("tour", ["src/main.rs"])
    r.cap("Code tours: a guided walk through the code", [":tours"])
    r.ex("tours", last_ms=1800)
    r.cap("Each step highlights code and explains it below", ["Enter"])
    r.press("Enter", ms=4200, settle=800)
    for i, text in enumerate(["Next step: the tour moves to another file", "Numbered markers point at the lines that matter", "The last step"]):
        r.cap(text, ["]", "t"])
        r.quiet("]")
        r.press("t", ms=3600, settle=800)
    r.cap("A step can carry a diff of what it explains", [",", "v", "d"])
    r.quiet(","); r.quiet("v"); r.press("d", ms=3600, settle=600)
    r.done()


def terminal():
    r = Rec("terminal", ["src/report.rs"])
    r.cap("A terminal is one key away", [])
    r.snap(1200)
    r.cap("Floating terminal over your code", ["Ctrl-\\"])
    r.press("Control+\\", ms=700, settle=600)
    r.wait_text("❯")
    r.type("cargo run -q", ms=90, last_ms=500)
    r.press("Enter", ms=300, settle=300)
    r.wait_text("from  W")
    r.snap(2600)
    r.cap("Esc closes it", ["Esc"])
    r.press("Escape", ms=200)
    r.quiet_ex("term")
    r.cap("Or keep one in a split", [":term"])
    r.wait_text("❯")
    r.snap(800)
    r.type("cargo test -q 2>&1 | tail -3", ms=60, last_ms=300)
    r.press("Enter", ms=300, settle=300)
    r.wait_text("test result")
    r.snap(3000)
    r.done()


THEMES = ["tokyonight", "gruvbox", "flexoki", "github-dark", "flexoki-light", "github-light"]


def themes():
    r = Rec("themes", ["src/beaufort.rs"])
    r.quiet(","); r.quiet("e", 600)
    r.quiet("Control+w"); r.quiet("l")
    r.quiet_ex("17")
    for name in THEMES:
        r.quiet_ex(f"colorscheme {name}")
        r.quiet_ex("echo ''")
        r.cap("12 built-in themes, dark and light", [f":colorscheme {name}"])
        r.snap(1900)
    r.done()


SCENES = dict(hero=hero, find=find, edit=edit, lsp=lsp, markdown=markdown, review=review, tour=tour,
              terminal=terminal, themes=themes)

if __name__ == "__main__":
    names = list(SCENES) if sys.argv[1:] == ["all"] else sys.argv[1:]
    for name in names:
        SCENES[name]()
