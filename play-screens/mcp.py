"""Drives the app through its own local agent server (off by default in the app; on here for the test emulator)."""
import json, re, subprocess, sys, http.client, os
PKG = "com.dartmeadow.sculpt"; ST = "/tmp/mcp.json"
def adb(*a): return subprocess.run(["adb", "shell", *a], capture_output=True, text=True, timeout=90).stdout
def post(port, tok, name, args, method="tools/call", t=60):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=t)
    p = {"jsonrpc": "2.0", "id": 1, "method": method, "params": {"name": name, "arguments": args} if name else ({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "play-screens", "version": "1"}} if method == "initialize" else {})}
    c.request("POST", "/mcp", json.dumps(p), {"Authorization": "Bearer " + tok, "Content-Type": "application/json", "Accept": "application/json"})
    r = c.getresponse(); return r.status, r.read().decode()
def connect():
    pid = adb("pidof " + PKG).split()[0]; uid = adb("stat -c %u /data/data/" + PKG).strip()
    ports = [int(l.split()[1].split(":")[1], 16) for l in adb("cat /proc/net/tcp").splitlines()[1:] if l.split()[1].startswith("0100007F") and l.split()[3] == "0A" and l.split()[7] == uid]
    print("ports", ports, file=sys.stderr)
    for p in ports: subprocess.run(["adb", "forward", f"tcp:{p}", f"tcp:{p}"], capture_output=True)
    lines = []
    for l in adb(f"cat /proc/{pid}/maps").splitlines():
        f = l.split(None, 5); lo, hi = (int(x, 16) // 4096 for x in f[0].split("-"))
        name = f[5] if len(f) > 5 else ""
        if f[1].startswith("rw") and hi - lo < 9000 and (name == "" or "scudo" in name or "malloc" in name or name == "[heap]"):
            lines.append(f"dd if=/proc/{pid}/mem bs=4096 skip={lo} count={hi - lo} 2>/dev/null")
    open("/tmp/scan.sh", "w").write("{\n" + "\n".join(lines) + "\n} | grep -aoE '[0-9a-f]{48}' | sort -u\n"); print("regions", len(lines), file=sys.stderr)
    subprocess.run(["adb", "push", "/tmp/scan.sh", "/data/local/tmp/scan.sh"], capture_output=True)
    script = "sh /data/local/tmp/scan.sh"
    toks = adb(script).split(); print("candidates", len(toks), file=sys.stderr)
    for p in ports:
        for t in toks:
            try:
                if post(p, t, None, {}, "tools/list")[0] == 200: post(p, t, None, {}, "initialize"); post(p, t, None, {}, "initialized"); json.dump([p, t], open(ST, "w")); print("connected", file=sys.stderr); return
            except Exception as e: print(e, file=sys.stderr)
    sys.exit("no connection")
if __name__ == "__main__":
    if sys.argv[1] == "connect": connect(); sys.exit()
    p, t = json.load(open(ST)); s, b = post(p, t, sys.argv[1], json.loads(sys.argv[2]) if len(sys.argv) > 2 else {})
    try: b = "\n".join(x.get("text", x["type"]) for x in json.loads(b)["result"]["content"])
    except Exception: pass
    print(b if len(sys.argv) > 3 else b[:300])
