#!/usr/bin/env python3
"""A2 · 双模型后端真实响应差异门的 OpenCode-compatible HTTP mock。

实现 aos-agent-chat engine.rs 需要的最小 HTTP+SSE 协议：
  GET  /global/health            -> 200（health() 判活）
  GET  /session                  -> []（session_count()）
  POST /session                  -> {"id":"sess-<tag>"}（create_session()）
  GET  /session/<id>             -> 200（session_exists()）
  GET  /config                   -> {"model":"<provider>/<model>"}（config_model()）
  POST /session/<id>/prompt_async -> 200，并排入一条 SSE 回复
  POST /session/<id>/abort       -> 200
  POST /permission/<id>/reply    -> 200
  GET  /event                    -> SSE 长连接，广播排队事件

每个后端实例由 --tag 决定回复 marker（BACKEND-A / BACKEND-B），由 --model 决定
上报的 provider/model 身份。两个实例行为不同 = 两个"模型后端"行为不同。

关键：回复文本来自本后端自己的 marker，而不是 agent-chat 的 offline_reply，
所以能实证"响应内容真的来自不同后端"。

仅用于 host 级 harness（构建机），不进严格链镜像。
"""
import argparse
import json
import queue
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse

EVENTS = queue.Queue()
STATE = {"tag": "A", "model": "a-local/Model-A", "session": "sess-default"}
LOCK = threading.Lock()


def sse_event(kind, props):
    return json.dumps({"type": kind, "properties": props}, ensure_ascii=False)


def enqueue_reply(session_id, prompt_text):
    """构造一条完整的 assistant 回复事件序列。"""
    tag = STATE["tag"]
    msg_id = f"msg-{tag}-{int(time.time()*1000)}"
    part_id = f"part-{tag}-{int(time.time()*1000)}"
    # 回复文本携带本后端 marker（证明来源），并回显 prompt 片段（证明是本次请求）。
    reply = (
        f"[{tag}-BACKEND-RESPONSE] 来自模型后端 {tag}，"
        f"我读到的提示词片段：{prompt_text[:40]}"
    )
    sid = {"sessionID": session_id}
    # 1) assistant 消息登记（bridge 需识别 messageID 属于 assistant 才放行 text part）
    props_msg = dict(sid)
    props_msg["info"] = {
        "id": msg_id,
        "role": "assistant",
        "model": {"providerID": STATE["model"].split("/")[0], "id": STATE["model"].split("/")[1]},
    }
    EVENTS.put(sse_event("message.updated", props_msg))
    # 2) text part 完成（time.end 存在 = finished）
    props_part = dict(sid)
    props_part["part"] = {
        "id": part_id,
        "type": "text",
        "messageID": msg_id,
        "text": reply,
        "time": {"start": int(time.time() * 1000), "end": int(time.time() * 1000)},
    }
    EVENTS.put(sse_event("message.part.updated", props_part))
    # 3) session idle（桥回到 idle）
    EVENTS.put(sse_event("session.idle", sid))


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass  # 静默，避免污染 harness 输出

    def _json(self, code, body):
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _read_body(self):
        try:
            n = int(self.headers.get("Content-Length", "0"))
            if n <= 0:
                return {}
            return json.loads(self.rfile.read(n).decode("utf-8"))
        except Exception:
            return {}

    def do_GET(self):
        p = urlparse(self.path).path
        if p == "/global/health":
            self._json(200, {"healthy": True})
        elif p == "/session":
            self._json(200, [])
        elif p.startswith("/session/"):
            self._json(200, {"id": p.split("/")[2]})
        elif p == "/config":
            self._json(200, {"model": STATE["model"]})
        elif p == "/config/providers":
            self._json(200, {"providers": {}})
        elif p == "/event":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.end_headers()
            # 持续推送：先发 server.connected，再循环队列事件
            try:
                self.wfile.write(f"data: {sse_event('server.connected', {})}\n\n".encode())
                self.wfile.flush()
                while True:
                    try:
                        ev = EVENTS.get(timeout=1)
                    except queue.Empty:
                        continue
                    self.wfile.write(f"data: {ev}\n\n".encode("utf-8"))
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                pass
        else:
            self._json(404, {"error": "not found"})

    def do_POST(self):
        p = urlparse(self.path).path
        body = self._read_body()
        if p == "/session":
            sid = f"sess-{STATE['tag']}-{int(time.time()*1000)}"
            with LOCK:
                STATE["session"] = sid
            self._json(200, {"id": sid})
        elif p.startswith("/session/") and p.endswith("/prompt_async"):
            sid = p.split("/")[2]
            # 从 parts[0].text 取提示词
            txt = ""
            try:
                txt = body["parts"][0].get("text", "")
            except Exception:
                pass
            enqueue_reply(sid, txt)
            self._json(200, {"ok": True})
        elif p.endswith("/abort") or "/permission/" in p:
            self._json(200, {"ok": True})
        else:
            self._json(404, {"error": "not found"})

    def do_PUT(self):
        self._read_body()
        self._json(200, {"ok": True})


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, required=True)
    ap.add_argument("--tag", required=True)
    ap.add_argument("--model", required=True)
    args = ap.parse_args()
    STATE["tag"] = args.tag
    STATE["model"] = args.model
    srv = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    srv.daemon_threads = True
    print(f"MOCK_BACKEND_READY tag={args.tag} model={args.model} port={args.port}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
