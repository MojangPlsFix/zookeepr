head("12 MB on stdin: who takes them")
import base64
X = r"C:\zk\ctx.exe"
BIG = os.urandom(12 << 20)
import tarfile, io
bio = io.BytesIO(); tf = tarfile.open(fileobj=bio, mode="w"); ti = tarfile.TarInfo("big.bin"); ti.size = len(BIG); tf.addfile(ti, io.BytesIO(BIG)); tf.close(); TAR = bio.getvalue()
def enc(s): return base64.b64encode(s.encode("utf-16-le")).decode()
READ = "$i=[Console]::OpenStandardInput();$b=New-Object byte[] 65536;$n=0;$k=0;while(($r=$i.Read($b,0,65536)) -gt 0){$n+=$r;$k++};\"$n in $k reads\""
for name, cmd, data in (
    ("ctx, 64 KB reads", X + " recv 65536", BIG), ("ctx, 4 KB reads", X + " recv 4096", BIG), ("tar", r"tar -xvf - -C C:\zk\out", TAR), ("tar through powershell -File-less", "powershell -NoProfile -NonInteractive -InputFormat None -Command tar -xvf - -C C:\\zk\\out", TAR),
    ("powershell", "powershell -NoProfile -NonInteractive -EncodedCommand " + enc(READ), BIG), ("powershell, no input format", "powershell -NoProfile -NonInteractive -InputFormat None -EncodedCommand " + enc(READ), BIG),
    ("powershell, 100 KB", "powershell -NoProfile -NonInteractive -InputFormat None -EncodedCommand " + enc(READ), BIG[:100000]), ("powershell, 30 KB", "powershell -NoProfile -NonInteractive -InputFormat None -EncodedCommand " + enc(READ), BIG[:30000]),
    ("findstr to a file", r'findstr "^" > C:\zk\out\f.txt & for %I in (C:\zk\out\f.txt) do @echo %~zI', b"0123456789\r\n" * 100000)):
    print("==", name); run("zkuser", cmd, inp=data, timeout=25)
head("the same over sftp")
big = os.path.join(T, "big.bin"); open(big, "wb").write(BIG); bat_ = os.path.join(T, "sftp.txt"); open(bat_, "w").write(f'put "{big}" /C:/zk/out/sftp.bin\nls -l /C:/zk/out/sftp.bin\n')
a = [x for x in args("zkuser") if x != "-T"][:-1]; a[0] = SSH.replace("ssh.exe", "sftp.exe") if WIN else "sftp"; a[a.index("-p")] = "-P"; i = a.index("--"); a = a[:i] + ["-b", bat_, "zkuser@" + HOST]
t = time.time()
try: r = subprocess.run(a, capture_output=True, timeout=60); print("sftp rc", r.returncode, f"{time.time()-t:.1f}s", (r.stdout + r.stderr).decode("utf-8", "replace")[-400:])
except subprocess.TimeoutExpired: print("sftp TIMEOUT")
head("the core's bridge with much going up")
client("zkuser", 1, [["terminal.new", {}], ["sleep", 2], ["big", 40]], r"C:\zk\zookeepr.exe core connect")
