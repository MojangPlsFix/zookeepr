#!/usr/bin/env python3
"""Writes the screen of the scene `s-site-picture` (the website's picture in a terminal): a chart this script draws, with
invented numbers, sent as a program sends it (kitty graphics) between lines of text. Needs Pillow. Run by hand when the
screen should change: python3 ci/site-demo/chart.py"""
import base64
import io
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "crates/zookeepr-app/tests/ui/fixtures/screens/site-picture.vt"
COLS, ROWS = 64, 14
W, H = 1000, 476  # about the cells' pixels at 2x

FONT = next(ROOT.glob("assets/fonts/**/Geist-Regular.ttf"))
MONTHS = [("Jul", 38, 4), ("Aug", 45, 3), ("Sep", 41, 6), ("Oct", 57, 5), ("Nov", 63, 9), ("Dec", 52, 21)]


def chart() -> bytes:
    img = Image.new("RGB", (W, H), "#0f0f0f")
    d = ImageDraw.Draw(img)
    font = ImageFont.truetype(str(FONT), 24)
    d.text((32, 24), "Invoices per month", font=font, fill="#f0f0f0")
    for x, color, name in ((730, "#65de9a", "paid"), (850, "#ffc044", "open")):
        d.rounded_rectangle((x, 32, x + 18, 50), 4, fill=color)
        d.text((x + 28, 24), name, font=font, fill="#a4a4a4")
    base, scale, step = 410, 4.1, 156
    for value in (0, 25, 50, 75):
        y = base - value * scale
        d.line((80, y, W - 32, y), fill="#2a2a2a", width=2)
        d.text((64, y), str(value), font=font, fill="#8a8a8a", anchor="rm")
    for n, (month, paid, late) in enumerate(MONTHS):
        x, top = 112 + n * step, base - paid * scale
        d.rectangle((x, top, x + 76, base), fill="#65de9a")
        d.rectangle((x, top - 4 - late * scale, x + 76, top - 4), fill="#ffc044")
        d.text((x + 38, base + 14), month, font=font, fill="#a4a4a4", anchor="ma")
    out = io.BytesIO()
    img.quantize(32, dither=Image.Dither.NONE).save(out, "PNG", optimize=True)
    return out.getvalue()


def sent(png: bytes) -> str:
    data = base64.b64encode(png).decode()
    parts = [data[i : i + 4096] for i in range(0, len(data), 4096)]
    keys = [f"a=T,f=100,q=2,c={COLS},r={ROWS},"] + [""] * (len(parts) - 1)
    more = [1] * (len(parts) - 1) + [0]
    return "".join(f"\x1b_G{k}m={m};{p}\x1b\\" for k, m, p in zip(keys, more, parts))


GREY, OK, BOLD, OFF = "\x1b[38;2;138;138;138m", "\x1b[32m● \x1b[0m", "\x1b[1;38;2;240;240;240m", "\x1b[0m"
LINES = [
    f"{GREY}> {OFF}Show me the invoices per month as a chart",
    "",
    f"{OK}{BOLD}Read{OFF}(data/invoices.csv)",
    f"{GREY}  └ Read 344 lines{OFF}",
    "",
    sent(chart()),
    "",
    f"{OK}December has 21 open invoices, more than twice as many as November.",
]
OUT.write_bytes(("\x1b[H\x1b[2J\x1b[3J\x1b[?25l" + "\r\n".join(LINES)).encode())
print(OUT.relative_to(ROOT), OUT.stat().st_size, "bytes")
