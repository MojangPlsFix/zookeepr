# M0.B9: font licence clearance and font fixture

Date: 2026-12-14. Scope: M0.B9 plus the font/MIT texts of M0.B7. This is an engineering licence audit from upstream texts, not legal advice.

## Verdict

Bundling Geist (static Regular, Medium, SemiBold), JetBrains Mono (regular + italic variable files, static SemiBold) and Symbols Nerd Font Mono 3.5.1, unmodified, inside the Apache-2.0 `zookeepr-app`
binary is allowed. The licences are OFL-1.1 (Geist, JetBrains Mono), plus a per-glyph-set mix for the symbols font (CC BY 4.0, OFL-1.1,
Apache-2.0, MIT, Unlicense). Each one permits redistribution inside a larger work, including commercial and non-copyleft work, if the notices
in [Bundling requirements](#bundling-requirements) ship with the app. The clearance gate of D28 and ROADMAP §M0 passes. No glyph set has to be
removed.

The six font files are in `assets/fonts/`. ROADMAP §M0 also requires "the font fixture renders on every S3 platform before any font file is
committed", so **do not commit `assets/fonts/` until S3 has rendered `crates/zookeepr-testkit/fixtures/fonts/` on every platform**.

## Pinned files

| Font | Version | Upstream URL (archive, then member) | SHA-256 | Licence | Bundling verdict |
|---|---|---|---|---|---|
| Geist Regular 400 (UI, static) | font 1.900, release v1.10.0 (commit `19e90e6e903e70e266ea6ad7f545115bf65ee293`) | https://github.com/vercel/geist-font/releases/download/v1.10.0/geist-font-v1.10.0.zip (`d1d0044f445342e257e83689207d38c0ebb027906b37f353d31ffb773af13232`), member `geist-font/Geist/ttf/Geist-Regular.ttf` | file `bcfc822b25d278866568521de92385dc99b40bd2c3e99db954683d54bf600e70` (126 048 B) -> `assets/fonts/Geist-Regular.ttf` | OFL-1.1, no Reserved Font Name | Allowed; ship `licenses/Geist-OFL-1.1.txt` |
| Geist Medium 500 (UI, static) | same release | same archive, member `geist-font/Geist/ttf/Geist-Medium.ttf` | file `a611cc6c46d5d4276a0a48eaa74515770ef05370ed532110a3e555e1840fdc05` (127 660 B) -> `assets/fonts/Geist-Medium.ttf` | OFL-1.1, no Reserved Font Name | Allowed; same text |
| Geist SemiBold 600 (UI, static) | same release | same archive, member `geist-font/Geist/ttf/Geist-SemiBold.ttf` | file `a79334bea16e53922ead1025dc56417df7a01870f07727189f85c57a7ecd8fd1` (127 872 B) -> `assets/fonts/Geist-SemiBold.ttf` | OFL-1.1, no Reserved Font Name | Allowed; same text |
| JetBrains Mono Regular (terminal, variable `wght` 100-800) | 2.304 (commit `cd5227bd1f61dff3bbd6c814ceaf7ffd95e947d9`) | https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip (`6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf`), member `fonts/variable/JetBrainsMono[wght].ttf` | file `662a196d58f1183bf2d77428b6d5283fe3f45161ab021bea4036bc98e5cac016` (303 144 B) -> `assets/fonts/JetBrainsMono-Variable.ttf` | OFL-1.1, no Reserved Font Name | Allowed; ship `licenses/JetBrainsMono-OFL-1.1.txt` |
| JetBrains Mono Italic (terminal) | 2.304 | same archive, member `fonts/variable/JetBrainsMono-Italic[wght].ttf` | file `f115aaa12113718c02ce72864fe6823b87241bc23d3e44cf1220155f861063f2` (308 888 B) -> `assets/fonts/JetBrainsMono-Italic-Variable.ttf` | OFL-1.1, no Reserved Font Name | Allowed; same text |
| JetBrains Mono SemiBold (`type.weight_emphasis` mono text, AC-WT-03; added 2026-12-15) | 2.304 | same archive, member `fonts/ttf/JetBrainsMono-SemiBold.ttf` | file `1b3bfa1ed5665a4ce3f9feb68d2d4e40e70bf8b4b7d9a3edd418f321b4e166a0` (277 092 B) -> `assets/fonts/JetBrainsMono-SemiBold.ttf` | OFL-1.1, no Reserved Font Name | Allowed; same text |
| JetBrains Mono Bold (bold terminal text, AC-TERM-27; added 2026-12-29) | 2.304 | same archive, member `fonts/ttf/JetBrainsMono-Bold.ttf` | file `5590990c82e097397517f275f430af4546e1c45cff408bde4255dad142479dcb` (277 828 B) -> `assets/fonts/JetBrainsMono-Bold.ttf` | OFL-1.1, no Reserved Font Name | Allowed; same text |
| JetBrains Mono Bold Italic (bold terminal text, AC-TERM-27; added 2026-12-29) | 2.304 | same archive, member `fonts/ttf/JetBrainsMono-BoldItalic.ttf` | file `4039d5ce0ed225bf9c8b2c8c6436290ae2f356b7e90d70fa666227238324aa3b` (279 832 B) -> `assets/fonts/JetBrainsMono-BoldItalic.ttf` | OFL-1.1, no Reserved Font Name | Allowed; same text |
| Symbols Nerd Font Mono (icon fallback) | Nerd Fonts 3.5.1, name table `Symbols Nerd Font Mono 3.5.1` (commit `b894ea7803af6aade63d60a4381e006098ec9c4d`) | https://github.com/ryanoasis/nerd-fonts/releases/download/v3.5.1/NerdFontsSymbolsOnly.zip (`fdca3682534f6f65e1ccb2345b0362ccf67d9b8eca7c8025330946e93e2473bc`), member `SymbolsNerdFontMono-Regular.ttf` | file `fe471e538392f51910faab985fa8e192a39dd3426125edd15b71b3680df0e749` (2 610 012 B) -> `assets/fonts/SymbolsNerdFontMono-Regular.ttf` | aggregate, 15 glyph sets: CC BY 4.0, OFL-1.1, Apache-2.0, MIT, Unlicense (table below) | Allowed with the attribution in `licenses/symbols-nerd-font/NOTICE.md`; residual risks listed below |

Archive digests match the GitHub release `digest` fields (Geist, Nerd Fonts) and were hashed locally (all three). Total embedded size
3 603 624 B (3.4 MiB; the three static Geist files add 212 524 B over the variable file they replace), close to the "about 3.3 MB" of PLAN §Fonts. Hashes are also in `assets/fonts/SHA256SUMS`
(`sha256sum -c SHA256SUMS`). Files are byte-identical to upstream; only the JetBrains Mono and Symbols names changed (brackets removed), the Geist statics keep their upstream names.

Reproduce: `curl -LO <archive url>`, `unzip -p <archive> '<member>' | sha256sum`.

Geist ships as static files because GPUI 0.3.0 ignores variable-font weights (S3 fallback rerun, user decision): the UI selects 400, 500 and 600
from three files. The weights in use are exactly those: `ui-spec.toml [fonts]` has `weights = [400, 500]` and `weight_emphasis = 600`, and `tokens.css` imports
Geist `wght@400;500;600`; no Geist 700 is used (the 700 in `tokens.css` is JetBrains Mono bold), so Geist Bold is not bundled. Terminal text keeps the
JetBrains Mono variable files. The `licenses/Geist-OFL-1.1.txt` text is byte-identical to `OFL.txt` of the v1.10.0 archive, which also covers the statics.

Facts read from the files that matter to later tasks:

- All text fonts carry a copyright line and the OFL notice in their name table (IDs 0, 13, 14): Geist "Copyright 2024 The Geist Project
  Authors", JetBrains Mono "Copyright 2020 The JetBrains Mono Project Authors". The repository `OFL.txt` of Geist says 2026, its `LICENSE.txt`
  says "2023 Vercel, in collaboration with basement.studio"; both texts are in `licenses/`.
- JetBrains Mono is a variable font with one `wght` axis (100-800); the terminal needs 400 and bold. GPUI 0.3.0 registers only the variable
  files' default instance (400), so mono text at `type.weight_emphasis` painted at 400 (AC-WT-03). The static SemiBold (OS/2 `usWeightClass` 600,
  typographic family "JetBrains Mono") is bundled beside them (2026-12-15): it costs 277 KB of binary and nothing until it is shaped, and it
  needs no GPUI patch on either platform. Geist is bundled as three static files
  (no `fvar` table; OS/2 `usWeightClass` 400, 500, 600; name ID 5 "Version 1.900"; ID 1 "Geist", "Geist Medium" and "Geist SemiBold", ID 2 "Regular"),
  because GPUI 0.3.0 ignores variable-font weights. The Medium and SemiBold files are their own legacy families, so register them by file and request
  them by weight (or by the family names above), not as a style of `Geist`.
- JetBrains Mono: 1000 units/em, advance 600 (cell = 0.6 em). Geist: 1000 units/em.
- Symbols Nerd Font **Mono**: 2048 units/em, **every glyph advances 2048 (1.0 em)**, 10 624 codepoints, 10 627 glyphs, no Latin, no box
  drawing, no braille (box drawing U+2500, blocks U+2588 and braille U+2800 are absent, so they must be sprites, as D28 says). A 1.0 em advance is
  about 1.67 JetBrains Mono cells, so U1/U9 have to scale an icon down to fit one cell, or two cells when a blank follows.
- Present (checked in the cmap): `cod-claude` U+EC82, `cod-openai` U+EC81, `md-pi_box` U+F0400, `md-pi` U+F03FF, `cod-terminal` U+EA85, all 81
  codepoints of `ui-spec [icons]`/`curated`, and the five "rust" search hits of FIXTURES §3 with the expected names. The non-Mono
  `SymbolsNerdFont-Regular.ttf` is not used.

## Symbols Nerd Font Mono: the file's own licence

The font itself contains no licence statement: name ID 0 is "Copyright (c) 2016, Ryan McIntyre", there is no ID 13/14. The `LICENSE` in the
archive is MIT for Nerd Fonts' own work only. Nerd Fonts' `license-audit.md` and `src/glyphs/README.md` say the glyphs are an aggregate. I
classified all 10 624 codepoints by the destination ranges of the v3.5.1 `font-patcher` table; every one belongs to exactly one set.

| Set | Codepoints | Glyphs | Licence | Condition for us |
|---|---|---:|---|---|
| Material Design Icons | U+F0001-F1AF0 | 6896 | Apache-2.0 | licence text |
| Font Awesome Free 6.5.1 | U+ED00-F2FF | 1476 | CC BY 4.0 (icons) and OFL-1.1 (font files), RFN "Font Awesome" | attribution, change notice, OFL text |
| Devicons 2.17.0 | U+E700-E958 | 601 | MIT | notice |
| Codicons 0.0.45 | U+EA60-EC84 | 540 | CC BY 4.0 | attribution, change notice |
| Octicons 18.3.0 | U+F400-F533, 2665, 26A1 | 310 | MIT | notice |
| Weather Icons | U+E300-E3E3 | 228 | OFL-1.1 | OFL text; see risk 2 |
| Seti-UI + Nerd Fonts originals | U+E5FA-E6BB | 194 | MIT | notice |
| Font Awesome Extension | U+E200-E2A9 | 170 | MIT | notice |
| Font Logos | U+F300-F385 | 134 | Unlicense | none (trademarks) |
| Powerline Extra | U+E0A3, E0B4-E0D7, 2630 | 34 | MIT | notice |
| Hack extra glyphs (progress, heavy brackets) | U+EE00-EE0B, 276C-2771 | 18 | MIT | notice |
| Pomicons | U+E000-E00A | 11 | OFL-1.1, RFN "Pomicons" | OFL text; see risk 3 |
| Powerline Symbols | U+E0A0-E0A2, E0B0-E0B3 | 7 | MIT | notice |
| Power Symbols IEC | U+23FB-23FE, 2B58 | 5 | MIT | notice |

Findings against the sources named in `research/_factcheck-stack.md §Fonts`:

1. **Font Logos is not unlicensed.** Nerd Fonts' table still says "unlicensed", but `lukas-w/font-logos` has carried an Unlicense file since
   2016-03-10 (commit `0b10f1ca`; present at tag v1.3.0, the version Nerd Fonts lists). The file's own copyright line reads "2014-2026, Lukas W".
   The Unlicense permits any use. Only the logo trademarks remain, and zookeepr uses two (Ubuntu U+F31B, Arch U+F303) to name the matching
   distribution. Text saved as `symbols-nerd-font/FontLogos-Unlicense.txt`.
2. **Weather Icons** upstream declares OFL-1.1 in its README but ships no licence file, and the copy in the Nerd Fonts repo is a blank
   template (the placeholders `<dates>, <Erik Flowers>` are unfilled). The font file says "licensed under SIL OFL 1.1". 228 glyphs.
3. **Pomicons** is OFL-1.1 upstream (GitHub licence detection and `LICENSE`, "Copyright (c) 2021, Gabriele Lana ... with Reserved Font Name
   Pomicons"), but the source font's name table reads "Copyright (c) 2014 by Davide Bignotti. All rights reserved." 11 glyphs.
4. **Font Awesome**: Nerd Fonts patches from `FontAwesome.otf` (the desktop font of Font Awesome Free 6.5.1), so the font-file terms (OFL-1.1)
   apply as well as the CC BY 4.0 icon terms. The whole upstream `LICENSE.txt` is bundled, covering both.
5. **OFL section 5** requires that OFL font software, "in part or in whole", be distributed entirely under the OFL, while the file also
   contains MIT, Apache and CC BY material. The permissive licences allow sublicensing and relicensing of their parts, and the OFL FAQ allows embedding
   fonts in software and documents. Nerd Fonts itself, Herdr (non-Mono variant) and Orca (Mono WOFF2) ship the same aggregate. This is the one aggregate-licence ambiguity that
   no upstream text resolves; it is the same risk as in every product that ships a Nerd Font.

Residual risks (accepted for bundling, recorded so M5.B3 can revisit): risks 2, 3 and 5 above. None of the 81 codepoints zookeepr's own UI
uses (`ui-spec [icons]`, `curated`) falls in the Pomicons or Weather Icons ranges, so removing those 239 glyphs (U+E000-E00A, U+E300-E3E3), for
example with `pyftsubset` on a build-time copy, would cost nothing in the chrome. It would break D28's "embedded unmodified" and the glyph-search
count, so it stays the fallback if a rights holder objects. Fonts must never be renamed to "Font Awesome" or "Pomicons".

## Bundling requirements

Allowed in an Apache-2.0 app: the fonts are separate works embedded as data (`include_bytes!`), not derived from or linked with the
Apache-2.0 code, so the OFL's "bundled, embedded, redistributed and/or sold with any software" clause applies and Apache-2.0 imposes
nothing on them. Conditions we must meet:

1. **Ship every licence text and copyright notice with every copy** of the app (OFL section 2, MIT, Apache, CC BY): `licenses/` in the Linux
   tarball and the Windows zip, and in the generated `THIRD-PARTY-NOTICES` (M0.B7, M5.B3). Embedding the unmodified file also keeps the
   copyright and licence in the Geist and JetBrains Mono name tables.
2. **CC BY 4.0** (Codicons, Font Awesome): the creator, copyright, licence link and "adapted" notice in `licenses/symbols-nerd-font/NOTICE.md`
   must reach the user; reuse that table in `THIRD-PARTY-NOTICES`.
3. **OFL**: never sell a font by itself, never use a Reserved Font Name for a modified font, never use the authors' names to promote
   zookeepr. If a font is ever modified or subset it becomes a Modified Version and must stay under the OFL.
4. **Apache-2.0 (Material Design Icons)**: licence text, no NOTICE file upstream.
5. **Fonts are unmodified** (D28). Changing a font file changes this audit.
6. No font licence requires source disclosure for the app. The app's `LICENSE` stays Apache-2.0; add the fonts to the `inventory` of
   `THIRD-PARTY-NOTICES`.

## Other B7 texts

| Component | Version pin | Text file | Source (commit) | Licence |
|---|---|---|---|---|
| libghostty-vt | 1.1.0 = ghostty tag `vt-1.1.0`, commit `58deb5fb92503433c9da25047f9e7932b0ef1a2c` | `licenses/libghostty-vt-MIT.txt` (SHA-256 `386211873e5b7a02f663ae4d7adf96285999f91608f8f9f31fecfd0f4095e6f1`) | https://raw.githubusercontent.com/ghostty-org/ghostty/vt-1.1.0/LICENSE | MIT, Copyright (c) 2024 Mitchell Hashimoto, Ghostty contributors |
| ConPTY (`Microsoft.Windows.Console.ConPTY`) | 1.24.260710001 (nupkg SHA-256 `175640566a3b59c4b132070ee96c2c77e5ab7edd2e92732a5eb3610bbf63d90e`, https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/1.24.260710001/microsoft.windows.console.conpty.1.24.260710001.nupkg); newest stable 1.25.261109001 has nupkg `3d77f535df848e44225c2a8912ac844fecb23f3057732b639f3034b587496f09` | `licenses/ConPTY-MIT.txt` (`5d177f23ecfeb0ea8e050b6a5a16355e1ae9a0b286436ca8f83ed08b3795be6b`), `licenses/ConPTY-NOTICE.md` (`e7fbaadee6ab20c28b87730a510ee5f5815d8fb4bd88d1d54d282dc2a74c0726`) | microsoft/terminal tag `v1.24.11911.0`, commit `5a830b2bf7c053d5c7ac22208fe5a346cb5dd3dc` (committed 2026-07-10, the date in the package version) | MIT (nuspec: `<license type="expression">MIT`, "(c) Microsoft Corporation") |

- The nupkg contains no licence or NOTICE file; the texts come from the Terminal repository that builds `conpty.dll` and `OpenConsole.exe`.
  `LICENSE` and `NOTICE.md` are byte-identical at `v1.24.11911.0` and at the 1.25 stable commit `f88b209f` (`v1.25.3131.0`), so the S4 version
  choice does not change these files. `NOTICE.md` lists the third-party components of the Terminal repository that OpenConsole is built from;
  ship it whole, as the ROADMAP asks.
- libghostty-vt's own bundled Zig dependencies (simdutf, highway, uucode, ...) are not in this task; M5.B3 adds them from `deps/libghostty-vt.txt`.

## Font fixture

Files in `crates/zookeepr-testkit/fixtures/fonts/` (FIXTURES.md names no location for `s-font-fixture`, so the testkit path of the assignment is
used):

- `font-fixture.vt`: a VT stream (UTF-8 with real ESC bytes, hidden cursor, one `CSI r;c H` per cell run) for an 80 x 25 grid. Rows: harness icons
  (claude U+EC82, codex U+EC81, omp U+F0400, pi U+F03FF, shell U+EA85), PUA icons (U+F0256, U+F03D2, U+EBB5, U+E70F, U+F31B, U+F17C), powerline
  U+E0B0-E0B3 on coloured cells, 21 box-drawing glyphs, 8 blocks, 6 braille cells, the ligature candidates `-> != == === <= >= =>`, and
  "feat/login ↑2 ↓1" in JetBrains Mono regular and italic. Each glyph group appears twice: **tight** (glyph, then `|`: 1 cell) and **spaced**
  (glyph, blank, `|`: icons fit 2 cells, sprites stay 1). That gives every group both widths.
- `manifest.toml`: 100 `[[glyph]]` entries (codepoint, Symbols glyph name, set, row, column, `vt_width` = 1, expected `cells` 1 or 2, `render`
  = `icon-fit` or `sprite`), 9 `[[text]]` entries, `[[row]]` labels mapped to the FIXTURES.md row numbers, the three non-grid `[[surface]]`
  rows (14 px chrome harness icons, Geist 11/12/13/15 x 400/500/600 "Projects 3 · 42%", JetBrains Mono 12 px), `[[scale]]` for 100/125/150/200 %
  (nominal unrounded font/cell/line values; snapping is M1.U7's decision), `[metrics]` (icon advance 1.0 em, cell 0.6 em), `[checks]`
  (no notdef, no ligatures, sprites edge to edge, icon ink inside its cells, `cells` independent of scale, no system fonts) and the four
  `[[font]]` files with their SHA-256.

Checked with a throwaway script: the manifest parses (`tomllib`); replaying `font-fixture.vt` through a CUP/SGR/text interpreter puts every
manifest codepoint and text at its stated row and column, followed by a blank or `|` as the placement says; the font hashes match the files;
every icon, powerline and `↑ ↓` codepoint exists in the font that has to draw it.

## Gaps

- Not yet rendered: S3 must draw the fixture on WSLg Wayland/X11 and Windows and attach the result before `assets/fonts/` is committed
  (see [Verdict](#verdict)).
- GPUI 0.3.0 ignores variable-font weights, so Geist is static; JetBrains Mono bold selection from the variable file still has to be shown by S3.
- Per-glyph provenance inside Nerd Fonts is taken from its patcher table and READMEs; Weather Icons and Pomicons carry the upstream
  ambiguities listed above, and I could not remove them from upstream sources.
- A lawyer has not reviewed the aggregate (risk 5).
