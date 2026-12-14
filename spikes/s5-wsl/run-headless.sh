#!/usr/bin/env bash
# S5 headless keeper row (D7): a daemon started by the CLI from a standalone WSL console window (no GUI), its
# keeper launched through interop by the stand-in `s5 keeperd` (the way M1.W4's daemon will), every WSL window of
# the distro closed with WM_CLOSE, then a wait past the idle timeout and a check that the same daemon and PTY
# child are alive. Finally the keeper is stopped and the distro stop time measured.
#   run-headless.sh <inherit|init|none> [wait seconds, default 200]   (none: control run without a keeper)
set -uo pipefail
cd "$(dirname "$0")"
MODE=$1 WAIT=${2:-200}
D=${D:-zk-s5-test}
WSL=/mnt/c/Windows/System32/wsl.exe
PS=/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe
S5WIN=/mnt/c/dev/zk-s5/win/s5-win.exe
H=/tmp/s5-headless-$MODE
w() { (cd /mnt/c && "$@" 2>&1) | tr -d '\r'; }
ps1() { w "$PS" -NoProfile -NonInteractive -Command "$1"; }
in_d() { w "$WSL" -d "$D" --exec bash -c "$1"; }
keepers() {
    ps1 "Get-CimInstance Win32_Process -Filter \"Name='wsl.exe'\" | ? { \$_.CommandLine -like '*keepalive*' } | % { \$_.ProcessId }" | tr -s '\n' ' '
}

echo "== mode $MODE: open a standalone WSL console window (conhost) that starts the daemon and the keeper launcher"
mkdir -p /mnt/c/dev/zk-s5/tmp
cat >/mnt/c/dev/zk-s5/tmp/headless-$MODE.sh <<EOF
Z=/mnt/c/dev/zk-s5/linux/zookeepr S5=/mnt/c/dev/zk-s5/linux/s5
export ZOOKEEPR_HOME=$H
rm -rf $H; mkdir -p $H
\$Z project add --folder /tmp >/dev/null
\$Z terminal new --cwd /tmp -- sleep 6262 >/dev/null
if [ $MODE = none ]; then
  echo "keeperd: pid none (control run: no keeper)" >$H/keeperd.log
elif [ -S "\${XDG_RUNTIME_DIR:-/x}/systemd/private" ]; then
  systemd-run --user --collect --quiet --unit s5-keeperd-$MODE -p StandardOutput=append:$H/keeperd.log \\
    --setenv=WSL_INTEROP=\$WSL_INTEROP --setenv=WSL_DISTRO_NAME=\$WSL_DISTRO_NAME \$S5 keeperd --sock $H/keeper.sock --interop $MODE
else
  setsid -f \$S5 keeperd --sock $H/keeper.sock --interop $MODE >$H/keeperd.log 2>&1 </dev/null
fi
echo "daemon and keeper launcher started from this window (WSL_INTEROP=\$WSL_INTEROP)"
exec bash
EOF
win_pid=$(ps1 "(Start-Process -PassThru -FilePath C:\\Windows\\System32\\conhost.exe -ArgumentList 'C:\\Windows\\System32\\wsl.exe -d $D --exec bash /mnt/c/dev/zk-s5/tmp/headless-$MODE.sh').Id")
echo "conhost pid $win_pid"
sleep 8
in_d "cat $H/keeperd.log; Z=/mnt/c/dev/zk-s5/linux/zookeepr; st=\$(ZOOKEEPR_HOME=$H \$Z core status); pid=\$(sed -n 's/.*\"pid\":\([0-9]*\).*/\1/p' <<<\"\$st\"); echo \"daemon \$pid, pty child \$(pgrep -P \$pid)\" | tee $H/before"
k=$(keepers)
echo "keeper wsl.exe pids: $k"
w "$S5WIN" probe $k $win_pid

echo "== close every WSL window of $D (WM_CLOSE to the console window)"
w "$S5WIN" closewin "$win_pid"
sleep 3
echo "console window process $win_pid after WM_CLOSE: $(./ps.sh <<<"if (Get-Process -Id $win_pid -ErrorAction SilentlyContinue) { 'alive' } else { 'gone' }")"
echo "keepers after close: $(keepers)"
w "$S5WIN" probe $k
if [[ ${RELAUNCH:-0} == 1 && -n $k ]]; then
    first=${k%% *}
    echo "== kill the keeper wsl.exe $first (Stop-Process by PID) while the daemon lives: it must be relaunched"
    ./ps.sh <<<"Stop-Process -Id $first -Force"
    sleep 6
    k=$(keepers)
    echo "keepers now: $k"
    w "$S5WIN" probe $k
    in_d "tail -3 $H/keeperd.log"
fi
running() { (cd /mnt/c && "$WSL" -l --running -q 2>/dev/null) | tr -d '\0\r' | grep -qx "$D"; }
t0=$(/usr/bin/date +%s)
alive=yes
while (($(/usr/bin/date +%s) - t0 < WAIT)); do
    running || { alive=no; break; }
    sleep 5
done
echo "after $(($(/usr/bin/date +%s) - t0)) s with no WSL window: distro running: $alive"
if [[ $alive == yes ]]; then
    in_d "Z=/mnt/c/dev/zk-s5/linux/zookeepr; st=\$(ZOOKEEPR_HOME=$H \$Z core status); pid=\$(sed -n 's/.*\"pid\":\([0-9]*\).*/\1/p' <<<\"\$st\"); echo \"daemon \$pid, pty child \$(pgrep -P \$pid)\" >$H/after; echo before: \$(cat $H/before); echo after: \$(cat $H/after); cat $H/keeperd.log"
    echo "== stop the daemon and the keeper launcher (the daemon's exit, as in production); the keeper sees EOF and"
    echo "   exits; measure the distro stop"
    in_d "ZOOKEEPR_HOME=$H /mnt/c/dev/zk-s5/linux/zookeepr core stop; p=\$(sed -n 's/.*keeperd: pid \([0-9][0-9]*\).*/\1/p' $H/keeperd.log | head -1); [ -n \"\$p\" ] && kill \$p; true"
    t=$(/usr/bin/date +%s%3N)
    sleep 1
    echo "keepers 1 s later: $(keepers)"
    ./wait-stop.sh "$D" "$t" 300
else
    in_d "cat $H/keeperd.log; echo daemon: \$(ZOOKEEPR_HOME=$H /mnt/c/dev/zk-s5/linux/zookeepr core status)"
fi
