#!/usr/bin/env python3
"""AOS OpenCode 协议桥接服务（Python 3 stdlib，零第三方依赖）。

把 OpenAI 兼容后端（默认本机 ollama）包装成 aos-agent-chat 期望的
OpenCode HTTP/SSE 协议。事件序列与字段严格对齐 engine.rs / bridge.rs：
  - 所有会话级事件必须带 properties.sessionID（bridge.rs::belongs 过滤）
  - message.part.updated 的 part 必须同时满足 time.end 存在、
    messageID 属于已声明的 assistant message、text 非空（bridge.rs::part）
"""

import json
import os
import queue
import re
import socket
import sys
import threading
import time
import urllib.error
import urllib.request
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HOST = os.environ.get("AOS_BRIDGE_HOST", "0.0.0.0")
PORT = int(os.environ.get("AOS_BRIDGE_PORT", "4096"))
OPENAI_BASE_URL = os.environ.get(
    "OPENAI_BASE_URL", "http://127.0.0.1:11434/v1"
).rstrip("/")
MODEL = os.environ.get("MODEL", "deepseek-coder:6.7b")
PROVIDER_ID = os.environ.get("PROVIDER_ID", "ollama")
OPENAI_API_KEY = os.environ.get("OPENAI_API_KEY", "")
MAX_TOKENS = int(os.environ.get("MAX_TOKENS", "512"))
OPENAI_TIMEOUT = float(os.environ.get("OPENAI_TIMEOUT", "300"))
SSE_HEARTBEAT = float(os.environ.get("SSE_HEARTBEAT", "15"))
SESSION_FILE = os.environ.get(
    "AOS_BRIDGE_SESSION_FILE", "/tmp/aos-opencode-bridge-sessions.json"
)

STATE_LOCK = threading.Lock()
SESSIONS = {}
# abort Event 不可 JSON 序列化，单独存放，不能混进 SESSIONS
# （否则 GET /session 与 GET /session/{id} 会 TypeError，真机 agent-chat 恢复会话失败）
ABORT_EVENTS = {}
SUBSCRIBERS = set()
AUTH_KEYS = {}


def load_sessions():
    """启动时恢复会话表：真机 agent-chat 会持久保存 session id，桥接重启不能丢。"""
    try:
        with open(SESSION_FILE, "r", encoding="utf-8") as f:
            data = json.load(f)
        if isinstance(data, dict):
            SESSIONS.update(data)
            print("[bridge] loaded %d sessions from %s" % (len(SESSIONS), SESSION_FILE), flush=True)
    except (OSError, ValueError):
        pass


def save_sessions_locked():
    """原子落盘会话表（调用方须持 STATE_LOCK）。"""
    try:
        tmp = SESSION_FILE + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(SESSIONS, f, ensure_ascii=False)
        os.replace(tmp, SESSION_FILE)
    except OSError as exc:
        print("[bridge] save sessions failed: %s" % exc, file=sys.stderr, flush=True)


def now_ms():
    return int(time.time() * 1000)


def new_id(prefix):
    return "%s_%s" % (prefix, uuid.uuid4().hex[:16])


def broadcast(event):
    """把一条 SSE 事件推送给所有已连接的 /event 客户端。"""
    payload = "data: " + json.dumps(event, ensure_ascii=False) + "\n\n"
    with STATE_LOCK:
        clients = list(SUBSCRIBERS)
    for q in clients:
        try:
            q.put_nowait(payload)
        except queue.Full:
            # 慢客户端：丢弃最旧事件，避免拖垮推理线程
            try:
                q.get_nowait()
                q.put_nowait(payload)
            except queue.Empty:
                pass


def emit(kind, session_id=None, **props):
    properties = dict(props)
    if session_id is not None:
        properties["sessionID"] = session_id
    broadcast({"type": kind, "properties": properties})


def call_backend(prompt):
    """调用 OpenAI 兼容 /chat/completions，返回 (text, usage_dict)。"""
    url = OPENAI_BASE_URL + "/chat/completions"
    body = {
        "model": MODEL,
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": MAX_TOKENS,
    }
    headers = {"Content-Type": "application/json"}
    if OPENAI_API_KEY:
        headers["Authorization"] = "Bearer " + OPENAI_API_KEY
    req = urllib.request.Request(
        url,
        data=json.dumps(body, ensure_ascii=False).encode("utf-8"),
        headers=headers,
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=OPENAI_TIMEOUT) as resp:
        data = json.loads(resp.read().decode("utf-8", errors="replace"))
    choices = data.get("choices") or []
    if not choices:
        raise RuntimeError("后端未返回 choices")
    message = choices[0].get("message") or {}
    text = message.get("content") or ""
    if isinstance(text, list):
        text = "".join(
            item.get("text", "") if isinstance(item, dict) else str(item)
            for item in text
        )
    usage = data.get("usage") or {}
    return str(text), {
        "input": int(usage.get("prompt_tokens", 0) or 0),
        "output": int(usage.get("completion_tokens", 0) or 0),
    }


def inference_worker(session_id, prompt, provider_id, model_id, abort_event):
    """按 OpenCode 事件顺序执行推理并广播。"""
    t_start = now_ms()
    msg_id = new_id("msg")
    part_id = new_id("prt")
    emit("session.status", session_id, status={"type": "busy"})
    emit(
        "message.updated",
        session_id,
        info={"id": msg_id, "role": "assistant", "sessionID": session_id},
    )
    emit(
        "session.updated",
        session_id,
        info={
            "id": session_id,
            "model": {"providerID": provider_id, "id": model_id},
            "tokens": {"input": 0, "output": 0},
            "cost": 0.0,
        },
    )
    try:
        text, usage = call_backend(prompt)
        if abort_event.is_set():
            emit("session.idle", session_id)
            return
        text = text.strip()
        if not text:
            raise RuntimeError("后端返回空回复")
        t_end = max(now_ms(), t_start + 1)
        # bridge.rs::part 的三条硬条件：time.end + assistant messageID + 非空 text
        emit(
            "message.part.updated",
            session_id,
            part={
                "id": part_id,
                "type": "text",
                "messageID": msg_id,
                "text": text,
                "time": {"start": t_start, "end": t_end},
            },
        )
        emit(
            "session.updated",
            session_id,
            info={
                "id": session_id,
                "model": {"providerID": provider_id, "id": model_id},
                "tokens": usage,
                "cost": 0.0,
            },
        )
        emit("session.idle", session_id)
        emit("session.status", session_id, status={"type": "idle"})
    except Exception as exc:  # noqa: BLE001 - 后端不可达/超时都要给真机可读错误
        if abort_event.is_set():
            emit("session.idle", session_id)
            return
        detail = "%s: %s" % (type(exc).__name__, exc)
        print("[bridge] inference error: %s" % detail, file=sys.stderr, flush=True)
        emit(
            "session.error",
            session_id,
            error={"name": "BackendError", "message": detail[:300]},
        )


class BridgeHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        print("[bridge] %s - %s" % (self.address_string(), fmt % args), flush=True)

    def _json(self, code, obj):
        raw = json.dumps(obj, ensure_ascii=False, default=str).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(raw)
        self.wfile.flush()

    def _read_json(self):
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length <= 0:
            return {}
        raw = self.rfile.read(length)
        try:
            parsed = json.loads(raw.decode("utf-8", errors="replace"))
            return parsed if isinstance(parsed, dict) else {}
        except ValueError:
            return {}

    def _sse_stream(self):
        try:
            self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        except OSError:
            pass
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "keep-alive")
        self.send_header("X-Accel-Buffering", "no")
        self.end_headers()
        q = queue.Queue(maxsize=1024)
        with STATE_LOCK:
            SUBSCRIBERS.add(q)
        try:
            # 连接建立时先给本客户端推 server.connected（无 sessionID）
            self.wfile.write(
                ("data: " + json.dumps({"type": "server.connected", "properties": {}}) + "\n\n").encode("utf-8")
            )
            self.wfile.flush()
            while True:
                try:
                    chunk = q.get(timeout=SSE_HEARTBEAT)
                except queue.Empty:
                    self.wfile.write(b": ping\n\n")
                    self.wfile.flush()
                    continue
                self.wfile.write(chunk.encode("utf-8"))
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass
        finally:
            with STATE_LOCK:
                SUBSCRIBERS.discard(q)

    def do_GET(self):
        path = self.path.split("?", 1)[0].rstrip("/") or "/"
        if path == "/event":
            return self._sse_stream()
        if path == "/global/health":
            return self._json(200, {"healthy": True, "version": "aos-opencode-bridge"})
        if path == "/config":
            return self._json(200, {"model": PROVIDER_ID + "/" + MODEL})
        if path == "/config/providers":
            return self._json(
                200,
                {
                    "providers": {
                        PROVIDER_ID: {
                            "id": PROVIDER_ID,
                            "name": PROVIDER_ID,
                            "env": [PROVIDER_ID.upper() + "_API_KEY"],
                            "models": [{"id": MODEL, "name": MODEL}],
                        }
                    },
                    "default": {"model": {"providerID": PROVIDER_ID, "modelID": MODEL}},
                },
            )
        if path == "/session":
            with STATE_LOCK:
                items = [dict(info) for info in SESSIONS.values()]
            return self._json(200, items)
        if path.startswith("/session/"):
            sid = path[len("/session/"):]
            with STATE_LOCK:
                info = SESSIONS.get(sid)
                if info is None:
                    # 真机 agent-chat 会把 session id 持久在 XDG_STATE_HOME，
                    # 桥接重启后若查不到该 id，按需补建，避免 404 导致恢复会话卡死
                    if re.fullmatch(r"[A-Za-z0-9_-]{4,64}", sid):
                        info = {
                            "id": sid,
                            "created": now_ms(),
                            "model": {"providerID": PROVIDER_ID, "id": MODEL},
                            "status": "idle",
                        }
                        SESSIONS[sid] = info
                        save_sessions_locked()
                    else:
                        return self._json(404, {"error": "session not found"})
            return self._json(200, dict(info))
        return self._json(404, {"error": "not found"})

    def do_POST(self):
        path = self.path.split("?", 1)[0].rstrip("/") or "/"
        body = self._read_json()
        if path == "/session":
            sid = new_id("ses")
            with STATE_LOCK:
                SESSIONS[sid] = {
                    "id": sid,
                    "created": now_ms(),
                    "model": {"providerID": PROVIDER_ID, "id": MODEL},
                    "status": "idle",
                }
                save_sessions_locked()
            return self._json(200, {"id": sid})
        if path.startswith("/session/") and path.endswith("/prompt_async"):
            sid = path[len("/session/"):-len("/prompt_async")]
            with STATE_LOCK:
                info = SESSIONS.get(sid)
                if info is None:
                    return self._json(404, {"error": "session not found"})
                abort_event = threading.Event()
                ABORT_EVENTS[sid] = abort_event
                info["status"] = "busy"
                save_sessions_locked()
            parts = body.get("parts") or []
            text = "\n".join(
                p.get("text", "")
                for p in parts
                if isinstance(p, dict) and p.get("type") == "text"
            )
            model = body.get("model") or {}
            provider_id = model.get("providerID") or PROVIDER_ID
            model_id = model.get("modelID") or MODEL
            worker = threading.Thread(
                target=inference_worker,
                args=(sid, text, provider_id, model_id, abort_event),
                daemon=True,
            )
            worker.start()
            return self._json(202, {"sessionID": sid, "status": "busy"})
        if path.startswith("/session/") and path.endswith("/abort"):
            sid = path[len("/session/"):-len("/abort")]
            with STATE_LOCK:
                info = SESSIONS.get(sid)
                if info is None:
                    return self._json(404, {"error": "session not found"})
                abort_event = ABORT_EVENTS.get(sid)
                info["status"] = "idle"
                save_sessions_locked()
            if abort_event is not None:
                abort_event.set()
                ABORT_EVENTS.pop(sid, None)
            emit("session.idle", sid)
            return self._json(200, {"sessionID": sid, "status": "idle"})
        if path.startswith("/permission/") and path.endswith("/reply"):
            return self._json(200, {"ok": True})
        return self._json(404, {"error": "not found"})

    def do_PUT(self):
        path = self.path.split("?", 1)[0].rstrip("/") or "/"
        if path.startswith("/auth/"):
            provider = path[len("/auth/"):]
            body = self._read_json()
            with STATE_LOCK:
                AUTH_KEYS[provider] = body.get("key", "")
            return self._json(200, {"ok": True})
        return self._json(404, {"error": "not found"})


def main():
    load_sessions()
    server = ThreadingHTTPServer((HOST, PORT), BridgeHandler)
    server.daemon_threads = True
    server.allow_reuse_address = True
    print(
        "[bridge] listening on http://%s:%d -> %s (model=%s)"
        % (HOST, PORT, OPENAI_BASE_URL, MODEL),
        flush=True,
    )
    try:
        server.serve_forever(poll_interval=0.5)
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
