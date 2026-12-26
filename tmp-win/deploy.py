"""Tries the draft: a small starter in the command line reads connect.ps1 from stdin, then the files, then the protocol."""
import base64, hashlib, json, os, secrets, struct, subprocess, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
FILES = ["zookeepr.exe", "ghostty-vt.dll", "conpty\\conpty.dll", "conpty\\x64\\OpenConsole.exe"]
ASYNC = True
def starter(n):
    # sshd's pipe is an overlapped one: only a FileStream opened as asynchronous reads it reliably, the console's own stream hangs.
    o = ("$q=[Console]::OpenStandardInput();$h=$q.GetType().GetField('_handle',[Reflection.BindingFlags]'NonPublic,Instance').GetValue($q);$in=New-Object IO.FileStream($h,[IO.FileAccess]::Read,1,$true);"
         if ASYNC else "$in=[Console]::OpenStandardInput();")
    s = f"$ProgressPreference='SilentlyContinue';{o}$b=New-Object byte[] {n};$o=0;while($o -lt {n}){{$r=$in.Read($b,$o,{n}-$o);if($r -le 0){{exit 9}};$o+=$r}};iex([Text.Encoding]::UTF8.GetString($b))"
    return "powershell -NoProfile -NonInteractive -InputFormat None -ExecutionPolicy Bypass -EncodedCommand " + base64.b64encode(s.encode("utf-16-le")).decode()
def fast(key, nonce, slow):
    return f"cmd /d /c \"cd /d %LOCALAPPDATA%\\zookeepr\\core\\{key}&if exist ..\\{key}\\zookeepr.exe (echo {nonce} ready&zookeepr core connect) else (echo {nonce} script&{slow})\""
def go(lib, user, auth, src, key="spike-00000001", usefast=False, flip=False, cut=None):
    nonce = secrets.token_hex(8); data = []; spec = []
    for f in FILES:
        b = open(os.path.join(src, f.replace("\\", os.sep)), "rb").read(); data.append(b)
        spec.append(f"@('{f}',{len(b)},'{hashlib.sha256(b).hexdigest()}')")
    script = f"$id='{nonce}';$key='{key}';$files=@({','.join(spec)})\n" + open(os.path.join(os.path.dirname(__file__), "connect.ps1")).read()
    raw = script.encode(); cmd = starter(len(raw))
    if usefast: cmd = fast(key, nonce, cmd)
    t = time.time(); p = subprocess.Popen(lib.args(user, auth) + [cmd], stdin=-1, stdout=-1, stderr=-1, env=lib.env(auth), bufsize=0)
    errs = []; threading.Thread(target=lambda: [errs.append(l.decode("utf-8", "replace").rstrip()) for l in p.stderr], daemon=True).start()
    timer = threading.Timer(60, p.kill); timer.start()
    def lap(x): print(f"    [{time.time()-t:6.2f}] {x}", flush=True)
    print(f"--- deploy as {user}/{auth} fast={usefast} flip={flip} cut={cut}; command is {len(cmd)} chars, script {len(raw)}", flush=True)
    sent = 0
    def answer():
        noise = b""; line = b""
        while True:
            c = p.stdout.read(1)
            if not c: return None, noise + line
            line += c
            if c == b"\n":
                if line.startswith(nonce.encode()): return line.decode().strip()[17:], noise
                noise += line; line = b""
    if not usefast: p.stdin.write(raw)
    ok = None
    while True:
        a, noise = answer(); lap(f"answer {a!r}, before it {noise[:300]!r}")
        if a is None: break
        if a.startswith("script"): p.stdin.write(raw); continue
        if a.startswith("missing"):
            blob = b"".join(data)
            if flip: blob = blob[:5000] + bytes([blob[5000] ^ 1]) + blob[5001:]
            if cut: blob = blob[:cut]
            try: p.stdin.write(blob); lap(f"sent {len(blob)}")
            except OSError as e: lap(f"write failed {e}")
            if cut: p.stdin.close()
            continue
        if a.startswith(("installed", "ready")): ok = True
        break
    if ok:
        def msg(o): b = json.dumps(o).encode(); p.stdin.write(struct.pack("<IBI", 0, 0, len(b)) + b)
        def exact(n):
            b = b""
            while len(b) < n:
                c = p.stdout.read(n - len(b))
                if not c: raise EOFError(b)
                b += c
            return b
        try:
            msg({"hello": {"proto": 2, "client": "app", "build": "0.1.0+00000000", "features": []}})
            n = struct.unpack("<IBI", exact(9))[2]; w = json.loads(exact(n)); lap("first message " + json.dumps(w)[:260])
            msg({"id": 1, "m": "core.status", "p": {}})
            seen = 0
            while seen < 1:
                h = struct.unpack("<IBI", exact(9)); b = exact(h[2])
                if h[1] == 0 and json.loads(b).get("id") == 1: lap(b[:200]); seen = 1
        except Exception as e: lap(f"protocol failed: {e!r}")
    p.stdin.close(); 
    try: p.wait(10)
    except subprocess.TimeoutExpired: p.kill(); lap("killed")
    timer.cancel(); lap(f"exit {p.returncode}"); print("    stderr: " + " | ".join(errs)[:900], flush=True)
