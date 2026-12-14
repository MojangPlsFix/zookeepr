# M0.S1 + S2: libghostty-vt on Linux and Windows

Date: 2026-12-14. Box: Fedora 45 on WSL2 (kernel 6.18.58.1-microsoft-standard-WSL2), AMD Ryzen 7 9800X3D (16 threads), glibc 2.44.
Scope: ROADMAP M0.S1 and the Linux half of M0.B5 (M0.B5a). S2 is not run (see [S2](#s2-libghostty-vt-on-windows)).

## Verdict

**S1: PASS** for every item that ran, with no fallback (no `zig cc` musl wrapper, no allocator passed through the C API). Two
sub-items are NOT-RUN: the Docker `ubuntu:22.04` container (the Docker Desktop daemon is not running; the same check ran in a
user-namespace chroot of the official Ubuntu 22.04.5 base rootfs instead) and the freshly installed WSL Ubuntu distro (manual checklist).
The Zig pin **0.17.1** is confirmed.

| S1 gate item (ROADMAP §M0, AC-VT-01…07) | Verdict | Measured |
|---|---|---|
| `libghostty-vt.a` builds, `-Dcpu=baseline`, `x86_64-linux-gnu`, offline (AC-VT-01) | PASS | `just vt-lib x86_64-linux-gnu` under `unshare -rn` (no network), clean prefix: 56 s, 22 936 760 B |
| same for `x86_64-linux-musl`, offline (AC-VT-01) | PASS | `just vt-lib x86_64-linux-musl` under `unshare -rn`: 59 s, 22 916 700 B |
| `just fetch` with an altered hash exits non-zero (AC-VT-01) | NOT-RUN | owned by the `ci/fetch.sh` task (M0.B4), not exercised here |
| parse `\e[31mhi`, read back the red cell (AC-VT-02) | PASS | (0,0)=`h`, (1,0)=`i`, fg palette 1; (2,0) empty, fg unset. glibc and musl, spike and `cargo test -p ghostty-vt-sys` |
| `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS` fires for `ESC]7501;…ST` (AC-VT-03) | PASS | exactly 1 callback for the header's example report: state=blocked, kind=permission, progress=-1, app=`terraform`, msg=`Apply?`; no `WRITE_PTY` output |
| `OSC 7501;?` replies through `WRITE_PTY` (AC-VT-03) | PASS | exactly 1 reply, byte-equal to the header (below); no program-status callback; no reply when `PROGRAM_STATUS` is unset |
| truncated report + `ESC\` fires nothing, next text renders (AC-VT-03) | PASS | `ESC]7501;state=bl ESC\ ok`: 0 callbacks, `ok` at (0,0) |
| continuation export, split CSI (AC-VT-04) | PASS | after `ab ESC[3` the continuation is exactly `ESC[3` (VT not at ground); fresh terminal fed paint + continuation + `1mX` equals the original (80 cells of row 0 incl. styles, cursor) |
| continuation export, split UTF-8 (AC-VT-04) | PASS | after `a ESC[32m F0 9D` the continuation is exactly `F0 9D`; replay + `84 9E` equals the original (U+1D11E, fg palette 2) |
| musl binary static, `ldd` → "not a dynamic executable" (AC-VT-05) | PASS, see note | Rust's default musl output is static-pie: no `PT_INTERP`, no `NEEDED`, `ldd` prints `statically linked`. With `-C relocation-model=static` `ldd` prints exactly `not a dynamic executable` (exit 1) |
| musl binary ≤ 10 MB (AC-VT-05) | PASS | spike (release, fat LTO, stripped): 3 052 288 B static-pie, 2 945 328 B non-PIE. `zookeepr` itself is re-measured by AC-VT-05 once it exists |
| runs in a clean `ubuntu:22.04` container (AC-VT-05) | NOT-RUN (Docker); PASS (rootfs) | `docker` client 29.9.3 present, daemon unreachable (`dockerDesktopLinuxEngine` pipe missing), no podman. Instead: `ubuntu-base-22.04.5-base-amd64.tar.gz` (SHA-256 `242cd8898b33ea806ef5f13b1076ed7c76f9f989d18384452f7166692438ff1a`, checked against Ubuntu's SHA256SUMS) in `unshare -rn --mount-proc -f -p chroot … env -i /s1-musl check`: 6/6 PASS for static-pie and non-PIE |
| runs in a freshly installed WSL Ubuntu (AC-VT-05) | NOT-RUN | manual: `docs/checklists/wsl-manual.md#fresh-ubuntu-musl-run`; not done to avoid registering a distro on the user's Windows |
| 100 MB parse ≥ 100 MB/s, glibc, best of 5 (AC-VT-06) | PASS | **323.1–325.5 MB/s** (best 0.307–0.309 s), three repeats |
| musl ≤ 25 % slower than glibc (AC-VT-06) | PASS | musl **321.0–324.7 MB/s**; slowdown **−0.4 % to +1.1 %** (best vs best, same repeat) |
| exact Zig version named, fallbacks rerun (AC-VT-07) | PASS | Zig 0.17.1; no fallback used, so no rerun needed |

## Pins

| What | Pin |
|---|---|
| Zig | **0.17.1** (`zig version`), `~/.local/opt/zig-x86_64-linux-0.17.1/zig`, binary SHA-256 `58959f01285c05a74276f09327b551d42ed6006bf325a78dc661a024e314987b` |
| libghostty-vt | **1.1.0** (`LIB_VERSION`); `libghostty-vt-1.1.0.tar.gz` SHA-256 `e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570`; `libghostty-vt-1.1.0-deps.tar.gz` SHA-256 `a4165a3ad16193a0740eb77d1b1379d43cfd90f42d42a89bf74ce21794eb5ac8` (both as pinned in the justfile) |
| Rust | 1.100.1, targets `x86_64-unknown-linux-gnu` / `x86_64-unknown-linux-musl` |
| bindgen-cli | 0.73.2 (justfile `BINDGEN_CLI_VERSION`), libclang 23.1 (generation only) |
| Built archives (this box) | gnu `e3f42627175e387f45fef4ede767a4e06348ffd957999503b583f96da95bde6a`, musl `1340b050ad60b7f27e59e91b5c2c760cbfcb4cbf7f9bd645724fdae8c84b5a77` (SHA-256). Members carry absolute cache paths, so other checkouts get other hashes |

## Throughput

Fixture: `s1-ghostty gen` writes 100 000 000 B of deterministic (xorshift seed `0x5EED00000001`) agent/build-log output:
SGR (16-colour, 256-colour, truecolour fg/bg, bold/italic/underline/inverse/reset), UTF-8 (accents, Greek, Cyrillic, CJK, Hangul, emoji with
modifiers, box drawing; 7.65 M non-ASCII bytes), progress-bar redraws (`\r ESC[2K`), cursor moves (CUP with DECSC/DECRC, CUU, CUF, EL),
tabs, lines longer than 130 columns, OSC 0 titles and OSC 8 hyperlinks; 2 972 627 ESC bytes. SHA-256
`2304dcb4c0b51df4c2c9749ae53dfb817e00214fa1ac111b9b4d9f91a5d4f49e`.

Method: fresh 130×48 terminal per run, `SCROLLBACK_MAX_LINES` 10 000 and `SCROLLBACK_MAX_BYTES` `SIZE_MAX`, default allocator (NULL),
64 KiB `ghostty_terminal_vt_write` calls, wall time of the writes only, 5 runs, MB = 10⁶ B.

| Repeat | glibc best / median | musl best / median | musl slowdown (best) |
|---|---|---|---|
| 1 | 325.5 / 323.6 MB/s | 321.8 / 320.4 MB/s | +1.1 % |
| 2 | 323.1 / 316.6 MB/s | 321.0 / 312.2 MB/s | +0.7 % |
| 3 | 323.3 / 322.0 MB/s | 324.7 / 320.5 MB/s | −0.4 % |

musl's malloc does not show up in the numbers, so the PLAN risk 3 allocator fallback is not needed. [inference] The terminal's page storage
allocates in large blocks (`mmap`/`mremap`/`munmap` are among the archive's libc imports), which bypasses the slow small-object path.

## OSC 7501 probe reply (fixture for AC-VT-03)

`ESC]7501;?ESC\` → exactly one `WRITE_PTY` call with these 80 bytes (the AC-VT-03 `osc7501_probe_reply.bin` content):

```
\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\
```

The reply's terminator follows the query's: `ESC]7501;?BEL` is answered with the same text ending in `BEL` (`\x07`).

## Commands

```sh
. ~/.cargo/env
# 1. archives (offline: unshare -rn runs the build in a new network namespace with no interface up)
unshare -rn env "PATH=$PATH" just vt-lib x86_64-linux-gnu
unshare -rn env "PATH=$PATH" just vt-lib x86_64-linux-musl
# 2. spike (hand-written FFI in spikes/s1-ghostty/src/ffi.rs), glibc and static musl
cd spikes/s1-ghostty
cargo build --release && ./target/release/s1-ghostty check
cargo build --release --target x86_64-unknown-linux-musl
B=target/x86_64-unknown-linux-musl/release/s1-ghostty; $B check; ldd $B; stat -c %s $B
RUSTFLAGS="-C relocation-model=static" cargo build --release --target x86_64-unknown-linux-musl --target-dir target/nopie
# 3. clean Ubuntu 22.04 rootfs (Docker daemon unavailable)
curl -LO https://cdimage.ubuntu.com/ubuntu-base/releases/22.04/release/ubuntu-base-22.04.5-base-amd64.tar.gz
mkdir u2204 && unshare -r tar -xzf ubuntu-base-22.04.5-base-amd64.tar.gz -C u2204   # gid warnings only
cp $B u2204/s1-musl && unshare -rn --mount-proc -f -p chroot u2204 /usr/bin/env -i /s1-musl check
# 4. throughput
./target/release/s1-ghostty gen target/mixed-100mb.vt
./target/release/s1-ghostty bench target/mixed-100mb.vt 5; $B bench target/mixed-100mb.vt 5
# 5. B5a crate
cd ../.. && cargo test -p ghostty-vt-sys && cargo build -p ghostty-vt-sys --target x86_64-unknown-linux-musl
```

## M0.B5a: `ghostty-vt-sys` on Linux

- `build.rs` links `target/ghostty-vt/<arch>-linux-<gnu|musl>/lib/libghostty-vt.a` when `just vt-lib` built it, otherwise runs the same
  `zig build --system <deps> -Demit-lib-vt -Doptimize=ReleaseFast -Dcpu=baseline -Dtarget=…` into `OUT_DIR` (dedicated
  `ZIG_GLOBAL_CACHE_DIR` in `OUT_DIR`, `ZIG` env overrides the binary, `rerun-if-env-changed=ZIG`). Only `static=ghostty-vt` is linked.
  Missing sources panic with `ghostty-vt-sys: …/third_party/libghostty-vt-1.1.0 and …-deps are missing: run \`just fetch\``.
- Checked: the OUT_DIR path (copy of the crate with no prebuilt archive) built the musl archive and passed `parse_red_cell` under
  `unshare -rn` (1 m 58 s cold); the missing-source error was hit in a copy without `third_party/`.
- No build-dependencies (`cargo tree -p ghostty-vt-sys -e all` lists only the crate), so no libclang at build time.
- `src/bindings_linux.rs` is the unmodified `bindings_linux.rs` output of `ci/bindgen.sh` (`just bindgen`), 4430 lines, 211 functions.
- `tests/smoke.rs::parse_red_cell` (AC-VT-02) passes on `x86_64-unknown-linux-gnu` and `x86_64-unknown-linux-musl`.
- Non-Linux targets link nothing and expose no bindings until M0.B5b adds the S2 mode and `bindings_windows.rs`.

## PLAN / header mismatches and findings

1. **None in option names.** `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS` (47) and `GHOSTTY_TERMINAL_OPT_WRITE_PTY` (2) exist as PLAN says.
   PLAN's unnamed "continuation tracking" is `GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES` (32, `size_t*`, off by default, must be set
   before the first write), exported with `ghostty_terminal_continuation_buf` / `_alloc` / `_write`; `GHOSTTY_TERMINAL_DATA_VT_GROUND` (38)
   tells whether the stream is at ground. "Exported paint" in the spike is `ghostty_formatter_*` with `GHOSTTY_FORMATTER_FORMAT_VT` and
   `GHOSTTY_FORMATTER_EXTRAS_ALL`; the `paint_with_reflow` port is M1 work.
2. **`ldd` wording.** The gate expects `not a dynamic executable`; Rust's musl default (static-pie) gives `statically linked`. Either build
   `zookeepr` with `-C relocation-model=static` (e.g. in `just build-musl` or `[target.x86_64-unknown-linux-musl]` rustflags) or let the
   gate accept "no `PT_INTERP` and no `NEEDED`". Both binaries passed every check in the 22.04 rootfs.
3. **Probe reply terminator** mirrors the query (ST or BEL); the header only documents the ST form.
4. **Bindings gaps** (zookeepr-vt must re-implement, not blockers): the `GHOSTTY_MODE_*` values are function-like macros over the `static
   inline` `ghostty_mode_new(value, ansi)` = `(value & 0x7FFF) | (ansi << 15)` (also `ghostty_mode_value`, `ghostty_mode_ansi`), so bindgen
   emits none. Casting macros (`GHOSTTY_STYLE_FLAG_*`, `GHOSTTY_STYLE_UNDERLINE_MASK`, `GHOSTTY_IMAGE_LAYER_MASK_*`, 13 constants) are also
   missing; adding `--clang-macro-fallback` to `ci/bindgen.sh` recovers them (checked with bindgen 0.73.2).
5. **Doc comments** from the headers contain a non-Rust code block (`ghostty_key_event_set_win32`), which failed `cargo test`'s doctests;
   the crate sets `[lib] doctest = false`.
6. **Archive contents**: `libghostty-vt.a` bundles Zig's `compiler_rt.o` and simdutf/wuffs objects, and imports only libc (`malloc`
   family, `mmap`/`mremap`/`munmap`/`madvise`, `shm_open`, file I/O, `getenv`, `__errno_location`); no C++ runtime. No duplicate symbols
   with Rust's `compiler_builtins` on gnu or musl.
7. `GhosttyTerminalProgramStatus` is 80 bytes on x86_64 as the header states (asserted at compile time in the spike's hand-written FFI).

## S2: libghostty-vt on Windows

**NOT-RUN.** Blocked on the MSVC Build Tools (M0.B2: VS 2022 Build Tools with the C++ workload and Windows SDK are not installed on the
Windows side), so neither the import-lib/DLL mode nor the Zig-built static MSVC library can be linked or run. D16's Windows link mode stays
open; M0.B5b follows S2.
