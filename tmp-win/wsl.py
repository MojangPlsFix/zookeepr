head("WSL over ssh")
W = [r"C:\Windows\System32\wsl.exe", r'"C:\Program Files\WSL\wsl.exe"']
os.environ["WSL_UTF8"] = "1"
ps(CTL, r"Get-WindowsOptionalFeature -Online -FeatureName Microsoft-Windows-Subsystem-Linux,VirtualMachinePlatform | Format-Table FeatureName,State; Test-Path 'C:\Program Files\WSL\wsl.exe'")
import re, urllib.request
base = "https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/x86_64/"
n = sorted(set(re.findall(r"alpine-minirootfs-[\d.]+-x86_64\.tar\.gz", urllib.request.urlopen(base).read().decode())))[-1]
open(r"C:\zk\alpine.tar.gz", "wb").write(urllib.request.urlopen(base + n).read())
for u, a in (("zkuser", "key"), ("zkuser", "password"), ("zkadmin", "key")):
    for w in W:
        run(u, f"set WSL_UTF8=1& {w} --status", a, timeout=60); run(u, f"set WSL_UTF8=1& {w} -l -v", a, timeout=60)
w = W[1] if os.path.exists(r"C:\Program Files\WSL\wsl.exe") else W[0]
run("zkuser", rf"set WSL_UTF8=1& {w} --import zk C:\zk\out\wsl C:\zk\alpine.tar.gz --version 1", timeout=180)
for x in W: run("zkuser", rf"set WSL_UTF8=1& {x} -d zk -- uname -a", timeout=60)
z = r"C:\zk\linux\zookeepr"
if os.path.exists(z):
    run("zkuser", rf'{w} -d zk -- sh -c "cp /mnt/c/zk/linux/zookeepr /root/z && chmod 755 /root/z && /root/z --version"', timeout=60)
    client("zkuser", 1, [["terminal.new", {"argv": ["sleep", "500"]}], ["sleep", 2], ["core.status", {}]], rf"{w} -d zk --exec /root/z core connect")
    time.sleep(12); head("12 s later"); run("zkuser", rf"{w} -d zk -- ps -o pid,args", timeout=60); procs(("wsl.exe", "wslhost.exe", "wslservice.exe"))
    client("zkuser", 0, [["terminal.list", {}]], rf"{w} -d zk --exec /root/z core connect")
head("the desktop's distro seen from ssh, and the other way round")
desk("wsl", f"set WSL_UTF8=1\n{w} -l -v\n{w} -d zk -- id")
