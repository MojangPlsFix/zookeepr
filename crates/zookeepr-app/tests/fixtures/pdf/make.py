#!/usr/bin/env python3
"""Writes the PDFs of the tests, all of our own making: `python3 make.py`.

report.pdf  three pages without a font in the file: text in the standard fonts, a chart, a picture, a page across. It
            stands with the files of the UI scenes.
japan.pdf   Japanese in a font and in encodings that are only named
locked.pdf  one page that opens with the password "zoo"
"""
import base64
import hashlib
import math
import struct
import zlib
from pathlib import Path

HERE = Path(__file__).parent
SCENES = HERE / "../../ui/fixtures/files/handbook/main/docs"


def stream(data, entries="", plain=False):
    """`plain`: in letters alone, as the scenes' files have to be."""
    packed = zlib.compress(data, 9)
    if plain:
        packed = base64.a85encode(packed, wrapcol=100) + b"~>"
    way = b"[/ASCII85Decode /FlateDecode]" if plain else b"/FlateDecode"
    return b"<< %s /Length %d /Filter %s >>\nstream\n%s\nendstream" % (entries.encode(), len(packed), way, packed)


def pdf(objects, trailer="", seal=lambda number, data: data):
    out = bytearray(b"%PDF-1.7\n")
    places = []
    for number, data in enumerate(objects, 1):
        places.append(len(out))
        data = data.encode() if isinstance(data, str) else data
        out += b"%d 0 obj\n%s\nendobj\n" % (number, seal(number, data))
    start = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for place in places:
        out += b"%010d 00000 n \n" % place
    out += b"trailer\n<< /Size %d /Root 1 0 R %s >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, trailer.encode(), start)
    return bytes(out)


def text(font, size, x, y, words, color="0.13 g"):
    words = words.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
    return f"BT /{font} {size} Tf {color} {x} {y} Td ({words}) Tj ET\n"


def report():
    lines = [
        "The harbor took in 1,204 ships this year, a tenth more than the year before.",
        "Most came at night, when the berths by the old crane stand empty, and left",
        "again before noon. The new lock pays for itself in its third winter.",
    ]
    first = text("Bold", 26, 72, 740, "Harbor report") + text("Sans", 11, 72, 718, "Year two, in numbers", "0.45 g")
    first += "0.8 G 0.5 w 72 704 m 523 704 l S\n"
    for at, line in enumerate(lines):
        first += text("Serif", 12, 72, 676 - 18 * at, line)
    first += text("Bold", 14, 72, 596, "Ships by month")
    for month, count in enumerate([58, 61, 80, 97, 118, 131, 140, 138, 121, 104, 84, 72]):
        x, high = 84 + 36 * month, count * 1.6
        first += f"0.27 0.47 0.75 rg {x} 330 24 {high:.1f} re f\n"
        first += text("Sans", 9, x + 7, 316, "JFMAMJJASOND"[month], "0.45 g")
        first += text("Sans", 8, x + 5, 334 + high, str(count), "0.45 g")
    first += "0.6 G 0.75 w 76 330 m 516 330 l S\n"
    first += text("Italic", 10, 72, 280, "Counted at the lock, both ways.", "0.45 g") + text("Sans", 9, 290, 40, "1", "0.45 g")

    second = text("Bold", 18, 72, 740, "How it is counted")
    code = ["for ship in lock:", "    if ship.enters:", "        total += 1", "print(total)"]
    second += "0.95 g 72 632 451 84 re f\n"
    for at, line in enumerate(code):
        second += text("Mono", 11, 84, 696 - 17 * at, line)
    second += text("Serif", 12, 72, 600, "The picture below is a picture, not a drawing: 160 by 80 pixels.")
    second += "q 360 0 0 180 72 400 cm /Photo Do Q\n" + text("Sans", 9, 290, 40, "2", "0.45 g")

    third = text("Bold", 18, 72, 520, "The lock, from above") + "0.27 0.47 0.75 RG 2 w\n"
    points = [(72 + x * 7, 280 + 90 * math.sin(x / 8) * math.exp(-x / 90)) for x in range(100)]
    third += f"{points[0][0]:.1f} {points[0][1]:.1f} m " + " ".join(f"{x:.1f} {y:.1f} l" for x, y in points[1:]) + " S\n"
    third += "0.85 0.33 0.24 RG 1 w [6 4] 0 d 72 280 m 770 280 l S [] 0 d\n" + text("Sans", 9, 415, 40, "3", "0.45 g")

    fonts = {"Sans": "Helvetica", "Bold": "Helvetica-Bold", "Serif": "Times-Roman", "Italic": "Times-Italic", "Mono": "Courier"}
    fonts = " ".join(f"/{name} << /Type /Font /Subtype /Type1 /BaseFont /{font} /Encoding /WinAnsiEncoding >>" for name, font in fonts.items())
    photo = b"".join(
        bytes((40 + x, 90 + y, 200 - x // 2 - y // 2)) if (y - 50) > 8 * math.sin(x / 9) else bytes((250 - y, 190 - y // 2, 120 + x // 4))
        for y in range(80) for x in range(160)
    )
    page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {}] /Contents {} 0 R >>"
    return pdf([
        "<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [3 0 R 5 0 R 7 0 R] /Count 3 /Resources << /Font << {fonts} >> /XObject << /Photo 9 0 R >> >> >>",
        page.format("595 842", 4), stream(first.encode(), plain=True),
        page.format("595 842", 6), stream(second.encode(), plain=True),
        page.format("842 595", 8), stream(third.encode(), plain=True),
        stream(photo, "/Type /XObject /Subtype /Image /Width 160 /Height 80 /ColorSpace /DeviceRGB /BitsPerComponent 8", plain=True),
    ])


def japan():
    words = "港の年次報告書"
    content = f"BT /Wide 32 Tf 60 220 Td <{words.encode('utf-16-be').hex()}> Tj ET\n"
    content += f"BT /Old 20 Tf 60 160 Td <{'入港した船は千二百四隻。'.encode('cp932').hex()}> Tj ET\n"
    font = "<< /Type /Font /Subtype /Type0 /BaseFont /{0}-{1} /Encoding /{1} /DescendantFonts [6 0 R] >>"
    fonts = "/Wide " + font.format("KozMinPr6N-Regular", "UniJIS-UTF16-H") + " /Old " + font.format("KozMinPr6N-Regular", "90ms-RKSJ-H")
    return pdf([
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 300] /Contents 4 0 R /Resources << /Font << {fonts} >> >> >>",
        stream(content.encode()),
        "<< /Type /FontDescriptor /FontName /KozMinPr6N-Regular /Flags 4 /FontBBox [-437 -340 1147 1317] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 742 /StemV 80 >>",
        "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /KozMinPr6N-Regular /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 6 >> /FontDescriptor 5 0 R /DW 1000 >>",
    ])


def rc4(key, data):
    box, j = list(range(256)), 0
    for i in range(256):
        j = (j + box[i] + key[i % len(key)]) % 256
        box[i], box[j] = box[j], box[i]
    out, i, j = bytearray(), 0, 0
    for byte in data:
        i = (i + 1) % 256
        j = (j + box[i]) % 256
        box[i], box[j] = box[j], box[i]
        out.append(byte ^ box[(box[i] + box[j]) % 256])
    return bytes(out)


def locked():
    """The oldest way a PDF is locked (PDF 1.7, 7.6.3, revision 2), which every reader knows."""
    fill = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")
    word, name, rights = (b"zoo" + fill)[:32], hashlib.md5(b"zookeepr").digest(), -4
    owner = rc4(hashlib.md5(word).digest()[:5], word)
    key = hashlib.md5(word + owner + struct.pack("<i", rights) + name).digest()[:5]

    def seal(number, data):
        if b"stream\n" not in data:
            return data
        head, rest = data.split(b"stream\n", 1)
        own = hashlib.md5(key + struct.pack("<I", number)[:3] + b"\0\0").digest()[:10]
        return head + b"stream\n" + rc4(own, rest[: -len(b"\nendstream")]) + b"\nendstream"

    font = "/Font << /Sans << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>"
    trailer = f"/ID [<{name.hex()}> <{name.hex()}>] /Encrypt << /Filter /Standard /V 1 /R 2 /P {rights} /O <{owner.hex()}> /U <{rc4(key, fill).hex()}> >>"
    return pdf([
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << {font} >> >>",
        stream(text("Sans", 24, 40, 100, "Secret").encode()),
    ], trailer, seal)


(SCENES / "report.pdf").write_bytes(report())
(HERE / "japan.pdf").write_bytes(japan())
(HERE / "locked.pdf").write_bytes(locked())
