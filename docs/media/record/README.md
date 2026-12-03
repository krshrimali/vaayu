# Recording the README visuals

The screenshots and clips in the main [README](../../../README.md) are made by
these scripts, not by hand, so they can be redone after a UI change:

```sh
cargo build --release
python3 docs/media/record/record.py            # every image and clip
python3 docs/media/record/record.py review     # just one
```

Each run writes `docs/media/<name>.gif` (or `.png`).

## How it works

1. `reset_demo.sh` builds a fresh demo home before each clip, so every recording starts from the same state. The home holds `demo/breeze` (a small Rust crate made for the clips) as a Git repository, with an agent's change in `code-reviews/gust-window/` and the record `:worktrees` reads. It also holds a shallow clone of this repository, for the file-finding clip.
2. `nsrun.sh` starts `vaayu --web` in a private mount namespace where that home is `/home/asha`. Paths shown on screen then read `/home/asha/code/breeze` rather than a temporary directory. Nothing outside the namespace changes.
3. `harness.py` opens the editor in headless Chromium at 1120×660 CSS pixels and twice that pixel density. It presses keys like a person would and waits for the screen to settle before each screenshot. It also records how long each frame stays up and the caption that explains it.
4. `scenes.py` has one function per clip. Change a clip there.
5. `compose.py` puts each frame in a window frame with a caption strip that shows the keys being pressed. It then encodes the clip as a GIF with one palette for the whole clip, so code text stays sharp.

## Requirements

- Linux with unprivileged user namespaces (`unshare -rm`).
- Python 3 with `playwright` and `pillow` (`pip install playwright pillow`, then `playwright install chromium`).
- `ffmpeg`, `git`, `cargo` and `rust-analyzer`.
- Fonts found by fontconfig: Noto Sans and MesloLGS Nerd Font Mono.

## Settings

| Variable | Default | Meaning |
| --- | --- | --- |
| `VAAYU_BIN` | `target/release/vaayu` | The editor binary to record |
| `VAAYU_REC_WORK` | `/tmp/vaayu-record` | Where the demo home and raw frames go |

The editor settings used for every clip are in [config.toml](config.toml): the
`tokyonight` theme, MesloLGS Nerd Font Mono at 15px, and no soft wrap.
