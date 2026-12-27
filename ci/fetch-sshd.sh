#!/usr/bin/env bash
# The SSH tests run the system's `sshd` as a normal user (crates/zookeepr-testkit/src/sshd.rs). Where openssh-server is not
# installed, this downloads the distro's package and unpacks it into target/sshd/ (or $1), without sudo and without a
# service. Fedora and its relatives, Debian and Ubuntu.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "${1:-target/sshd}"
out=$(realpath "${1:-target/sshd}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
mkdir package
if command -v dnf >/dev/null; then
    dnf download --arch x86_64 openssh-server >/dev/null
    rpm2archive --nocompression - <"$(ls openssh-server-*.rpm)" | tar -x -C package
elif command -v apt-get >/dev/null; then
    apt-get download openssh-server >/dev/null
    dpkg-deb --fsys-tarfile openssh-server_*.deb | tar -x -C package
else
    echo "fetch-sshd: neither dnf nor apt-get here: install openssh-server" >&2
    exit 1
fi
# The server and, from 9.8 and 10.0 on, the programs it starts for a connection.
for file in usr/{bin,sbin}/sshd usr/{lib,libexec}/openssh/sshd-{session,auth}; do
    [[ ! -f package/$file ]] || install -D "package/$file" "$out/$file"
done
sshd=$(find "$out" -name sshd -type f)
echo "sshd ok: $sshd ($("$sshd" -V 2>&1 | grep -o 'OpenSSH_[^ ,]*' | head -n 1))"
