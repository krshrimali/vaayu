"""Frame recorded screenshots in a window with a caption strip, then write a GIF or PNG.

compose.py NAME OUT.gif [--width 1400]     every frame, timed, as an animated GIF
compose.py NAME OUT.png --frame N          one frame as a still (full 2x resolution)
"""
import argparse, json, os, pathlib, subprocess, tempfile

from PIL import Image, ImageDraw, ImageFont

WORK = pathlib.Path(os.environ.get("VAAYU_REC_WORK", "/tmp/vaayu-record"))


def font_file(pattern):
    """The file fontconfig picks for a pattern, e.g. "Noto Sans:medium"."""
    return subprocess.run(["fc-match", "-f", "%{file}", pattern], capture_output=True, text=True, check=True).stdout


SANS = font_file("Noto Sans:medium")
MONO_BOLD = font_file("MesloLGS Nerd Font Mono:bold")

# Tokyo Night, to match the editor's colorscheme in the captures.
BG = (22, 22, 30)          # window chrome and caption strip
EDGE = (41, 46, 66)
TEXT = (192, 202, 245)
DIM = (115, 122, 162)
CHIP_BG = (122, 162, 247)
CHIP_FG = (22, 22, 30)
DOTS = [(255, 95, 87), (254, 188, 46), (40, 200, 64)]

TITLE_H, CAPTION_H = 64, 112   # in 2x pixels


def font(path, size):
    return ImageFont.truetype(path, size)


def chrome(shot, title, caption, keys, strip=True):
    w, h = shot.size
    img = Image.new("RGB", (w, TITLE_H + h + (CAPTION_H if strip else 0)), BG)
    d = ImageDraw.Draw(img)
    # Title bar: traffic lights and a centred title.
    for i, colour in enumerate(DOTS):
        cx, cy = 36 + i * 40, TITLE_H // 2
        d.ellipse((cx - 11, cy - 11, cx + 11, cy + 11), fill=colour)
    f = font(SANS, 26)
    tw = d.textlength(title, font=f)
    d.text(((w - tw) / 2, TITLE_H / 2), title, font=f, fill=DIM, anchor="lm")
    d.line((0, TITLE_H - 1, w, TITLE_H - 1), fill=EDGE, width=2)
    img.paste(shot, (0, TITLE_H))
    if not strip:
        return img
    # Caption strip: key chips, then the sentence.
    y0 = TITLE_H + h
    d.line((0, y0, w, y0), fill=EDGE, width=2)
    cy = y0 + CAPTION_H / 2
    x = 40
    fk = font(MONO_BOLD, 34)
    for k in keys:
        kw = d.textlength(k, font=fk)
        d.rounded_rectangle((x, cy - 30, x + kw + 36, cy + 30), radius=12, fill=CHIP_BG)
        d.text((x + 18, cy + 1), k, font=fk, fill=CHIP_FG, anchor="lm")
        x += kw + 36 + 16
    if keys:
        x += 14
    if caption:
        d.text((x, cy), caption, font=font(SANS, 38), fill=TEXT, anchor="lm")
    return img


def browser(shot, tab_title, url):
    """Chromium-like window: a tab strip and an address bar above the page."""
    w, h = shot.size
    strip, bar = 76, 80
    img = Image.new("RGB", (w, strip + bar + h), (32, 33, 40))
    d = ImageDraw.Draw(img)
    for i, colour in enumerate(DOTS):
        cx, cy = 36 + i * 40, strip // 2
        d.ellipse((cx - 11, cy - 11, cx + 11, cy + 11), fill=colour)
    # the active tab, joined to the toolbar below it
    d.rounded_rectangle((160, 14, 760, strip + 12), radius=16, fill=(53, 54, 64))
    d.text((196, strip / 2 + 6), tab_title, font=font(SANS, 26), fill=TEXT, anchor="lm")
    d.text((724, strip / 2 + 6), "×", font=font(SANS, 30), fill=DIM, anchor="mm")
    d.text((800, strip / 2 + 6), "+", font=font(SANS, 34), fill=DIM, anchor="lm")
    d.rectangle((0, strip, w, strip + bar), fill=(53, 54, 64))
    for i, glyph in enumerate(["←", "→", "↻"]):
        d.text((44 + i * 56, strip + bar / 2), glyph, font=font(MONO_BOLD, 34), fill=DIM, anchor="mm")
    d.rounded_rectangle((200, strip + 14, w - 40, strip + bar - 14), radius=26, fill=(32, 33, 40))
    host, _, rest = url.partition("/")
    f = font(SANS, 28)
    d.text((240, strip + bar / 2), host, font=f, fill=TEXT, anchor="lm")
    d.text((240 + d.textlength(host, font=f), strip + bar / 2), "/" + rest, font=f, fill=DIM, anchor="lm")
    img.paste(shot, (0, strip + bar))
    return img


def frames(name):
    base = WORK / "frames" / name
    return base, json.loads((base / "frames.json").read_text())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("name")
    ap.add_argument("out")
    ap.add_argument("--title", default="breeze — vaayu")
    ap.add_argument("--width", type=int, default=1400)
    ap.add_argument("--frame", type=int)
    ap.add_argument("--no-caption", action="store_true")
    ap.add_argument("--browser", help="TAB_TITLE|URL: draw a browser window instead")
    a = ap.parse_args()
    base, fr = frames(a.name)
    out = pathlib.Path(a.out)
    if a.frame is not None:
        f = fr[a.frame]
        if a.browser:
            tab, url = a.browser.split("|")
            img = browser(Image.open(base / f["png"]).convert("RGB"), tab, url)
            img.save(out, optimize=True)
            print(out, img.size)
            return
        img = chrome(Image.open(base / f["png"]).convert("RGB"), a.title,
                     f["caption"], f["keys"], strip=not a.no_caption)
        img.save(out, optimize=True)
        print(out, img.size, out.stat().st_size // 1024, "KB")
        return
    with tempfile.TemporaryDirectory(dir=WORK) as tmp:
        tmp = pathlib.Path(tmp)
        lines = []
        for i, f in enumerate(fr):
            img = chrome(Image.open(base / f["png"]).convert("RGB"), a.title, f["caption"], f["keys"])
            h = round(img.height * a.width / img.width)
            img = img.resize((a.width, h), Image.LANCZOS)
            p = tmp / f"{i:04d}.png"
            img.save(p)
            lines += [f"file '{p}'", f"duration {f['ms'] / 1000:.3f}"]
        lines.append(f"file '{p}'")  # concat needs the last file twice for its duration to count
        (tmp / "list.txt").write_text("\n".join(lines) + "\n")
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", str(tmp / "list.txt"),
                        "-vf", "split[a][b];[a]palettegen=max_colors=256:stats_mode=full:reserve_transparent=0[p];"
                               "[b][p]paletteuse=dither=none:diff_mode=rectangle",
                        "-fps_mode", "vfr", "-loop", "0", str(out)], check=True)
    print(out, out.stat().st_size // 1024, "KB", f"{sum(f['ms'] for f in fr) / 1000:.1f}s")


if __name__ == "__main__":
    main()
