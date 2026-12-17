# Bundled licence texts

Verbatim upstream texts for components that zookeepr redistributes. They ship with every release (`licenses/` in the Linux tarball and
the Windows zip) next to `LICENSE` and `THIRD-PARTY-NOTICES`. Audit and hashes: `docs/spikes/fonts.md`. `SHA256SUMS` pins every text below,
`fonts.toml` records the upstream source, SHA-256 and licence texts of every file in `assets/fonts/`; `just licenses-check` verifies both.

| File | Component | Pinned source |
|---|---|---|
| `libghostty-vt-MIT.txt` | libghostty-vt 1.1.0 | https://github.com/ghostty-org/ghostty/blob/58deb5fb92503433c9da25047f9e7932b0ef1a2c/LICENSE (tag `vt-1.1.0`) |
| `libghostty-vt-deps/` | The Zig packages and vendored source libghostty-vt 1.1.0 is built from (`deps/libghostty-vt.txt` of its source release, plus simdutf): aro, highway, simdutf, translate_c, uucode, wuffs. `aro-Unicode-3.0.txt` also covers uucode's Unicode data | the package tarballs `libghostty-vt-1.1.0-deps.tar.gz` and `libghostty-vt-1.1.0.tar.gz` pinned in `just fetch`; each text is the package's own licence file |
| `ConPTY-MIT.txt` | Microsoft.Windows.Console.ConPTY 1.24.260710001 (`conpty.dll`, `OpenConsole.exe`) | https://github.com/microsoft/terminal/blob/5a830b2bf7c053d5c7ac22208fe5a346cb5dd3dc/LICENSE (tag `v1.24.11911.0`) |
| `ConPTY-NOTICE.md` | same; third-party notices of the Terminal repository that OpenConsole is built from | https://github.com/microsoft/terminal/blob/5a830b2bf7c053d5c7ac22208fe5a346cb5dd3dc/NOTICE.md |
| `Geist-OFL-1.1.txt` | Geist static fonts 1.900 (Regular, Medium, SemiBold; release v1.10.0) | `OFL.txt` inside https://github.com/vercel/geist-font/releases/download/v1.10.0/geist-font-v1.10.0.zip |
| `Geist-LICENSE-2023-Vercel.txt` | same; the repository's `LICENSE.txt` (older copyright line, same OFL 1.1) | https://github.com/vercel/geist-font/blob/v1.10.0/LICENSE.txt |
| `JetBrainsMono-OFL-1.1.txt` | JetBrains Mono 2.304 | https://github.com/JetBrains/JetBrainsMono/blob/v2.304/OFL.txt |
| `symbols-nerd-font/` | Symbols Nerd Font Mono 3.5.1, one text per bundled icon set, plus `NOTICE.md` (attribution table) | https://github.com/ryanoasis/nerd-fonts/tree/v3.5.1 and each set's upstream; see `symbols-nerd-font/NOTICE.md` |
