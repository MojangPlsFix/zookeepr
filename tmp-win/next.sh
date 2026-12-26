#!/usr/bin/env bash
# Waits for tmp-win/rounds/<kind>-<n>.* on the branch, so that one runner can be asked again and again.
set -u
kind=$1 n=$2
for _ in $(seq 1 "${3:-180}"); do
    git fetch -q --depth 1 origin tmp/win-ssh && git checkout -q FETCH_HEAD -- tmp-win 2>/dev/null
    if [ -e "tmp-win/rounds/stop-$kind" ]; then echo "stop"; exit 0; fi
    f=$(ls tmp-win/rounds/"$kind-$n".* 2>/dev/null | head -1)
    if [ -n "$f" ]; then echo "script=$f" >>"$GITHUB_OUTPUT"; exit 0; fi
    sleep 10
done
echo "nothing came"
