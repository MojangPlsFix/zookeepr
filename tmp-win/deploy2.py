"""The second draft: no PowerShell, only cmd and tar.exe in one command line; the files go as one tar."""
import io, json, os, secrets, struct, subprocess, sys, tarfile, threading, time
FILES = ["zookeepr.exe", "ghostty-vt.dll", "conpty/conpty.dll", "conpty/x64/OpenConsole.exe"]
def archive(src):
    b = io.BytesIO(); t = tarfile.open(fileobj=b, mode="w", format=tarfile.USTAR_FORMAT)
    for f in FILES: t.add(os.path.join(src, *f.split("/")), f)
    t.close(); return b.getvalue()
def command(key, n, bash=False):
    s = "//" if bash else "/"
    return (f'cmd {s}d {s}c "cd /d %LOCALAPPDATA%&(if not exist zookeepr\\core md zookeepr\\core)&cd zookeepr\\core&if exist {key}\\zookeepr.exe (echo {n} ready&{key}\\zookeepr.exe core connect) '
            f'else (md .tmp-{n}&echo {n} missing&tar -xf - -C .tmp-{n}&&.tmp-{n}\\zookeepr.exe --version&&ren .tmp-{n} {key}&&echo {n} installed&&{key}\\zookeepr.exe core connect||(echo {n} failed&rd /s /q .tmp-{n}))"')
def go(lib, user, auth, tar, key="spike-00000001", bash=False, cut=None, wrap=None):
    n = secrets.token_hex(8); cmd = command(key, n, bash)
    if wrap: cmd = wrap + " " + cmd
    t = time.time(); p = subprocess.Popen(lib.args(user, auth) + [cmd], stdin=-1, stdout=-1, stderr=-1, env=lib.env(auth), bufsize=0)
    errs = []; threading.Thread(target=lambda: [errs.append(l.decode("utf-8", "replace").rstrip()) for l in p.stderr], daemon=True).start()
    timer = threading.Timer(40, p.kill); timer.start()
    def lap(x): print(f"    [{time.time()-t:6.2f}] {x}", flush=True)
    print(f"--- cmd and tar as {user}/{auth} {key} bash={bash} cut={cut} wrap={wrap}; command is {len(cmd)} chars", flush=True)
    def answer():
        noise = b""; line = b""
        while True:
            c = p.stdout.read(1)
            if not c: return None, noise + line
            line += c
            if c == b"\n":
                if line.startswith(n.encode()): return line.decode().strip()[17:], noise
                noise += line; line = b""
    ok = False
    while True:
        a, noise = answer(); lap(f"answer {a!r}, before it {noise[:300]!r}")
        if a == "missing":
            data = tar[:cut] if cut else tar
            try: p.stdin.write(data); lap(f"sent {len(data)}")
            except OSError as e: lap(f"write failed {e}")
            if cut: p.stdin.close()
            continue
        ok = a in ("ready", "installed"); break
    if ok:
        def exact(k):
            b = b""
            while len(b) < k:
                c = p.stdout.read(k - len(b))
                if not c: raise EOFError(b)
                b += c
            return b
        try:
            for o in ({"hello": {"proto": 2, "client": "app", "build": "0.1.0+00000000", "features": []}}, {"id": 1, "m": "core.status", "p": {}}):
                b = json.dumps(o).encode(); p.stdin.write(struct.pack("<IBI", 0, 0, len(b)) + b)
                h = struct.unpack("<IBI", exact(9)); lap("message " + exact(h[2])[:120].decode("utf-8", "replace"))
        except Exception as e: lap(f"protocol failed: {e!r}")
    try: p.stdin.close(); p.wait(10)
    except (OSError, subprocess.TimeoutExpired) as e: p.kill(); lap(f"killed {type(e).__name__}")
    timer.cancel(); lap(f"exit {p.returncode}"); print("    stderr: " + " | ".join(errs)[:700], flush=True)
