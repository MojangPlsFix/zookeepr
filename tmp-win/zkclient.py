"""Throwaway client of the Windows server spike: speaks zookeepr's protocol over the stdio of any command.

    zkclient.py <seconds-to-stay> <json list of requests> -- <command...>
Each request is [method, params]; "$T" in a later params is the id the last terminal.new answered. Prints one line for
everything that arrives and how long it took. A request ["sleep", s] waits; ["input", text] types into the last attached stream.
"""
import json, struct, subprocess, sys, threading, time, queue

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
i = sys.argv.index("--")
stay, reqs, cmd = float(sys.argv[1]), json.loads(sys.argv[2]), sys.argv[i + 1:]
t0 = time.time()
def say(*a): print(f"[{time.time()-t0:6.3f}]", *a, flush=True)
p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
def err():
    for line in p.stderr: say("stderr:", line.decode("utf-8", "replace").rstrip())
threading.Thread(target=err, daemon=True).start()
q = queue.Queue()
def exact(n):
    b = b""
    while len(b) < n:
        c = p.stdout.read(n - len(b))
        if not c: return b
        b += c
    return b
def reader():
    while True:
        h = exact(9)
        if len(h) < 9: q.put(("eof", h)); return
        s, k, n = struct.unpack("<IBI", h)
        if k > 8 or n > 16 << 20: q.put(("garbage", h + p.stdout.read(300))); return
        b = exact(n)
        q.put((s, k, b))
threading.Thread(target=reader, daemon=True).start()
def send(s, k, b): p.stdin.write(struct.pack("<IBI", s, k, len(b)) + b); p.stdin.flush()
def msg(o): send(0, 0, json.dumps(o).encode())
out = b""
def pump(until, match=None):
    global out
    while time.time() < until:
        try: f = q.get(timeout=max(0.01, until - time.time()))
        except queue.Empty: return None
        if f[0] in ("eof", "garbage"): say(f[0], f[1][:400]); return "end"
        s, k, b = f
        if k == 0:
            o = json.loads(b)
            if match and match(o): return o
            if "ev" in o or o.get("event"): 
                if VERBOSE: say("event", json.dumps(o)[:200])
        elif k in (1,): out += b; send(s, 2, struct.pack("<I", len(b)))
    return None
VERBOSE = "--events" in sys.argv[:i]
try:
    msg({"hello": {"proto": 2, "client": "app", "build": "0.1.0-spike+00000000", "features": ["app.over_ssh"], "app": "spike-" + str(time.time_ns())}})
except OSError as e: say("write failed", e)
w = pump(time.time() + 45, lambda o: "welcome" in o or "refused" in o)
if w == "end" or w is None:
    say("NO WELCOME; exit", p.poll()); time.sleep(0.5); p.kill(); sys.exit(1)
if "welcome" in w and any(m == "terminal.new" for m, _ in reqs): reqs.insert(0, ["project.add", {"path": "C:\\zk" if "zookeepr.exe" in " ".join(cmd) else "/root", "folder": True}])
for m, prm in reqs:
    if m == "terminal.new": prm.setdefault("cwd", "C:\\zk" if "zookeepr.exe" in " ".join(cmd) else "/root")
if "welcome" in w:
    x = w["welcome"]
    say("welcome", {k: x.get(k) for k in ("build", "pid", "live_terminals", "persistence", "warnings", "harnesses", "features")}, x["env"])
else: say(w)
term = stream = None
for n, (m, prm) in enumerate(reqs, 1):
    if m == "sleep": pump(time.time() + prm); continue
    if m in ("input", "echo") and stream is None: say(m, "skipped, no stream"); continue
    if m == "input": send(stream, 1, prm.encode()); say("typed", repr(prm)); continue
    if m == "big":
        import base64
        part = base64.b64encode(b"x" * 262144).decode(); a = time.time(); bad = None; up = "u" + str(time.time_ns())
        for j in range(prm):
            p2 = {"id": term, "data": part, "last": j == prm - 1}
            if j == 0: p2.update(total=262144 * prm, name="big.bin")
            msg({"id": 5000 + j, "m": "terminal.put_part", "p": p2})
            r = pump(time.time() + 20, lambda o, j=j: o.get("id") == 5000 + j)
            if r in (None, "end") or "err" in r: bad = (j, r); break
        say(f"{prm} parts of 256 KB in {time.time()-a:.2f} s, trouble: {bad}"); continue
    if m == "echo":
        lat = []
        pump(time.time() + 1)
        for j in range(prm):
            a, l = time.time(), len(out); send(stream, 1, b"x")
            while len(out) == l and time.time() - a < 2: pump(time.time() + 0.002)
            lat.append((time.time() - a) * 1000); pump(time.time() + 0.02)
        lat.sort(); say(f"key echo ms: p50 {lat[len(lat)//2]:.2f} p95 {lat[int(len(lat)*.95)]:.2f} max {lat[-1]:.2f}"); continue
    prm = json.loads(json.dumps(prm).replace("$T", term or ""))
    a = time.time(); msg({"id": n, "m": m, "p": prm})
    r = pump(time.time() + 60, lambda o: o.get("id") == n)
    if r in (None, "end"): say(m, "NO ANSWER"); break
    ok = r.get("ok")
    if m == "terminal.new" and isinstance(ok, dict): term = ok.get("id") or ok.get("terminal", {}).get("id")
    if m == "terminal.attach" and isinstance(ok, dict): stream = ok["stream"]
    if m == "terminal.read" and isinstance(ok, dict): say(m, "->", json.dumps(ok, ensure_ascii=False)[:6000])
    else: say(m, f"{(time.time()-a)*1000:.1f} ms ->", json.dumps(r, ensure_ascii=False)[:500])
pump(time.time() + stay)
if out: say("stream bytes", len(out), "tail", repr(out[-300:].decode("utf-8", "replace")))
p.stdin.close()
try: say("bridge exit", p.wait(5))
except subprocess.TimeoutExpired: say("bridge did not end; killed"); p.kill()
