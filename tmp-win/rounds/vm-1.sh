set -x
out=$1; T=$RUNNER_TEMP
df -h / /mnt; free -g; nproc
sudo rm -rf /usr/share/dotnet /usr/local/lib/android /opt/ghc /opt/hostedtoolcache/CodeQL /usr/local/.ghcup &
ssh-keygen -q -t ed25519 -N '' -C zkspike -f "$T/zkkey"
echo "Zk!$(openssl rand -hex 12)aA1" >"$T/zkpw"
printf '#!/bin/sh\necho "$ZK_PW"\n' >"$T/askpass.sh"; chmod +x "$T/askpass.sh"
mkdir -p "$T/oem" "$T/shared" "$T/storage"; chmod 777 "$T/shared"
cp tmp-win/oem/* tmp-win/setup.ps1 tmp-win/ctx.cs "$T/oem/"
{ cat "$T/zkkey.pub"; cat "$T/zkpw"; } >"$T/oem/secret.txt"
wait
df -h /
docker run -d --name win --device=/dev/kvm --device=/dev/net/tun --cap-add NET_ADMIN -e VERSION="$WIN_VERSION" -e RAM_SIZE=10G \
    -e CPU_CORES=4 -e DISK_SIZE=64G -p 2222:22 -p 8006:8006 -v "$T/storage:/storage" -v "$T/shared:/shared" -v "$T/oem:/oem" \
    --stop-timeout 120 dockurr/windows@sha256:16fd7c39a3e48bb946d29c59dc6015942e5b900a1fa5d7e5552053bfc48ee2ea
for i in $(seq 1 240); do
    sleep 15
    if [ -e "$T/shared/setup.log" ]; then echo "setup log after $((i * 15)) s"; break; fi
    if [ $((i % 20)) = 0 ]; then docker logs --tail 3 win 2>&1; df -h / | tail -1; fi
done
docker logs --tail 40 win 2>&1
cat "$T/shared/setup.log"
sleep 45
for i in $(seq 1 40); do
    ssh -i "$T/zkkey" -p 2222 -o StrictHostKeyChecking=no -o "UserKnownHostsFile=$T/zkknown" -o BatchMode=yes -o ConnectTimeout=8 Docker@127.0.0.1 "query user & whoami & ver" && break
    sleep 10
done
