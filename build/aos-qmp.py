#!/usr/bin/env python3
"""通过 QMP 抓取 QEMU 虚拟机画面并转成 PNG

用法：sudo python3 /tmp/aos-qmp.py <qmp-sock> <output.png>
"""
import json
import socket
import subprocess
import sys
import time

sock = sys.argv[1] if len(sys.argv) > 1 else "/tmp/aos-qmp.sock"
out = sys.argv[2] if len(sys.argv) > 2 else "/tmp/aos-screen.png"
ppm = "/tmp/aos-screen.ppm"

fd = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
fd.settimeout(10)
fd.connect(sock)


def send(obj):
    fd.sendall((json.dumps(obj) + "\n").encode())


def read_until(event="RETURN"):
    buf = b""
    while True:
        chunk = fd.recv(65536)
        if not chunk:
            break
        buf += chunk
        text = buf.decode(errors="replace")
        for line in text.splitlines():
            if not line.strip():
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            if msg.get("return") is not None or "error" in msg:
                return msg
    return None


read_until()  # greeting
send({"execute": "qmp_capabilities"})
read_until()
send({"execute": "human-monitor-command", "arguments": {"command-line": f"screendump {ppm}"}})
print(read_until())
fd.close()

time.sleep(0.5)
subprocess.run(["convert", ppm, out], check=True)
print(f"saved {out}")
