#!/usr/bin/env python3
"""通过 QEMU monitor unix socket 抓取虚拟机画面

用法：sudo python3 /tmp/aos-shot.py <monitor-sock> <output.png> [qmp]
"""
import socket
import subprocess
import sys
import time

mon = sys.argv[1] if len(sys.argv) > 1 else "/tmp/aos-mon.sock"
out = sys.argv[2] if len(sys.argv) > 2 else "/tmp/aos-screen.png"

ppm = "/tmp/aos-screen.ppm"
fd = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
fd.settimeout(5)
fd.connect(mon)
fd.sendall(f"screendump {ppm}\n".encode())
time.sleep(1.5)
try:
    fd.recv(65536)
except socket.timeout:
    pass
fd.close()

subprocess.run(["convert", ppm, out], check=True)
print(f"saved {out}")
