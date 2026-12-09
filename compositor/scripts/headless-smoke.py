#!/usr/bin/env python3
"""headless 冒烟：向 --backend headless 的 aos-comp 发 WillPatch，验证定向回执与账本。"""
import json
import os
import socket
import sys
import time

SOCK = os.environ.get("AOS_SOCK", "/tmp/aosrt/aos/ipc.sock")


def send(req, expect_type, timeout=5.0):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(timeout)
    s.connect(SOCK)
    s.sendall((json.dumps(req) + "\n").encode())
    buf = b""
    deadline = time.time() + timeout
    while time.time() < deadline:
        chunk = s.recv(65536)
        if not chunk:
            break
        buf += chunk
        while b"\n" in buf:
            line, buf = buf.split(b"\n", 1)
            if not line.strip():
                continue
            ev = json.loads(line)
            if ev.get("type") == expect_type:
                s.close()
                return ev
    s.close()
    raise SystemExit("FAIL: 未收到 %s，缓冲=%r" % (expect_type, buf))


for i in range(120):
    if os.path.exists(SOCK):
        break
    time.sleep(0.25)
else:
    raise SystemExit("FAIL: socket 未出现: %s" % SOCK)
print("socket ready:", SOCK)

ok = send(
    {
        "type": "WillPatch",
        "request_id": 41,
        "actor": "agent",
        "path": "theme.package",
        "new": "Tokyo Night",
        "reason": "headless smoke",
    },
    "WillApplied",
)
assert ok["request_id"] == 41, ok
assert ok["ok"] is True, ok
assert ok["generation"] == 1, ok
print("PASS WillPatch -> WillApplied:", ok)

bad = send(
    {
        "type": "WillPatch",
        "request_id": 42,
        "actor": "agent",
        "path": "usr.bin.evil",
        "new": "pwn",
        "reason": "should be rejected",
    },
    "WillApplied",
)
assert bad["request_id"] == 42, bad
assert bad["ok"] is False, bad
assert bad["generation"] == 1, bad
print("PASS illegal path rejected, generation unchanged:", bad)

snap = send({"type": "WillGet", "request_id": 43}, "WillSnapshot")
assert snap["request_id"] == 43, snap
assert snap["generation"] == 1, snap
print("PASS WillGet:", snap)
