#!/usr/bin/env python3
"""向 QEMU guest 发 SysRq-T（dump 全部进程栈到串口），用于定位 install 卡点。

用法：python3 qmp-sysrq.py <qmp-socket> [key-arg]
  key-arg 默认 alt-sysrq-t；也可传 alt-sysrq-w（阻塞任务）
"""
import json
import socket
import sys
import time

path = sys.argv[1]
key = sys.argv[2] if len(sys.argv) > 2 else "alt-sysrq-t"

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(path)
f = s.makefile("rwb")


def recv():
    return json.loads(f.readline().decode())


recv()  # greeting
f.write(json.dumps({"execute": "qmp_capabilities"}).encode() + b"\n")
f.flush()
recv()

f.write(json.dumps({"execute": "query-status"}).encode() + b"\n")
f.flush()
print("status:", recv())

for cmd in (key,):
    f.write(json.dumps({
        "execute": "human-monitor-command",
        "arguments": {"command-line": f"sendkey {cmd}"},
    }).encode() + b"\n")
    f.flush()
    print(f"sendkey {cmd}:", recv())
    time.sleep(0.2)

s.close()
