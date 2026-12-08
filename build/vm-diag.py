#!/usr/bin/env python3
"""通过 QEMU 串口 socket 向 guest 批量发命令并收集输出（调试用）。

用法：python3 vm-diag.py <serial-sock> <out-log> <cmd-file> [prompt-timeout]
cmd-file 每行一条命令；脚本自动加 BEGIN/END 标记，等 END 出现再发下一条。
"""
import os
import socket
import sys
import time

ser_path, out_log, cmd_file = sys.argv[1], sys.argv[2], sys.argv[3]
step_timeout = float(sys.argv[4]) if len(sys.argv) > 4 else 90.0

cmds = [l.rstrip("\n") for l in open(cmd_file) if l.strip() and not l.startswith("#")]

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
for _ in range(60):
    try:
        s.connect(ser_path)
        break
    except OSError:
        time.sleep(1)
else:
    sys.exit("串口 socket 连接失败")

s.settimeout(0.5)
buf = b""
log = open(out_log, "wb", buffering=0)

# 先等 shell 就绪（init=/bin/sh 会直接给 "# "）
deadline = time.time() + step_timeout
while time.time() < deadline:
    try:
        chunk = s.recv(65536)
    except socket.timeout:
        continue
    if not chunk:
        break
    log.write(chunk)
    buf += chunk
    if b"# " in buf[-4096:]:
        break


def pump_until(marker: bytes, timeout: float) -> bool:
    global buf
    end = time.time() + timeout
    while time.time() < end:
        if marker in buf:
            return True
        try:
            chunk = s.recv(65536)
        except socket.timeout:
            continue
        if not chunk:
            return False
        log.write(chunk)
        buf += chunk
    return marker in buf


for i, cmd in enumerate(cmds):
    begin = f"__B{i}__".encode()
    end = f"__E{i}__$?".encode()
    s.sendall(f"echo {begin.decode()}; {cmd}; echo {end.decode()}\n".encode())
    ok = pump_until(f"__E{i}__".encode(), step_timeout)
    print(f"[{i}] {'ok' if ok else 'TIMEOUT'}  {cmd[:90]}")
    buf = buf[-8192:]
    if not ok:
        print(f"[{i}] 超时未返回，终止后续命令")
        break

s.close()
log.close()
print(f"输出已写入 {out_log}")
