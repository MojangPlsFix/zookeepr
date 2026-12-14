#!/usr/bin/env bash
# S5 Windows chain row (D10): the test GUI (s5-gui.exe) launched from <launcher> puts both bridges in its
# KILL_ON_JOB_CLOSE | BREAKAWAY_OK job: `zookeepr.exe core connect` (autostarts the native daemon with explicit
# breakaway) and `wsl.exe -d zk-s5-test --exec … core connect` (autostarts the WSL daemon; the stand-in keeper
# launcher `s5 keeperd --interop <mode>` starts beside it with the bridge's environment, as the M1.W4 daemon will).
# While the chain is up, a terminal is opened in each daemon through the CLI. The GUI exits after hold_secs (or the
# launcher is closed first with --close-launcher); then daemon, keeper and PTY must still be alive, also after the
# WSL idle timeout.
#   run-gui.sh <explorer|wt|vscode|direct> <init|inherit> [--close-launcher]
set -uo pipefail
cd "$(dirname "$0")"
L=$1 MODE=$2 CLOSE=${3:-}
D=${D:-zk-s5-test}
TAG=$L-$MODE-$$
S5=/mnt/c/dev/zk-s5
WIN='C:\dev\zk-s5'
H=/tmp/s5-gui-$TAG
NH="$WIN\\homes\\gui-$TAG"
WSL=/mnt/c/Windows/System32/wsl.exe
w() { (cd /mnt/c && "$@" 2>&1) | tr -d '\r'; }
in_d() { w "$WSL" -d "$D" --exec bash -c "$1"; }
zkwin() { (cd /mnt/c && ZOOKEEPR_HOME=$NH WSLENV=ZOOKEEPR_HOME "$S5/win/zookeepr.exe" "$@" 2>&1) | tr -d '\r'; }
probe() { w "$S5/win/s5-win.exe" probe "$@"; }
alive() {
    [[ $1 =~ ^[0-9]+$ ]] || { echo "n/a"; return; }
    ./ps.sh <<<"if (Get-Process -Id $1 -ErrorAction SilentlyContinue) { 'alive' } else { 'gone' }"
}
keepers() {
    ./ps.sh <<<"Get-CimInstance Win32_Process -Filter \"Name='wsl.exe'\" | ? { \$_.CommandLine -like '*$H/keeper.sock*' } | % { \$_.ProcessId }" | tr -s '\n' ' '
}

cat >"$S5/win/s5-gui.cfg" <<EOF
report_dir=$WIN\\reports
hold_secs=${HOLD:-30}
keeper_wait_secs=8
native_exe=$WIN\\win\\zookeepr.exe
native_home=$NH
wsl_distro=$D
wsl_cmd=H=$H; mkdir -p \$H; if [ -S "\${XDG_RUNTIME_DIR:-/x}/systemd/private" ]; then systemd-run --user --collect --quiet --unit s5-keeperd-$TAG -p StandardOutput=append:\$H/keeperd.log --setenv=WSL_INTEROP=\$WSL_INTEROP --setenv=WSL_DISTRO_NAME=\$WSL_DISTRO_NAME /mnt/c/dev/zk-s5/linux/s5 keeperd --sock \$H/keeper.sock --interop $MODE; else setsid -f /mnt/c/dev/zk-s5/linux/s5 keeperd --sock \$H/keeper.sock --interop $MODE >\$H/keeperd.log 2>&1 </dev/null; fi; ZOOKEEPR_HOME=\$H exec /mnt/c/dev/zk-s5/linux/zookeepr core connect
EOF
mkdir -p "$S5/reports"
before=$(ls "$S5/reports"/gui-*.txt 2>/dev/null | sort)
echo "== $TAG: launch s5-gui.exe from $L"
case $L in
explorer) w /mnt/c/Windows/explorer.exe "$WIN\\win\\s5-gui.exe" ;;
wt) w /mnt/c/Users/fabro/AppData/Local/Microsoft/WindowsApps/wt.exe -w new cmd /c "$WIN\\win\\s5-gui.exe" ;;
vscode)
    mkdir -p "$S5/vscode/data/User" "$S5/vscode/ws/.vscode"
    cat >"$S5/vscode/data/User/settings.json" <<'EOF'
{ "security.workspace.trust.enabled": false, "task.allowAutomaticTasks": "on", "telemetry.telemetryLevel": "off",
  "update.mode": "none", "workbench.startupEditor": "none", "extensions.autoUpdate": false }
EOF
    cat >"$S5/vscode/ws/.vscode/tasks.json" <<'EOF'
{ "version": "2.0.0", "tasks": [ { "label": "s5-gui", "type": "shell", "command": "C:\\dev\\zk-s5\\win\\s5-gui.exe",
  "runOptions": { "runOn": "folderOpen" }, "presentation": { "reveal": "always" } } ] }
EOF
    # Start-Process returns at once (code.cmd keeps the caller's pipe open).
    ./ps.sh <<<"Start-Process -FilePath 'C:\\Program Files\\Microsoft VS Code\\Code.exe' -ArgumentList '--user-data-dir','$WIN\\vscode\\data','--extensions-dir','$WIN\\vscode\\ext','--new-window','$WIN\\vscode\\ws'"
    ;;
direct) ./ps.sh <<<"Start-Process -FilePath '$WIN\\win\\s5-gui.exe'" ;;
jobrun-deny | jobrun-ok)
    # An outer launcher job (KILL_ON_JOB_CLOSE, breakaway denied or allowed) that goes away after CLOSE_AFTER s.
    flag=; [[ $L == jobrun-ok ]] && flag=--breakaway
    (cd /mnt/c && "$S5/win/s5-win.exe" jobrun $flag --close-after "${CLOSE_AFTER:-40}" -- "$WIN\\win\\s5-gui.exe" \
        >"/tmp/s5-jobrun-$TAG.log" 2>&1 &)
    ;;
esac
report=""
for _ in $(seq 1 120); do
    report=$(comm -13 <(echo "$before") <(ls "$S5/reports"/gui-*.txt 2>/dev/null | grep -v -- '-bridge' | sort) | head -1)
    [[ -n $report ]] && grep -q "chain up" "$report" && break
    sleep 1
done
[[ -n $report ]] || { echo "no GUI report appeared"; exit 1; }
gui=$(basename "$report" .txt); gui=${gui#gui-}
echo "-- report $report (gui pid $gui)"
sed 's/^[0-9]* /   /' "$report"

ndaemon=$(sed -n 's/.*native: daemon pid \([0-9]*\).*/\1/p' "$report" | head -1)
echo "-- open a terminal in each daemon through the CLI"
zkwin project add --folder "$WIN" >/dev/null
zkwin terminal new --cwd "$WIN" -- "C:\\Windows\\System32\\PING.EXE" -n 100000 127.0.0.1 | cut -c1-160
in_d "Z=/mnt/c/dev/zk-s5/linux/zookeepr; export ZOOKEEPR_HOME=$H; \$Z project add --folder /tmp >/dev/null; \$Z terminal new --cwd /tmp -- sleep 7373 | cut -c1-120;
  pid=\$(\$Z core status | sed -n 's/.*\"pid\":\([0-9]*\).*/\1/p'); echo \"wsl daemon \$pid, pty child \$(pgrep -P \$pid)\" | tee $H/before; cat $H/keeperd.log"
nkids=
[[ -n $ndaemon ]] && nkids=$(./ps.sh <<<"Get-CimInstance Win32_Process -Filter \"ParentProcessId=$ndaemon\" | % { \"\$(\$_.ProcessId):\$(\$_.Name)\" }" | tr -s '\n' ' ')
echo "native daemon $ndaemon children: $nkids"
k=$(keepers)
echo "keeper wsl.exe: $k"
[[ -n $k ]] && probe $k

if [[ $CLOSE == --close-launcher ]]; then
    case $L in
    vscode)
        main=$(./ps.sh <<<"Get-CimInstance Win32_Process -Filter \"Name='Code.exe'\" | ? { \$_.CommandLine -like '*zk-s5\\vscode\\data*' -and \$_.CommandLine -notlike '*--type=*' } | % { \$_.ProcessId }" | head -1)
        echo "== close VS Code (WM_CLOSE to main process $main) while the GUI runs"
        w "$S5/win/s5-win.exe" closewin "$main"
        ;;
    *) echo "--close-launcher is only automated for vscode" ;;
    esac
    sleep 5
    echo "gui $gui after closing the launcher: $(alive "$gui")"
fi
for _ in $(seq 1 120); do
    [[ $(alive "$gui") == gone ]] && break
    sleep 1
done
sleep 3
[[ $L == jobrun-* ]] && sed 's/^/   /' "/tmp/s5-jobrun-$TAG.log"
echo "== GUI $gui exited at $(tail -1 "$report" | cut -d' ' -f1); after it:"
for b in $(sed -n 's/.*: bridge pid \([0-9]*\).*/\1/p' "$report"); do echo "   bridge $b: $(alive "$b")"; done
echo "   native daemon $ndaemon: $(alive "$ndaemon"); its children: $(for c in $nkids; do echo -n "${c}=$(alive "${c%%:*}") "; done)"
echo "   native core: $(zkwin core status | cut -c1-120)"
echo "   keepers: $(for p in $k; do echo -n "$p=$(alive "$p") "; done)"
in_d "cat $H/keeperd.log | tail -2"
echo "== wait ${IDLE:-90} s (past the idle timeout) with no WSL window"
sleep "${IDLE:-90}"
running=$( (cd /mnt/c && "$WSL" -l --running -q) | tr -d '\0\r' | grep -cx "$D")
echo "   distro running: $running"
in_d "Z=/mnt/c/dev/zk-s5/linux/zookeepr; export ZOOKEEPR_HOME=$H; pid=\$(\$Z core status | sed -n 's/.*\"pid\":\([0-9]*\).*/\1/p'); echo \"wsl daemon \$pid, pty child \$(pgrep -P \$pid)\" >$H/after; echo before: \$(cat $H/before); echo after: \$(cat $H/after); tail -2 $H/keeperd.log"
echo "   keepers: $(for p in $k; do echo -n "$p=$(alive "$p") "; done)"
echo "== cleanup: stop both daemons and the keeper launcher; measure the distro stop"
zkwin core stop | cut -c1-100
in_d "ZOOKEEPR_HOME=$H /mnt/c/dev/zk-s5/linux/zookeepr core stop; p=\$(sed -n 's/.*keeperd: pid \([0-9][0-9]*\).*/\1/p' $H/keeperd.log | head -1); [ -n \"\$p\" ] && kill \$p; true"
t=$(/usr/bin/date +%s%3N)
if [[ ${MEASURE_STOP:-1} == 1 ]]; then ./wait-stop.sh "$D" "$t" 300; fi
