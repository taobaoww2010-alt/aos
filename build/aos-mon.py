#!/usr/bin/env python3
"""向 QEMU monitor 发送命令并打印完整回应

用法：sudo python3 /tmp/aos-mon.py <monitor-sock> <command>
"""
import socket
import sys
import time

mon = sys.argv[1]
cmd = sys.argv[2]

fd = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
fd.settimeout(3)
fd.connect(mon)
fd.sendall((cmd + "\n").encode())
time.sleep(1.0)
buf = b""
while True:
    try:
        chunk = fd.recv(65536)
    except socket.timeout:
        break
    if not chunk:
        break
    buf += chunk
print(buf.decode(errors="replace"))
