#!/usr/bin/env python3
"""Record the README's screenshots and clips into docs/media.

    python3 docs/media/record/record.py            # everything
    python3 docs/media/record/record.py review lsp  # some of them

Needs: a release build (cargo build --release), Python with playwright and
pillow (`pip install playwright pillow`, `playwright install chromium`),
ffmpeg, fontconfig with Noto Sans and MesloLGS Nerd Font Mono, rust-analyzer,
and Linux user namespaces (unshare). Working files go to $VAAYU_REC_WORK
(default /tmp/vaayu-record).
"""
import os, subprocess, sys

sys.path.insert(0, os.path.dirname(__file__))
import scenes
from harness import BINARY, HERE, WORK

MEDIA = HERE.parent
GIFS = ["find", "edit", "lsp", "markdown", "review", "tour", "terminal", "themes"]


def compose(*args):
    subprocess.run([sys.executable, str(HERE / "compose.py"), *args], check=True)


def main():
    names = sys.argv[1:] or ["hero", *GIFS]
    if not os.access(BINARY, os.X_OK):
        sys.exit(f"no vaayu binary at {BINARY}: run `cargo build --release` or set VAAYU_BIN")
    WORK.mkdir(parents=True, exist_ok=True)
    for name in names:
        scenes.SCENES[name]()
        if name == "hero":
            compose("hero", str(MEDIA / "hero.png"), "--frame", "0", "--no-caption")
            continue
        title = "vaayu — vaayu" if name == "find" else "breeze — vaayu"
        compose(name, str(MEDIA / f"{name}.gif"), "--title", title, "--width", "1400")
        if name == "markdown":
            compose("markdown", str(MEDIA / "browser.png"), "--frame", "1",
                    "--browser", "README.md — breeze — Vaayu|127.0.0.1:7420/?token=3f9c…")


if __name__ == "__main__":
    main()
