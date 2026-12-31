# Bundled licence texts

Verbatim upstream texts for components that zookeepr redistributes. They ship with every release (`licenses/` in the Linux tarball and
the Windows zip) next to `LICENSE` and `THIRD-PARTY-NOTICES`. Audit and hashes: `docs/spikes/fonts.md`. `SHA256SUMS` pins every text below,
`fonts.toml` records the upstream source, SHA-256 and licence texts of every file in `assets/fonts/`; `just licenses-check` verifies both.

| File | Component | Pinned source |
|---|---|---|
| `libghostty-vt-MIT.txt` | libghostty-vt 1.1.0 | https://github.com/ghostty-org/ghostty/blob/58deb5fb92503433c9da25047f9e7932b0ef1a2c/LICENSE (tag `vt-1.1.0`) |
| `libghostty-vt-deps/` | The Zig packages and vendored source libghostty-vt 1.1.0 is built from (`deps/libghostty-vt.txt` of its source release, plus simdutf): aro, highway, simdutf, translate_c, uucode, wuffs. `aro-Unicode-3.0.txt` also covers uucode's Unicode data | the package tarballs `libghostty-vt-1.1.0-deps.tar.gz` and `libghostty-vt-1.1.0.tar.gz` pinned in `just fetch`; each text is the package's own licence file |
| `AWS-LC-LICENSE.txt` | AWS-LC, the C and assembly source in the crate `aws-lc-sys` 0.48.0 | `LICENSE` of that crate (`Cargo.lock` pins its hash) |
| `Foxit-fonts-PDFium-BSD-3-Clause.txt` | The 14 standard fonts of a PDF, from PDFium, embedded by the crate `hayro-font` 0.6.0 | `assets/LICENSE_FOXIT` of that crate (`Cargo.lock` pins its hash) |
| `Adobe-CMaps-BSD-3-Clause.txt` | Adobe's tables of the Chinese, Japanese and Korean encodings of a PDF, embedded by the crate `hayro-cmap` 0.1.2 | `assets/LICENSE.txt` of that crate |
| `merman/` | Code from other projects inside the `merman` crates 0.13.1, those parts that our features build | the crates' `THIRD_PARTY_LICENSES/` (`Cargo.lock` pins their hashes); their `THIRD_PARTY_NOTICES.md` name each upstream's commit |
| `wayland/` | The copyright notices (HPND-sell-variant) of the Wayland protocol descriptions that the Linux app has code of: wlr layer shell, text input v3, pointer gestures | the `<copyright>` block of the protocol's XML in the crates `wayland-protocols-wlr` 0.3.12 and `wayland-protocols` 0.32.13 |
| `crates/` | Notices that other crates ship beside their own licence: htmlize's entity list, third-party code of atomic-waker (the same text in futures-lite), parking and uds_windows, the Unicode data of regex-syntax | the file of that name in the crate (`Cargo.lock` pins its hash) |
| `ConPTY-MIT.txt` | Microsoft.Windows.Console.ConPTY 1.25.261221001 (`conpty.dll`, `OpenConsole.exe`) | https://github.com/microsoft/terminal/blob/b0ed9a1e1dbf715edf6f9188882cea3901037a51/LICENSE (tag `v1.25.3551.0`) |
| `ConPTY-NOTICE.md` | same; third-party notices of the Terminal repository that OpenConsole is built from | https://github.com/microsoft/terminal/blob/b0ed9a1e1dbf715edf6f9188882cea3901037a51/NOTICE.md |
| `Geist-OFL-1.1.txt` | Geist static fonts 1.900 (Regular, Medium, SemiBold; release v1.10.0) | `OFL.txt` inside https://github.com/vercel/geist-font/releases/download/v1.10.0/geist-font-v1.10.0.zip |
| `Geist-LICENSE-2023-Vercel.txt` | same; the repository's `LICENSE.txt` (older copyright line, same OFL 1.1) | https://github.com/vercel/geist-font/blob/v1.10.0/LICENSE.txt |
| `JetBrainsMono-OFL-1.1.txt` | JetBrains Mono 2.304 | https://github.com/JetBrains/JetBrainsMono/blob/v2.304/OFL.txt |
| `symbols-nerd-font/` | Symbols Nerd Font Mono 3.5.1, one text per bundled icon set, plus `NOTICE.md` (attribution table) | https://github.com/ryanoasis/nerd-fonts/tree/v3.5.1 and each set's upstream; see `symbols-nerd-font/NOTICE.md` |

The sounds in `assets/sounds/` are zookeepr's own: `ci/sounds.py` computes them from formulas, without a recording or a sample of anybody. They are under `LICENSE` like the code and need no text here.
