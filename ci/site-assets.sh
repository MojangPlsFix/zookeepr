#!/usr/bin/env bash
# `just site-assets`: regenerates the README and landing-page assets from the real app. Asset generation only; the
# build and the tests never need any of this. Needs Xvfb, ffmpeg, cwebp, gifsicle, python3, a Vulkan
# driver (lavapipe) and the repo's build setup (GHOSTTY_VT_LIB_DIR):
#   Fedora: sudo dnf install xorg-x11-server-Xvfb ffmpeg-free gifsicle xdotool libwebp-tools mesa-vulkan-drivers
#   Debian/Ubuntu: sudo apt install xvfb ffmpeg gifsicle xdotool webp mesa-vulkan-drivers
#
#   ci/site-assets.sh [shots|demo|fonts|all]     (default: all)
#   ci/site-assets.sh repos                      the demo's git repos only, in $HOME/src (ci/tests/site_assets_repos.sh)
#
# shots  UI harness scenes (docs/ui/FIXTURES.md data) rendered at 2x by `just ui-shots`, whole and as crops,
#        those the site shows to site/assets/ (WebP), those the README shows to docs/assets/ (PNG) and, unscaled, to docs/screenshots/.
# demo   the real zookeepr-app and core under a private Xvfb at 2x, in a throwaway HOME and ZOOKEEPR_HOME with demo
#        git repos and scripted stand-in agents (ci/site-demo/agent, speaking OSC 7501 like the real harnesses).
#        The journey: an agent works, needs input, is answered, finishes; another finishes; then every process of
#        the instance is killed and the app started again in the next boot and login, as after a reboot: the core reads
#        another boot id (its test hook), the app another desktop session. That resumes the agents.
#        Recorded with ffmpeg x11grab: docs/assets/demo.gif, for the README.
# fonts  the site's WOFF2 files from the release archives pinned in licenses/fonts.toml (hash-checked).
#
# Never touches the user's own display, home or sessions: the display is a fresh Xvfb on an abstract socket, and
# only processes whose command line or HOME names the throwaway directory are stopped.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
what=${1:-all}
docs=$root/docs/assets
site=$root/site/assets
mkdir -p "$docs" "$site"

need() { for t in "$@"; do command -v "$t" >/dev/null || { echo "site-assets: $t is not installed" >&2; exit 1; }; done; }

# ---------------------------------------------------------------------------------------------------------------
# shots
# ---------------------------------------------------------------------------------------------------------------
# Scenes rendered; FULL ones are copied whole (`scene:name`), CROPS are `name:scene:w:h:x:y` in device pixels of the
# 2x render (2560×1600).
SCENES=(s-site s-site-changes s-site-changes-narrow s-site-picture f3-palette s-resuming s-all-statuses s-site-usage)
FULL=(s-site:app)
CROPS=(
    app-narrow:s-site:1120:1000:0:0
    attention:s-site:438:232:90:138
    agents-list:s-all-statuses:438:590:90:1000
    usage-popover:s-site-usage:752:470:0:780
    palette-crop:f3-palette:1120:720:720:120
    resuming-crop:s-resuming:1252:580:528:0
    picture:s-site-picture:1370:830:530:0
    changes:s-site-changes:1420:900:530:0
    changes-narrow:s-site-changes-narrow:800:796:90:64
)
# Scenes the README shows as they are, one pixel for one: `scene:name` in docs/screenshots.
PLAIN=(c3-main:zookeepr-1280 c3-collapsed:zookeepr-900)

publish() { # publish <png> <name>: WebP for the site, PNG for the README, where they show that picture
    if grep -qF "assets/$2.webp" site/index.html; then cwebp -quiet -lossless -z 9 "$1" -o "$site/$2.webp"; fi
    if grep -qF "docs/assets/$2.png" README.md; then cp "$1" "$docs/$2.png"; fi
}

shots() {
    need ffmpeg cwebp
    local out=target/ui-shots/linux s
    rm -f "$out"/*@2.png
    # The harness test binary can crash while tearing down after its last render; the PNGs are what counts.
    ZOOKEEPR_TEST_UI_SHOTS_SCALE=2 just ui-shots "${SCENES[@]}" || true
    for s in "${SCENES[@]}"; do
        [[ -s $out/$s@2.png ]] || { echo "site-assets: $out/$s@2.png was not rendered" >&2; exit 1; }
    done
    for s in "${FULL[@]}"; do
        publish "$out/${s%%:*}@2.png" "${s#*:}"
    done
    just ui-shots "${PLAIN[@]%%:*}" || true
    for s in "${PLAIN[@]}"; do cp "$out/${s%%:*}@1.png" "docs/screenshots/${s#*:}.png"; done
    local c
    for c in "${CROPS[@]}"; do
        IFS=: read -r name scene w h x y <<<"$c"
        ffmpeg -loglevel error -y -i "$out/$scene@2.png" -vf "crop=$w:$h:$x:$y" "$out/crop-$name.png"
        publish "$out/crop-$name.png" "$name"
    done
}

# ---------------------------------------------------------------------------------------------------------------
# fonts
# ---------------------------------------------------------------------------------------------------------------
fonts() {
    need curl unzip sha256sum
    local tmp fonts=$root/site/fonts
    tmp=$(mktemp -d)
    mkdir -p "$fonts"
    fetch() { # fetch <url> <sha256> <member> <dest>
        local zip=$tmp/${2:0:12}.zip
        [[ -s $zip ]] || curl -fsSLo "$zip" "$1"
        echo "$2  $zip" | sha256sum --check --quiet
        unzip -p "$zip" "$3" >"$fonts/$4"
    }
    fetch https://github.com/vercel/geist-font/releases/download/v1.10.0/geist-font-v1.10.0.zip \
        d1d0044f445342e257e83689207d38c0ebb027906b37f353d31ffb773af13232 \
        'geist-font/Geist/webfonts/Geist[[]wght].woff2' Geist-Variable.woff2
    fetch https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip \
        6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf \
        fonts/webfonts/JetBrainsMono-Regular.woff2 JetBrainsMono-Regular.woff2
    cp licenses/Geist-OFL-1.1.txt licenses/JetBrainsMono-OFL-1.1.txt "$fonts/"
    (cd "$fonts" && sha256sum Geist-Variable.woff2 JetBrainsMono-Regular.woff2 >SHA256SUMS)
    rm -rf "$tmp"
}

# ---------------------------------------------------------------------------------------------------------------
# demo
# ---------------------------------------------------------------------------------------------------------------
# The demo's repos under $HOME/src. Git, here and in the demo's shells, reads and writes the throwaway home's config,
# never the one an inherited GIT_CONFIG_GLOBAL names (the developer's).
demo_repos() {
    unset GIT_CONFIG_GLOBAL
    export GIT_AUTHOR_NAME="Ada Brandt" GIT_AUTHOR_EMAIL=ada@example.com
    export GIT_COMMITTER_NAME="Ada Brandt" GIT_COMMITTER_EMAIL=ada@example.com
    repo() { # repo <name> <commit subjects…>
        local r=$HOME/src/$1 s
        shift
        mkdir -p "$r/src" && git -C "$r" init -q --initial-branch=main
        echo "# ${r##*/}" >"$r/README.md"
        for s in "$@"; do echo "// $s" >>"$r/src/main.rs"; git -C "$r" add -A; git -C "$r" commit -qm "$s"; done
    }
    repo zookeepr "Initial commit" "Add the PTY holder" "Resume agents after a reboot"
    repo ledgerline "Initial commit" "Invoice list" "PDF export"
}

demo() {
    need Xvfb dbus-daemon ffmpeg gifsicle xdotool python3
    # The core's test hooks: the boot it reads from a file, for the reboot.
    cargo build --locked -p zookeepr -p zookeepr-app --features zookeepr/test-hooks
    local bin=$root/target/debug
    # Globals: the EXIT trap runs after this function returns.
    d=$(mktemp -d "${TMPDIR:-/tmp}/zk-site-demo.XXXXXX") xpid='' rec='' bus=''
    stop_instance() { # kill -9 every process of the demo instance (a simulated power loss), not this script or the recorder
        local p pid mine=()
        for p in /proc/[0-9]*; do
            pid=${p#/proc/}
            [[ $pid == "$$" || $pid == "$BASHPID" || $pid == "$rec" || $pid == "$bus" ]] && continue
            if tr '\0' ' ' 2>/dev/null <"$p/cmdline" | grep -qF "$d/" || grep -qzsx "HOME=$d/home" "$p/environ"; then
                mine+=("$pid")
            fi
        done
        ((${#mine[@]} == 0)) || kill -9 "${mine[@]}" 2>/dev/null || true
    }
    cleanup() {
        # ffmpeg ends with an error when it is interrupted: the rest has to be stopped all the same.
        if [[ -n $rec ]]; then kill -INT "$rec" 2>/dev/null; wait "$rec" 2>/dev/null; fi || true
        stop_instance
        [[ -z $bus ]] || kill "$bus" 2>/dev/null || true
        [[ -z $xpid ]] || kill "$xpid" 2>/dev/null || true
        rm -rf "$d"
    }
    trap cleanup EXIT

    # A display nobody else uses: abstract socket only (no file under /tmp/.X11-unix, which WSLg owns).
    local n=90
    while grep -q "@/tmp/.X11-unix/X$n\$" /proc/net/unix || [[ -e /tmp/.X11-unix/X$n ]]; do n=$((n + 1)); done
    Xvfb ":$n" -screen 0 2560x1600x24 -br -nolisten tcp -nolisten unix >"$d/xvfb.log" 2>&1 &
    xpid=$!
    for _ in $(seq 100); do grep -q "@/tmp/.X11-unix/X$n\$" /proc/net/unix && break; sleep 0.1; done

    # The throwaway home: demo repos, a login profile that puts the stand-in agents first on PATH.
    mkdir -p "$d/home/src" "$d/bin" "$d/run" "$d/zk"
    chmod 700 "$d/run"
    for a in claude codex pi; do ln -s "$root/ci/site-demo/agent" "$d/bin/$a"; done
    printf 'export PATH="%s/bin:$PATH"\nPS1='"'"'\\[\\e[90m\\]\\w\\[\\e[0m\\] $ '"'"'\n' "$d" >"$d/home/.bash_profile"
    cp "$d/home/.bash_profile" "$d/home/.bashrc"
    # The core starts the login shell; whichever it is (zsh on many systems), it gets a plain prompt.
    printf 'export PATH="%s/bin:$PATH"\n' "$d" >"$d/home/.zshenv"
    printf "PROMPT='%%F{8}%%~%%f %%# '\nunset RPROMPT\n" >"$d/home/.zshrc"
    export HOME=$d/home ZOOKEEPR_HOME=$d/zk XDG_RUNTIME_DIR=$d/run DISPLAY=:$n GPUI_X11_SCALE_FACTOR=2 SHELL=/bin/bash
    export PATH="$d/bin:$PATH"
    unset WAYLAND_DISPLAY
    # A session bus of its own: without one the app reports that it has no tray and no notifications.
    export DBUS_SESSION_BUS_ADDRESS=unix:path=$d/run/bus
    dbus-daemon --session --nofork --nopidfile --address="$DBUS_SESSION_BUS_ADDRESS" >"$d/bus.log" 2>&1 &
    bus=$!
    local icd
    icd=$(ls /usr/share/vulkan/icd.d/lvp_icd.*.json 2>/dev/null | head -n1)
    [[ -n $icd ]] && export VK_DRIVER_FILES=$icd
    demo_repos
    mkdir -p "$HOME/dotfiles" && echo "set -o vi" >"$HOME/dotfiles/bashrc"

    zk() { "$bin/zookeepr" "$@" >/dev/null; }
    agent_list() { "$bin/zookeepr" agent list 2>/dev/null || echo '{"result":[]}'; }
    agents() { agent_list | python3 -c 'import json,sys; print(" ".join(f"{a["harness"]}:{a["state"]}" for a in json.load(sys.stdin)["result"]))'; }
    term_of() { agent_list | python3 -c 'import json,sys; print(next(a["terminal"] for a in json.load(sys.stdin)["result"] if a["harness"] == sys.argv[1]))' "$1"; }
    until_agent() { # until_agent <harness:state> [deadline s]
        local i
        for ((i = 0; i < ${2:-30} * 10; i++)); do [[ " $(agents) " == *" $1 "* ]] && return 0; sleep 0.1; done
        ffmpeg -loglevel error -y -f x11grab -draw_mouse 0 -video_size 2560x1600 -i "$DISPLAY" -frames:v 1 \
            "$root/target/site-demo-failed.png" || true
        echo "site-assets: $1 did not happen (agents: $(agents)); screen: target/site-demo-failed.png" >&2
        return 1
    }
    until_text() { # until_text <terminal id> <text on its screen>
        local i
        for ((i = 0; i < 300; i++)); do "$bin/zookeepr" terminal read "$1" | grep -qF -- "$2" && return 0; sleep 0.1; done
        echo "site-assets: \"$2\" never showed in $1" >&2; return 1
    }
    new_shell() { # new_shell <cwd>: prints the terminal id
        "$bin/zookeepr" terminal new --cwd "$1" |
            python3 -c 'import json,sys; r=json.load(sys.stdin)["result"]; print(r.get("terminal", r)["id"])'
    }
    boot() { # boot <n>: the boot of the core and the login of the app, both started after it
        mkdir -p "$d/zk/test"
        printf '{"id":"demo-boot-%s","booted_ms":%s000}\n' "$1" "$(date +%s)" >"$d/zk/test/boot_id"
        printf '[env]\nZOOKEEPR_TEST_BOOT_ID_FILE = "%s"\n' "$d/zk/test/boot_id" >"$d/zk/test/bootstrap.toml"
        export XDG_SESSION_ID=demo-$1
    }
    app() { setsid "$bin/zookeepr-app" >>"$d/app.log" 2>&1 & }
    # Real key events (XTEST), as typed on a keyboard, to the focused app window. Focus is given once per launch:
    # moving it again would close the app's popups (they close on focus loss).
    focus_app() {
        local w=''
        for _ in $(seq 100); do w=$(xdotool search --class zookeepr | head -n1) && [[ -n $w ]] && break; sleep 0.2; done
        xdotool windowfocus --sync "$w"
    }
    keys() { xdotool "$@"; }
    until_drawn() { # until_drawn [deadline s]: the window has painted; the core may be long done on a busy computer
        local i
        for ((i = 0; i < ${1:-60} * 5; i++)); do
            ffmpeg -loglevel error -f x11grab -draw_mouse 0 -video_size 520x1600 -i "$DISPLAY" -frames:v 1 \
                -pix_fmt gray -f rawvideo - 2>/dev/null | python3 -c 'import sys; sys.exit(max(sys.stdin.buffer.read(), default=0) < 128)' && return 0
            sleep 0.2
        done
        echo "site-assets: the window stayed black" >&2; return 1
    }

    boot 1
    app
    focus_app
    for _ in $(seq 100); do "$bin/zookeepr" status >/dev/null 2>&1 && break; sleep 0.2; done
    zk project add "$HOME/src/zookeepr" --focus
    zk project add "$HOME/src/ledgerline"
    zk project add --folder "$HOME/dotfiles"
    zk project rename zookeepr --icon md-owl --color clay
    zk project rename ledgerline --icon md-turtle --color sage
    zk worktree create landing-page --project zookeepr
    zk worktree create fix-resize --project zookeepr
    zk worktree create invoice-export --project ledgerline
    for _ in $(seq 300); do [[ -e $HOME/src/zookeepr.worktrees/fix-resize/src/main.rs ]] && break; sleep 0.1; done
    echo "// wip" >>"$HOME/src/zookeepr.worktrees/fix-resize/src/main.rs"
    zk agent spawn pi --cwd "$HOME/dotfiles"
    new_shell "$HOME/src/zookeepr.worktrees/fix-resize" >/dev/null
    local shell
    shell=$(new_shell "$HOME/src/zookeepr.worktrees/landing-page")
    until_text "$shell" "zookeepr.worktrees/landing-page"
    until_agent pi:idle
    # Open zookeepr/landing-page (its shell tab) with a click on its tree row: the third row under Projects
    # (device px at 2x), then the pointer leaves the window's lists.
    keys mousemove 266 312 click 1 mousemove 2540 1580
    sleep 1

    zk agent spawn claude --cwd "$HOME/src/zookeepr.worktrees/landing-page" --title "Landing page" --focus
    until_agent claude:working # it starts with an agent at work, not with an empty window
    # Record at 2x; scaled down once at the end.
    ffmpeg -loglevel error -y -f x11grab -draw_mouse 0 -framerate 15 -video_size 2560x1600 -i ":$n" \
        -c:v utvideo "$d/raw.mkv" &
    rec=$!
    sleep 0.8
    zk agent spawn codex --cwd "$HOME/src/ledgerline.worktrees/invoice-export" --prompt "Add CSV export to the invoice list"
    until_agent claude:blocked
    until_agent codex:done
    sleep 2
    zk agent send --force "$(term_of claude)" 1
    sleep 0.6
    # Look away (the shell tab to its left), so its result arrives as an unseen `done`.
    keys key ctrl+shift+Tab
    sleep 0.4
    keys type --delay 45 "git log --oneline -3"
    keys key Return
    until_agent claude:done
    sleep 2.5
    stop_instance # the power is gone: the core, the PTY holder, every shell and agent, the app
    sleep 1.2
    boot 2
    app
    focus_app
    until_agent claude:done 60 # back in its session, and still unread
    until_drawn
    "$bin/zookeepr" core status | grep -q '"start_class": *"reboot"' || { echo "site-assets: the core saw no reboot" >&2; exit 1; }
    sleep 1
    keys key ctrl+Tab
    sleep 3.5
    until_drawn
    kill -INT "$rec"; wait "$rec" || true
    rec=''
    local kept
    kept=$("$bin/zookeepr" errors)
    [[ $kept == *"No errors"* ]] || { echo "site-assets: the app reports errors in the film:"; echo "$kept"; exit 1; } >&2

    ffmpeg -loglevel error -y -i "$d/raw.mkv" \
        -vf "fps=10,scale=1280:800:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=none" \
        "$d/demo.gif"
    gifsicle -O3 "$d/demo.gif" -o "$docs/demo.gif"
    ls -l "$docs/demo.gif"
}

case $what in
    shots) shots ;;
    demo) demo ;;
    fonts) fonts ;;
    all) fonts; shots; demo ;;
    repos) demo_repos ;;
    *) echo "usage: ci/site-assets.sh [shots|demo|fonts|all|repos]" >&2; exit 2 ;;
esac
