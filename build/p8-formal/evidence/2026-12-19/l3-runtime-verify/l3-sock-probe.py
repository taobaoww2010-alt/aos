#!/usr/bin/env python3
"""L3 runtime 验证用原始 UNIX-socket 探针（无第三方依赖）。

最小化复现：「订阅 → 发 AgentPrompt → 等 Agent 事件」。用于 A/B 回归：
  - 修复前 aos-comp（poll_headless 不转发 AgentPrompt）：0 事件（缺陷 D-L3-A）
  - 修复后 aos-comp（88a999a）：收到 AgentReply / AgentStatus / CopilotState

用法：l3-sock-probe.py <ipc.sock> "<提示词>" [等待秒数=6]
输出：每行 `EVENT <json截断600字符>`，只打印 Agent* 事件。
"""
import json
import socket
import sys
import time

if len(sys.argv) < 3:
    sys.exit("usage: l3-sock-probe.py <ipc.sock> '<prompt>' [wait_seconds]")

sock_path = sys.argv[1]
prompt = sys.argv[2]
wait = float(sys.argv[3]) if len(sys.argv) > 3 else 6.0

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(sock_path)
s.settimeout(0.3)


def send(obj):
    s.sendall((json.dumps(obj, ensure_ascii=False) + "\n").encode())


send({"type": "Subscribe", "name": "l3-sock-probe"})
time.sleep(0.3)

buf = b""
try:
    while True:
        buf += s.recv(65536)
except Exception:
    pass

send({"type": "AgentPrompt", "text": prompt})

end = time.time() + wait
while time.time() < end:
    try:
        d = s.recv(65536)
        if not d:
            break
        buf += d
        while b"\n" in buf:
            line, buf = buf.split(b"\n", 1)
            try:
                ev = json.loads(line)
                t = ev.get("type")
                if t in ("AgentReply", "AgentStatus", "CopilotState", "AgentStep"):
                    print("EVENT", json.dumps(ev, ensure_ascii=False)[:600])
            except Exception:
                pass
    except socket.timeout:
        pass

s.close()
