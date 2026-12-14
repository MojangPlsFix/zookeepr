#!/usr/bin/env bash
# wait-stop.sh <distro> [<since epoch ms>] [<limit s>]: polls `wsl.exe -l --running -q` (never boots, never attaches)
# every 500 ms and prints when <distro> leaves the running list, relative to <since> (default: now).
set -uo pipefail
d=$1 since=${2:-$(/usr/bin/date +%s%3N)} limit=${3:-600}
running() { (cd /mnt/c && /mnt/c/Windows/System32/wsl.exe -l --running -q 2>/dev/null) | tr -d '\0\r' | grep -qx "$d"; }
while running; do
    now=$(/usr/bin/date +%s%3N)
    if (((now - since) / 1000 > limit)); then
        echo "$d still running after ${limit} s"
        exit 1
    fi
    sleep 0.5
done
now=$(/usr/bin/date +%s%3N)
echo "$d stopped $(((now - since))) ms after the reference point (resolution 0.5 s + one wsl.exe -l call)"
