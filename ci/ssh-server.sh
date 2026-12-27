#!/usr/bin/env bash
# The real server of the SSH tests (testing/E2E.md §5.3a): logins that logind manages, which the testkit's own `Sshd` has
# not. For a throwaway machine with systemd; `systemd-linux` of e2e-nightly.yml makes its runner one.
#
#   ci/ssh-server.sh users KEY.pub   four users that KEY signs in as: zk-ssh-plain; zk-ssh-linger, with linger; and
#                                    zk-ssh-killed and zk-ssh-asks, whose processes logind ends at logout (the test of
#                                    `core.linger` turns linger on for zk-ssh-asks and off again)
#   ci/ssh-server.sh local DIR       `users`, root's key too, and an sshd of its own on 127.0.0.1:2222; DIR gets the key and
#                                    the `config` that ZOOKEEPR_TEST_SSH_SERVER=DIR names
#   ci/ssh-server.sh remove          the users, their files and processes, and the sshd
#
# Runs as root or with sudo. Every name starts with `zk-ssh`; no other user's logins change.
set -euo pipefail

users=(zk-ssh-plain zk-ssh-linger zk-ssh-killed zk-ssh-asks)
logind=/etc/systemd/logind.conf.d/zk-ssh.conf
sshd=zk-ssh-sshd
port=2222
root=()
[[ $(id -u) == 0 ]] || root=(sudo)

reload_logind() { "${root[@]}" systemctl reload-or-restart systemd-logind; }

make_users() {
    local key user
    key=$(cat "$1")
    for user in "${users[@]}"; do
        id "$user" >/dev/null 2>&1 || "${root[@]}" useradd --create-home --shell /bin/bash "$user"
        trust "$user" "$key"
    done
    "${root[@]}" loginctl enable-linger zk-ssh-linger
    "${root[@]}" mkdir -p "${logind%/*}"
    printf '[Login]\nKillUserProcesses=yes\nKillOnlyUsers=zk-ssh-killed zk-ssh-asks\n' | "${root[@]}" tee "$logind" >/dev/null
    reload_logind
}

# `user` may sign in with `key`.
trust() {
    "${root[@]}" bash -s "$1" "$2" <<'SH'
set -euo pipefail
home=$(getent passwd "$1" | cut -d: -f6)
install -d -m 700 -o "$1" -g "$(id -g "$1")" "$home/.ssh"
grep -qxF -- "$2" "$home/.ssh/authorized_keys" 2>/dev/null || printf '%s\n' "$2" >>"$home/.ssh/authorized_keys"
chown "$1:" "$home/.ssh/authorized_keys"
chmod 600 "$home/.ssh/authorized_keys"
SH
}

case ${1:-} in
users)
    make_users "${2:?usage: ci/ssh-server.sh users KEY.pub}"
    ;;
local)
    dir=${2:?usage: ci/ssh-server.sh local DIR}
    mkdir -p "$dir"
    dir=$(realpath "$dir")
    [[ -f $dir/key ]] || ssh-keygen -q -t ed25519 -N '' -C zk-ssh-test -f "$dir/key"
    make_users "$dir/key.pub"
    trust root "$(cat "$dir/key.pub")"
    # The distro's sshd_config, so that a login goes through PAM and logind as on any server.
    "${root[@]}" ssh-keygen -A >/dev/null
    "${root[@]}" systemd-run --quiet --unit="$sshd" --property=RuntimeDirectory=sshd --property=RuntimeDirectoryPreserve=yes \
        --property=KillMode=process "$(command -v sshd || echo /usr/sbin/sshd)" -D -e -p "$port" \
        -o ListenAddress=127.0.0.1 -o PermitRootLogin=prohibit-password -o PubkeyAuthentication=yes \
        -o AuthorizedKeysFile=.ssh/authorized_keys -o UsePAM=yes
    for _ in $(seq 1 100); do
        ssh-keyscan -T 1 -p "$port" -t ed25519 127.0.0.1 2>/dev/null >"$dir/known_hosts" && [[ -s $dir/known_hosts ]] && break
        sleep 0.1
    done
    [[ -s $dir/known_hosts ]] || { "${root[@]}" journalctl -u "$sshd" --no-pager >&2; exit 1; }
    {
        for user in "${users[@]}"; do printf 'Host %s\n  User %s\n' "${user#zk-ssh-}" "$user"; done
        printf 'Host root\n  User root\n'
        printf 'Host *\n  HostName 127.0.0.1\n  Port %s\n' "$port"
        printf '  IdentityFile %s/key\n  IdentitiesOnly yes\n  IdentityAgent none\n' "$dir"
        printf '  UserKnownHostsFile %s/known_hosts\n  StrictHostKeyChecking yes\n' "$dir"
    } >"$dir/config"
    ssh -F "$dir/config" -o BatchMode=yes plain true
    echo "ssh-server: ok: ZOOKEEPR_TEST_SSH_SERVER=$dir"
    ;;
remove)
    "${root[@]}" systemctl stop "$sshd" 2>/dev/null || true
    for user in "${users[@]}"; do
        id "$user" >/dev/null 2>&1 || continue
        "${root[@]}" loginctl disable-linger "$user" || true
        "${root[@]}" loginctl terminate-user "$user" 2>/dev/null || true
        "${root[@]}" pkill -KILL -u "$user" || true
        "${root[@]}" userdel --remove --force "$user"
    done
    "${root[@]}" rm -f "$logind"
    reload_logind
    ;;
*)
    echo "usage: ci/ssh-server.sh users KEY.pub | local DIR | remove" >&2
    exit 64
    ;;
esac
