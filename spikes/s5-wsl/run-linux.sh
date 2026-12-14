#!/usr/bin/env bash
# S5 Linux rows, run inside the throwaway distro as its user (systemd on or off, whatever the distro has):
#   wsl.exe -d zk-s5-test --exec bash /mnt/c/dev/zk-s5/spike/run-linux.sh
# Two isolated ZOOKEEPR_HOMEs with the same basename start side by side (systemd-run transient services, or the
# double-fork setsid without systemd), each in its own instance, with a sentinel real home fingerprinted before
# and after; then the real-home instance with XDG_RUNTIME_DIR under /mnt/wslg (D45).
set -uo pipefail
Z=/mnt/c/dev/zk-s5/linux/zookeepr
A=/tmp/s5A/home B=/tmp/s5B/home P=/tmp/s5proj
rm -rf /tmp/s5A /tmp/s5B && mkdir -p "$A" "$B" "$P"
systemd=no; [[ -S ${XDG_RUNTIME_DIR:-/nonexistent}/systemd/private ]] && systemd=yes
echo "== distro $WSL_DISTRO_NAME, pid 1 $(cat /proc/1/comm), user systemd manager: $systemd, XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-}"

fingerprint() {
    find "$HOME" -xdev -printf '%p %y %m %s %T@\n' 2>/dev/null | sort | sha256sum | cut -c1-16
}
mkdir -p ~/.claude ~/.agents/skills ~/.config ~/.local/state && touch ~/.claude/.credentials.json ~/.config/sentinel
before=$(fingerprint)
echo "sentinel home fingerprint before: $before"

for h in "$A" "$B"; do
    ZOOKEEPR_HOME=$h "$Z" project add --folder "$P" >/dev/null
    ZOOKEEPR_HOME=$h "$Z" terminal new --cwd "$P" -- sleep 4242 >/dev/null
done
for h in "$A" "$B"; do
    st=$(ZOOKEEPR_HOME=$h "$Z" core status)
    pid=$(sed -n 's/.*"pid":\([0-9]*\).*/\1/p' <<<"$st")
    sock=$(sed -n 's/.*"socket":"\([^"]*\)".*/\1/p' <<<"$st")
    echo "-- instance $h: daemon pid $pid, socket $sock"
    ps -o pid,ppid,sid,pgid,comm -p "$pid" | tail -1 | sed 's/^/   ps: /'
    echo "   cgroup: $(cat /proc/$pid/cgroup)"
    echo "   env keys: $(tr '\0' '\n' </proc/$pid/environ | cut -d= -f1 | sort | tr '\n' ' ')"
    echo "   env ZOOKEEPR_*: $(tr '\0' '\n' </proc/$pid/environ | grep ^ZOOKEEPR_ | tr '\n' ' ')"
    kid=$(pgrep -P "$pid" -x sleep || pgrep -f 'sleep 4242' | head -1)
    echo "   terminal child: $(ps -o pid,ppid,sid,args -p "$kid" | tail -1)"
done
if [[ $systemd == yes ]]; then
    echo "-- units:"
    systemctl --user list-units --all --plain --no-legend 'zookeepr-core-*' | sed 's/^/   /'
    for u in $(systemctl --user list-units --all --plain --no-legend 'zookeepr-core-*' | awk '{print $1}'); do
        systemctl --user show "$u" -p KillMode -p OOMPolicy -p CollectMode -p ExecStart | sed "s|^|   $u: |" | cut -c1-200
    done
fi

echo "-- stop A: its terminal child must end with it (default cgroup cleanup / hangup)"
kidA=$(pgrep -f 'sleep 4242' | head -1)
ZOOKEEPR_HOME=$A "$Z" core stop
sleep 1
for k in $(pgrep -f 'sleep 4242'); do echo "   still running: $(ps -o pid,args -p "$k" | tail -1)"; done
[[ -d /proc/$kidA ]] && echo "   first child $kidA ALIVE" || echo "   first child $kidA gone"
[[ $systemd == yes ]] && systemctl --user list-units --all --plain --no-legend 'zookeepr-core-*' | sed 's/^/   after stop: /'
ZOOKEEPR_HOME=$B "$Z" core stop >/dev/null
sleep 1
after=$(fingerprint)
echo "sentinel home fingerprint after:  $after ($([[ $before == "$after" ]] && echo unchanged || echo CHANGED))"

echo "== real home, XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-}: $(ls -ld "${XDG_RUNTIME_DIR:-/}" | awk '{print $1, $3}')"
"$Z" project add --folder "$P" >/dev/null
st=$("$Z" core status)
echo "   socket: $(sed -n 's/.*"socket":"\([^"]*\)".*/\1/p' <<<"$st")"
echo "   run dir: $(stat -c '%A %U %n' "$(dirname "$(sed -n 's/.*"socket":"\([^"]*\)".*/\1/p' <<<"$st")")")"
"$Z" core stop >/dev/null
if [[ $systemd == yes ]]; then
    echo "== real home with XDG_RUNTIME_DIR forced to /mnt/wslg/runtime-dir"
    st=$(XDG_RUNTIME_DIR=/mnt/wslg/runtime-dir "$Z" project list >/dev/null; XDG_RUNTIME_DIR=/mnt/wslg/runtime-dir "$Z" core status)
    echo "   socket: $(sed -n 's/.*"socket":"\([^"]*\)".*/\1/p' <<<"$st")"
    XDG_RUNTIME_DIR=/mnt/wslg/runtime-dir "$Z" core stop >/dev/null
fi
rm -rf ~/.local/state/zookeepr ~/.local/share/zookeepr ~/.config/zookeepr
