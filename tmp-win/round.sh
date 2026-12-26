#!/usr/bin/env bash
# Runs one round's script; what fails is in its log, and the job goes on.
script=$1 out=$2
mkdir -p "$out"
case $script in
    *.py) timeout "${3:-1400}" "$(command -v python3 || command -v python)" -u "$script" "$out" >"$out/log.txt" 2>&1 ;;
    *.ps1) timeout "${3:-1400}" pwsh -NoProfile -File "$script" "$out" >"$out/log.txt" 2>&1 ;;
    *) timeout "${3:-1400}" bash "$script" "$out" >"$out/log.txt" 2>&1 ;;
esac
echo "exit $?" >>"$out/log.txt"
tail -c 60000 "$out/log.txt"
exit 0
