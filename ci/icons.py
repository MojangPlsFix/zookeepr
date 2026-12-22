#!/usr/bin/env python3
"""M5.B5 icon assets: `ci/icons.py build` renders assets/icons/ from docs/mockups/logo/*.svg, `check` verifies them.

Standard library only (no rsvg/inkscape/ImageMagick on the dev or CI images). Every 16 px output is the hand-drawn
pixel SVG's `<rect>` grid, never a downscale; other sizes rasterize the vector marks with a small renderer covering
exactly the subset those files use (paths M/L/H/V/C/A/Z, round-joined strokes, `<mask>`), 6x6 supersampled.
"""
import math
import re
import struct
import sys
import zlib
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOGO = ROOT / "docs/mockups/logo"
OUT = ROOT / "assets/icons"
SS = 15  # supersampling per axis: 3840 samples, divisible by every output size but 512 (the README image is 480)
HICOLOR = [16, 24, 32, 48, 64, 128, 256]  # metrics.logo.hicolor_sizes
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]  # metrics.logo.ico_sizes
TOAST_PX, TOAST_SCALE, TOAST_MARGIN = 256, 10, 48  # white Huddle on the tile, the 16 px grid at 10x
TRAY_SIZES = [16, 20, 24, 32]  # metrics.logo.tray_sizes: one strip PNG per variant, left to right, top-aligned
TILE_R = 56            # the tile's corner radius in the 256 view box
MARK_K, MARK_OFF = 0.75, 32.0  # the mark on the tile: scale and offset in the 256 view box
XF = (1.0, 0.0, 0.0)   # (scale, x offset, y offset) applied by scale_pts/paint; set while rendering the mark on the tile
TILE_PATH = (f"M{TILE_R} 0H{256 - TILE_R}A{TILE_R} {TILE_R} 0 0 1 256 {TILE_R}V{256 - TILE_R}"
             f"A{TILE_R} {TILE_R} 0 0 1 {256 - TILE_R} 256H{TILE_R}A{TILE_R} {TILE_R} 0 0 1 0 {256 - TILE_R}"
             f"V{TILE_R}A{TILE_R} {TILE_R} 0 0 1 {TILE_R} 0Z")


# ---- PNG / ICO writers -------------------------------------------------------------------------------------
def png(w, h, rgba):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))
    raw = b"".join(b"\0" + bytes(rgba[y * w * 4:(y + 1) * w * 4]) for y in range(h))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def png_size(data):
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    return struct.unpack(">II", data[16:24])


def canon(data):
    """What an asset shows, independent of the zlib build that compressed it (zlib-ng and stock zlib write different
    bytes for the same pixels): a PNG's header and inflated image data, an ICO's entries in that form, else the bytes."""
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        pos, ihdr, idat = 8, b"", b""
        while pos < len(data):
            (n,) = struct.unpack(">I", data[pos:pos + 4])
            kind, body = data[pos + 4:pos + 8], data[pos + 8:pos + 8 + n]
            if kind == b"IHDR":
                ihdr = body
            elif kind == b"IDAT":
                idat += body
            pos += 12 + n
        return ("png", ihdr, zlib.decompress(idat))
    if data[:4] == b"\0\0\1\0":
        (count,) = struct.unpack("<H", data[4:6])
        entries = []
        for i in range(count):
            size, _, _, _, _, _, length, offset = struct.unpack("<BBBBHHII", data[6 + 16 * i:22 + 16 * i])
            entries.append((size, canon(data[offset:offset + length])))
        return ("ico", entries)
    return ("raw", data)


def negative(data):
    """The PNG `data` of `png` with every colour inverted, its alpha kept."""
    w, h = png_size(data)
    _, _, raw = canon(data)
    px = bytearray()
    for y in range(h):
        row = raw[y * (w * 4 + 1) + 1:(y + 1) * (w * 4 + 1)]
        px += bytes(v if i % 4 == 3 else 255 - v for i, v in enumerate(row))
    return png(w, h, px)


def ico(images):
    head = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, blobs = b"", b""
    for size, data in images:
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    return head + entries + blobs


# ---- 16 px pixel SVGs --------------------------------------------------------------------------------------
def grid16(path):
    svg = Path(path).read_text()
    assert 'viewBox="0 0 16 16"' in svg, f"{path}: not a 16x16 view box"
    cells = set()
    for m in re.finditer(r"<rect([^>]*)/>", svg):
        a = {k: int(v) for k, v in re.findall(r'(x|y|width|height)="(\d+)"', m.group(1))}
        assert set(a) == {"x", "y", "width", "height"} and a["x"] + a["width"] <= 16 and a["y"] + a["height"] <= 16
        cells |= {(x, y) for y in range(a["y"], a["y"] + a["height"]) for x in range(a["x"], a["x"] + a["width"])}
    return cells


def tile_rows():
    cv = Canvas()
    for pts, _ in parse_path(TILE_PATH):
        cv.polygon([scale_pts(pts)])
    return cv.rows


def tile16(cells):
    """16 px app icon: the pixel mark in white on black, corner pixels cut unless the mark uses them."""
    px = bytearray(16 * 16 * 4)
    for y in range(16):
        for x in range(16):
            corner = (x in (0, 15)) and (y in (0, 15))
            o = (y * 16 + x) * 4
            if (x, y) in cells:
                px[o:o + 4] = b"\xff\xff\xff\xff"
            elif not corner:
                px[o:o + 4] = b"\x00\x00\x00\xff"
    return png(16, 16, px)


def toast_png(cells):
    """The Huddle grid (10x, white) on the rounded black tile, transparent outside the tile."""
    n, px = TOAST_PX, bytearray(TOAST_PX * TOAST_PX * 4)
    b = len(tile_rows()) // n
    tr = tile_rows()
    block = (1 << b) - 1
    for y in range(n):
        for x in range(n):
            a = sum(((tr[y * b + k] >> (x * b)) & block).bit_count() for k in range(b))
            cx, cy = x - TOAST_MARGIN, y - TOAST_MARGIN
            on = cx >= 0 and cy >= 0 and (cx // TOAST_SCALE, cy // TOAST_SCALE) in cells
            c = 255 if on else 0
            px[(y * n + x) * 4:(y * n + x) * 4 + 4] = bytes((c, c, c, round(255 * a / (b * b))))
    return png(n, n, px)


# ---- tiny vector renderer (the subset the logo SVGs use) ---------------------------------------------------
class Canvas:
    """Coverage as one Python int per row (bit x = sample x set); the master is 256*SS samples square. All
    coordinates are in sample units (view-box units times SS)."""
    def __init__(self):
        self.n = 256 * SS
        self.rows = [0] * self.n

    def span(self, y, x0, x1):
        a, b = max(0, math.ceil(x0 - 0.5)), min(self.n - 1, math.ceil(x1 - 0.5) - 1)
        if b >= a:
            self.rows[y] |= ((1 << (b - a + 1)) - 1) << a

    def rows_of(self, ys):
        lo, hi = min(ys), max(ys)
        return range(max(0, math.ceil(lo - 0.5)), min(self.n - 1, math.ceil(hi - 0.5) - 1) + 1)

    def polygon(self, polys):  # nonzero winding over all subpaths
        edges = [(p[i], p[(i + 1) % len(p)]) for p in polys if len(p) > 1 for i in range(len(p))]
        if not edges:
            return
        for y in self.rows_of([pt[1] for e in edges for pt in e]):
            sy, xs = y + 0.5, []
            for (ax, ay), (bx, by) in edges:
                if (ay <= sy) != (by <= sy):
                    xs.append((ax + (sy - ay) / (by - ay) * (bx - ax), 1 if by > ay else -1))
            xs.sort()
            wind = 0
            for i, (x, d) in enumerate(xs[:-1]):
                wind += d
                if wind:
                    self.span(y, x, xs[i + 1][0])

    def circle(self, cx, cy, r):
        for y in self.rows_of([cy - r, cy + r]):
            dy = y + 0.5 - cy
            if abs(dy) < r:
                w = math.sqrt(r * r - dy * dy)
                self.span(y, cx - w, cx + w)

    def stroke(self, pts, width, closed, caps):
        r = width / 2
        segs = list(zip(pts, pts[1:] + ([pts[0]] if closed else [])))
        for (ax, ay), (bx, by) in segs:
            dx, dy = bx - ax, by - ay
            d = math.hypot(dx, dy)
            if d == 0:
                continue
            nx, ny = -dy / d * r, dx / d * r
            self.polygon([[(ax + nx, ay + ny), (bx + nx, by + ny), (bx - nx, by - ny), (ax - nx, ay - ny)]])
        for i, (x, y) in enumerate(pts):  # round joins; round caps at open ends
            if closed or caps or 0 < i < len(pts) - 1:
                self.circle(x, y, r)


def arc_points(x1, y1, rx, ry, rot, fa, fs, x2, y2):
    if (x1, y1) == (x2, y2):
        return []
    if rx == 0 or ry == 0:
        return [(x2, y2)]
    phi = math.radians(rot)
    c, s = math.cos(phi), math.sin(phi)
    dx, dy = (x1 - x2) / 2, (y1 - y2) / 2
    x1p, y1p = c * dx + s * dy, -s * dx + c * dy
    rx, ry = abs(rx), abs(ry)
    lam = x1p ** 2 / rx ** 2 + y1p ** 2 / ry ** 2
    if lam > 1:
        rx, ry = rx * math.sqrt(lam), ry * math.sqrt(lam)
    num = rx ** 2 * ry ** 2 - rx ** 2 * y1p ** 2 - ry ** 2 * x1p ** 2
    den = rx ** 2 * y1p ** 2 + ry ** 2 * x1p ** 2
    k = (-1 if fa == fs else 1) * math.sqrt(max(0, num / den))
    cxp, cyp = k * rx * y1p / ry, -k * ry * x1p / rx
    cx, cy = c * cxp - s * cyp + (x1 + x2) / 2, s * cxp + c * cyp + (y1 + y2) / 2
    ang = lambda ux, uy, vx, vy: math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
    t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if not fs and dt > 0:
        dt -= 2 * math.pi
    elif fs and dt < 0:
        dt += 2 * math.pi
    steps = max(8, int(abs(dt) * max(rx, ry) * SS / 3))
    out = []
    for i in range(1, steps + 1):
        t = t1 + dt * i / steps
        ex, ey = rx * math.cos(t), ry * math.sin(t)
        out.append((c * ex - s * ey + cx, s * ex + c * ey + cy))
    return out


def parse_path(d):
    """Subpaths as (points, closed)."""
    toks = re.findall(r"[MmLlHhVvCcAaZz]|-?\d*\.?\d+(?:e-?\d+)?", d)
    subs, cur, i, cmd = [], None, 0, None
    x = y = sx = sy = 0.0
    def num(n):
        nonlocal i
        v = [float(t) for t in toks[i:i + n]]
        i += n
        return v
    while i < len(toks):
        if re.match(r"[A-Za-z]", toks[i]):
            cmd = toks[i]
            i += 1
        rel = cmd.islower()
        k = cmd.upper()
        if k == "Z":
            if cur:
                subs.append((cur, True))
            cur, x, y = None, sx, sy
            continue
        if k == "M":
            a, b = num(2)
            x, y = (x + a, y + b) if rel else (a, b)
            sx, sy = x, y
            if cur:
                subs.append((cur, False))
            cur = [(x, y)]
            cmd = "l" if rel else "L"
            continue
        if cur is None:
            cur = [(x, y)]
        if k == "L":
            a, b = num(2)
            x, y = (x + a, y + b) if rel else (a, b)
            cur.append((x, y))
        elif k == "H":
            (a,) = num(1)
            x = x + a if rel else a
            cur.append((x, y))
        elif k == "V":
            (a,) = num(1)
            y = y + a if rel else a
            cur.append((x, y))
        elif k == "C":
            v = num(6)
            if rel:
                v = [v[j] + (x if j % 2 == 0 else y) for j in range(6)]
            (x1, y1, x2, y2, x3, y3) = v
            for j in range(1, 25):
                t = j / 24
                u = 1 - t
                cur.append((u**3 * x + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t**3 * x3,
                            u**3 * y + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t**3 * y3))
            x, y = x3, y3
        elif k == "A":
            rx, ry, rot, fa, fs, a, b = num(7)
            ex, ey = (x + a, y + b) if rel else (a, b)
            cur += arc_points(x, y, rx, ry, rot, int(fa), int(fs), ex, ey)
            x, y = ex, ey
    if cur:
        subs.append((cur, False))
    return subs


def scale_pts(pts):
    k, ox, oy = XF
    return [((px * k + ox) * SS, (py * k + oy) * SS) for px, py in pts]


def paint(canvas, el, default_fill=True):
    """Draws one <path>/<rect> element's fill and stroke into the canvas (all black in these files)."""
    if el.tag.endswith("rect"):
        x, y, w, h = (float(el.get(k)) for k in ("x", "y", "width", "height"))
        subs = [([(x, y), (x + w, y), (x + w, y + h), (x, y + h)], True)]
    else:
        subs = parse_path(el.get("d"))
    if el.get("fill", "#000" if default_fill else "none") != "none":
        canvas.polygon([scale_pts(p) for p, _ in subs])
    if el.get("stroke") and el.get("stroke") != "none":
        w = float(el.get("stroke-width", 1)) * SS * XF[0]
        for pts, closed in subs:
            canvas.stroke(scale_pts(pts), w, closed, el.get("stroke-linecap") == "round")


def render_svg(path):
    """The 256x256 vector mark as a coverage master (list of row ints). Supports one `<g transform="translate()">`
    wrapper (the Huddle mark), `<g mask>` groups, and bare paths."""
    global XF
    ns = "{http://www.w3.org/2000/svg}"
    root = ET.parse(path).getroot()
    saved = XF
    top = root
    wrap = [g for g in root.findall(ns + "g") if g.get("mask") is None]
    if wrap:
        top = wrap[0]
        m = re.fullmatch(r"translate\(([-\d.]+) ([-\d.]+)\)", top.get("transform", "translate(0 0)"))
        XF = (XF[0], XF[1] + XF[0] * float(m.group(1)), XF[2] + XF[0] * float(m.group(2)))
    masks = {}
    for mk in top.iter(ns + "mask"):
        cv = Canvas()
        for el in list(mk)[1:]:  # first child: the white backdrop
            paint(cv, el)
        masks[mk.get("id")] = cv
    total = Canvas()
    full = (1 << total.n) - 1
    for g in top.findall(ns + "g"):
        cv = Canvas()
        for el in g:
            paint(cv, el)
        hole = masks[re.search(r"#(\w+)", g.get("mask")).group(1)]
        for y in range(total.n):
            total.rows[y] |= cv.rows[y] & ~hole.rows[y] & full
    for el in top.findall(ns + "path"):
        paint(total, el)
    XF = saved
    return total.rows


def tile_icon(size, mark_rows, tile):
    """White mark (coverage `mark_rows`) on the black tile (`tile`) as straight-alpha RGBA."""
    n = len(tile)
    assert n % size == 0, size
    b = n // size
    block = (1 << b) - 1
    px = bytearray(size * size * 4)
    for oy in range(size):
        for ox in range(size):
            t = m = 0
            for k in range(oy * b, (oy + 1) * b):
                t += ((tile[k] >> (ox * b)) & block).bit_count()
                m += ((mark_rows[k] >> (ox * b)) & block).bit_count()
            if t:
                o = (oy * size + ox) * 4
                c = round(255 * m / t)
                px[o:o + 4] = bytes((c, c, c, round(255 * t / (b * b))))
    return png(size, size, px)


def downsample(rows, size, rgb):
    """Box-filters the master to size x size RGBA pixels (straight alpha)."""
    n = len(rows)
    assert n % size == 0, size
    b = n // size
    block = (1 << b) - 1
    px = bytearray(size * size * 4)
    for oy in range(size):
        sub = rows[oy * b:(oy + 1) * b]
        for ox in range(size):
            cnt = sum(((r >> (ox * b)) & block).bit_count() for r in sub)
            if cnt:
                o = (oy * size + ox) * 4
                px[o:o + 4] = bytes((*rgb, round(255 * cnt / (b * b))))
    return px


def tray_strip(cells, rows, rgb):
    """The Huddle tray rasters side by side (TRAY_SIZES, left to right, top-aligned, transparent below the
    shorter ones); the 16 px one is the hand-drawn grid, the others rasterize the vector Huddle."""
    w, h = sum(TRAY_SIZES), max(TRAY_SIZES)
    out = bytearray(w * h * 4)
    x0 = 0
    for size in TRAY_SIZES:
        if size == 16:
            px = bytearray(16 * 16 * 4)
            for x, y in cells:
                px[(y * 16 + x) * 4:(y * 16 + x) * 4 + 4] = bytes((*rgb, 255))
        else:
            px = downsample(rows, size, rgb)
        for y in range(size):
            o = (y * w + x0) * 4
            out[o:o + size * 4] = px[y * size * 4:(y + 1) * size * 4]
        x0 += size
    return png(w, h, out)


def tile_svg(svg):
    """The vector mark, white, scaled onto the black rounded tile (masks keep their black cut shapes)."""
    i = svg.rindex("</defs>") + len("</defs>")
    body = svg[i:].replace('stroke="#000"', 'stroke="#fff"')
    defs = svg[:i]
    start = defs.index(">") + 1
    defs_open = defs[:start].replace('fill="#000"', 'fill="#fff"')
    t = f"translate({MARK_OFF:g} {MARK_OFF:g}) scale({MARK_K:g})"
    tile = f'<path d="{TILE_PATH}" fill="#000"/>'
    return (defs_open + tile + f'<g transform="{t}">' + defs[start:] + body[:body.rindex("</svg>")]
            + "</g></svg>\n")


# ---- build / check -----------------------------------------------------------------------------------------
def outputs():
    global XF
    XF = (MARK_K, MARK_OFF, MARK_OFF)
    mark_rows = render_svg(LOGO / "zookeepr-mark.svg")
    XF = (1.0, 0.0, 0.0)
    tile = tile_rows()
    mark16 = grid16(LOGO / "zookeepr-mark-16.svg")
    tray16 = grid16(LOGO / "zookeepr-tray-16.svg")
    out = {}
    def mark(size):
        return tile16(mark16) if size == 16 else tile_icon(size, mark_rows, tile)
    for s in HICOLOR:
        out[f"hicolor/{s}x{s}/apps/zookeepr.png"] = mark(s)
    out["hicolor/scalable/apps/zookeepr.svg"] = tile_svg((LOGO / "zookeepr-mark.svg").read_text()).encode()
    out["zookeepr.ico"] = ico([(s, mark(s)) for s in ICO_SIZES])
    out["zookeepr-dev.ico"] = ico([(s, negative(mark(s))) for s in ICO_SIZES])  # test builds (AC-TRAY-27)
    tray_rows = render_svg(LOGO / "zookeepr-tray.svg")
    out["tray-dark.png"] = tray_strip(tray16, tray_rows, (255, 255, 255))   # white, for dark taskbars
    out["tray-light.png"] = tray_strip(tray16, tray_rows, (0, 0, 0))        # black, for light taskbars
    out["zookeepr-toast.png"] = toast_png(tray16)
    out["zookeepr-readme.png"] = tile_icon(480, mark_rows, tile)  # README image
    return out


def build():
    for rel, data in outputs().items():
        p = OUT / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
    print(f"wrote {sum(1 for p in OUT.rglob('*') if p.is_file())} files under assets/icons")


def zip_icons_match_spec():
    """The Windows zip's `icons\\` list in ci/dist-manifest.py equals `metrics.logo.windows_zip_icons` (AC-TRAY-26)."""
    import importlib.util
    import tomllib

    spec_path = ROOT / "ci/dist-manifest.py"
    loader = importlib.util.spec_from_file_location("dist_manifest", spec_path)
    manifest = importlib.util.module_from_spec(loader)
    loader.loader.exec_module(manifest)
    zipped = sorted(e.removeprefix("icons/") for e in manifest.expected("windows") if e.startswith("icons/"))
    ui = tomllib.loads((ROOT / "docs/ui/ui-spec.toml").read_text(encoding="utf-8"))
    listed = sorted(ui["metrics"]["logo"]["windows_zip_icons"])
    return [] if zipped == listed else [f"zip icons\\ {zipped} != metrics.logo.windows_zip_icons {listed}"]


def check():
    bad = zip_icons_match_spec()
    want = outputs()
    for rel, data in want.items():
        p = OUT / rel
        if not p.is_file():
            bad.append(f"missing {rel}")
        elif canon(p.read_bytes()) != canon(data):
            bad.append(f"stale {rel} (run just icons)")
    extra = {str(p.relative_to(OUT)) for p in OUT.rglob("*") if p.is_file()} - set(want)
    bad += [f"unexpected {e}" for e in sorted(extra)]
    for rel in want:
        p = OUT / rel
        if rel.endswith(".png") and p.is_file():
            dims = png_size(p.read_bytes())
            m = re.search(r"(\d+)x\1/", rel)
            exp = {"tray-dark.png": (sum(TRAY_SIZES), max(TRAY_SIZES)),
                   "tray-light.png": (sum(TRAY_SIZES), max(TRAY_SIZES)), "zookeepr-toast.png": (TOAST_PX,) * 2,
                   "zookeepr-readme.png": (480, 480)}.get(rel, (int(m.group(1)),) * 2 if m else None)
            if dims != exp:
                bad.append(f"{rel}: size {dims}, want {exp}")
    ic = OUT / "zookeepr.ico"
    if ic.is_file():
        d = ic.read_bytes()
        count = struct.unpack("<H", d[4:6])[0]
        sizes = sorted((d[6 + 16 * i] or 256) for i in range(count))
        if sizes != ICO_SIZES:
            bad.append(f"zookeepr.ico sizes {sizes}, want {ICO_SIZES}")
    if bad:
        print("\n".join(bad), file=sys.stderr)
        sys.exit(1)
    print("icons ok")


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in ("build", "check"):
        sys.exit("usage: ci/icons.py build|check")
    build() if sys.argv[1] == "build" else check()
