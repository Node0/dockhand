#!/usr/bin/env python3
"""Phase 0 proof: run the spike binary's TUI in a real pseudo-terminal and
complete an MCP handshake over stdio. Usage: prove.py <binary>"""
import fcntl, json, os, pty, re, select, struct, subprocess, sys, termios, time

binary = sys.argv[1]

def read_for(fd, seconds):
    out, end = b"", time.time() + seconds
    while time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            try: out += os.read(fd, 65536)
            except OSError: break
    return out

mode = sys.argv[2] if len(sys.argv) > 2 else "tui"
pid, fd = pty.fork()
if pid == 0:
    os.execv(binary, [binary, mode])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
first = read_for(fd, 1.0)
later = read_for(fd, 1.5)          # no input sent: any output is a background redraw
ticks = [int(n) for n in re.findall(rb"ticks=(\d+)", first + later)]
plain = re.sub(rb"\x1b\[[0-9;?]*[a-zA-Z]", b"", later)
os.write(fd, b"m"); modal = read_for(fd, 0.6)
os.write(fd, b"\x1b"); read_for(fd, 0.6)
os.write(fd, b"q"); read_for(fd, 0.6)
_, status = os.waitpid(pid, 0)
print("mode:", mode, "| preamble:", first.split(b"\x1b")[0].decode().strip())
print("tui: alt screen entered:", b"\x1b[?1049h" in first)
print("tui: table drawn:", b"nvme0n1" in first)
print("tui: redraw with no input, bytes:", len(later), "tick digits seen:", bool(re.search(rb"\d", plain)))
print("tui: modal drawn on key:", b"MODAL" in modal)
print("tui: clean exit:", os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0)

p = subprocess.Popen([binary, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
def rpc(obj, expect=True):
    p.stdin.write((json.dumps(obj) + "\n").encode()); p.stdin.flush()
    return json.loads(p.stdout.readline()) if expect else None
init = rpc({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
    "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "prove", "version": "0"}}})
rpc({"jsonrpc": "2.0", "method": "notifications/initialized"}, expect=False)
tools = rpc({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
call = rpc({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "echo", "arguments": {"text": "ahoy"}}})
p.stdin.close(); p.wait(timeout=5)
print("mcp: protocol", init["result"]["protocolVersion"], "server", init["result"]["serverInfo"]["name"])
print("mcp: tools", [t["name"] for t in tools["result"]["tools"]])
print("mcp: echo ->", call["result"]["content"][0]["text"])
print("mcp: exit", p.returncode, "stderr bytes", len(p.stderr.read()))
