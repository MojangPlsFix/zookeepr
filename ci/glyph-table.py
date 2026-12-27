#!/usr/bin/env python3
"""Regenerates the Edit modal's glyph-name table (M2.U5, AC-MODAL-14/15) from the bundled font's release.

Input: `glyphnames.json` of the exact Nerd Fonts release bundled as `assets/fonts/SymbolsNerdFontMono-Regular.ttf`
(https://raw.githubusercontent.com/ryanoasis/nerd-fonts/v<version>/glyphnames.json). Output:
`crates/zookeepr-app/assets/glyphnames.deflate`, raw DEFLATE of `name<TAB>hexcode<LF>` lines sorted by name, which
`vm/edit/glyphs.rs` inflates on the first Custom icon search.

Usage: ci/glyph-table.py <glyphnames.json> [expected version, default 3.5.1]
"""

import json
import pathlib
import sys
import zlib

OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/zookeepr-app/assets/glyphnames.deflate"


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    want = sys.argv[2] if len(sys.argv) > 2 else "3.5.1"
    names = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
    version = names.pop("METADATA", {}).get("version")
    if version != want:
        print(f"glyphnames.json is release {version}, expected {want}", file=sys.stderr)
        return 1
    rows = sorted((name, glyph["code"].lower()) for name, glyph in names.items())
    text = "".join(f"{name}\t{code}\n" for name, code in rows).encode("utf-8")
    deflate = zlib.compressobj(9, zlib.DEFLATED, -15)
    packed = deflate.compress(text) + deflate.flush()
    OUT.write_bytes(packed)
    print(f"{len(rows)} glyphs, {len(text)} bytes, {len(packed)} bytes compressed -> {OUT}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
