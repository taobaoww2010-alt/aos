#!/usr/bin/env python3
"""独立于 Rust 二进制的 OpenCode 桥接协议一致性测试客户端（Python 3 stdlib）。

契约来源：
  compositor/crates/aos-agent-chat/src/engine.rs  —— HTTP 端点与请求体
  compositor/crates/aos-agent-chat/src/bridge.rs  —— apply() 分派、belongs() 过滤、part() 三条件

按 bridge.rs 口径从 SSE 事件流推导 AgentReply，在任何 Rust 二进制介入前
先独立坐实「后端协议正确」。
"""

import argparse
import json
import queue
import socket
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request

DEFAULT_URL = "http://127.0.0.1:4096"
DEFAULT_PROMPT = "用一句话回答：你是谁？"
OFFLINE_MARKERS = ("engine not running", "offline: no inference")


class Report:
    def __init__(self):
        self.ok = True

    def check(self, name, cond, detail=""):
        tag = "PASS" if cond else "FAIL"
        suffix = f" | {detail}" if detail else ""
        print(f"[{tag}] {name}{suffix}", flush=True)
        if not cond:
            self.ok = False
        return bool(cond)

    def finish(self):
        print("BRIDGE_CONTRACT_OK" if self.ok else "BRIDGE_CONTRACT_FAIL", flush=True)
        return 0 if self.ok else 1


def http_status(url, timeout):
    try:
        with urllib.request.urlopen(url, timeout=timeout) as resp:
            return resp.status
    except urllib.error.HTTPError as exc:
        return exc.code
    except Exception:
        return 0


def http_json(url, method="GET", body=None, timeout=10):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read().decode("utf-8", errors="replace")
    return json.loads(raw) if raw.strip() else None


def sse_reader(base_url, sink, stop, connect_timeout):
    """后台线程读取 GET /event 的 SSE 流；断线指数退避重连，与 engine.rs 一致。

    用 curl -N 长连接逐行读：urllib 的 HTTPResponse 一旦设短 socket timeout，
    超时后内部缓冲状态即损坏（"cannot read from timed out object"），无法继续
    读同一条 SSE 流；而推理期间可能有数十秒无事件。curl -N 与 engine.rs 的
    BufReader 语义一致，且模块 A 自测已验证。
    """
    url = base_url.rstrip("/") + "/event"
    attempt = 0
    while not stop.is_set():
        proc = None
        try:
            proc = subprocess.Popen(
                ["curl", "-N", "-sS", "--max-time", "0",
                 "-H", "Accept: text/event-stream", url],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                bufsize=1,
            )
            attempt = 0
            for line in proc.stdout:
                if stop.is_set():
                    break
                line = line.rstrip("\r\n")
                if not line.startswith("data: "):
                    continue
                payload = line[6:].strip()
                if not payload:
                    continue
                try:
                    event = json.loads(payload)
                except ValueError:
                    continue
                if isinstance(event, dict):
                    sink.put(event)
            if not stop.is_set():
                err = proc.stderr.read().strip() if proc.stderr else ""
                sink.put({"_stream_error": f"GET /event 结束 rc={proc.returncode}" + (f": {err}" if err else "")})
        except Exception as exc:
            if not stop.is_set():
                sink.put({"_stream_error": f"GET /event 断开: {exc}"})
        finally:
            if proc is not None:
                try:
                    proc.terminate()
                    proc.wait(timeout=2)
                except Exception:
                    try:
                        proc.kill()
                    except Exception:
                        pass
        if stop.is_set():
            return
        delay = min(1 << attempt, 5)
        attempt += 1
        stop.wait(delay)


def props_of(event):
    props = event.get("properties")
    return props if isinstance(props, dict) else {}


def main():
    parser = argparse.ArgumentParser(description="OpenCode 桥接协议一致性测试客户端")
    parser.add_argument("--url", default=DEFAULT_URL, help=f"桥接服务地址（默认 {DEFAULT_URL}）")
    parser.add_argument("--prompt", default=DEFAULT_PROMPT, help="真实 prompt")
    parser.add_argument("--timeout", type=float, default=60.0, help="整体超时秒数（默认 60）")
    parser.add_argument("--config", action="store_true", help="检查 GET /config 的模型身份")
    args = parser.parse_args()

    base = args.url.rstrip("/")
    report = Report()
    deadline = time.monotonic() + args.timeout
    stop = threading.Event()
    events = queue.Queue()

    def remaining():
        return max(0.0, deadline - time.monotonic())

    # 1. 健康检查
    health = http_status(base + "/global/health", timeout=min(3.0, args.timeout))
    if not report.check("GET /global/health 返回 200", health == 200, f"status={health}"):
        return report.finish()

    # 2. 创建会话
    try:
        session_info = http_json(base + "/session", method="POST", body={}, timeout=min(10.0, remaining()))
    except Exception as exc:
        report.check("POST /session 返回含 id 的 JSON", False, str(exc))
        return report.finish()
    session_id = session_info.get("id") if isinstance(session_info, dict) else None
    if not report.check(
        "POST /session 返回含 id 的 JSON",
        isinstance(session_id, str) and bool(session_id),
        f"id={session_id!r}",
    ):
        return report.finish()

    # 3. 建立 SSE 长连接，先收到 server.connected
    worker = threading.Thread(target=sse_reader, args=(base, events, stop, min(3.0, args.timeout)), daemon=True)
    worker.start()
    connected = False
    connect_deadline = time.monotonic() + min(10.0, remaining())
    while time.monotonic() < connect_deadline:
        try:
            ev = events.get(timeout=max(0.05, connect_deadline - time.monotonic()))
        except queue.Empty:
            break
        if "_stream_error" in ev:
            report.check("GET /event 建立长连接", False, ev["_stream_error"])
            stop.set()
            return report.finish()
        if ev.get("type") == "server.connected":
            connected = True
            break
    if not report.check("GET /event 先收到 server.connected", connected):
        stop.set()
        return report.finish()

    # 4. 发送真实 prompt（body 与 engine.rs::prompt 一致）
    body = {"parts": [{"type": "text", "text": args.prompt}]}
    try:
        http_json(
            base + f"/session/{session_id}/prompt_async",
            method="POST",
            body=body,
            timeout=min(15.0, remaining()),
        )
        report.check("POST /session/{id}/prompt_async 发送真实 prompt", True)
    except Exception as exc:
        report.check("POST /session/{id}/prompt_async 发送真实 prompt", False, str(exc))
        stop.set()
        return report.finish()

    # 4b. 会话端点回归：prompt_async 后 abort Event 绝不能混入 SESSIONS，
    #     否则 GET /session 与 GET /session/{id} 会 TypeError 500，真机恢复会话卡死
    try:
        sessions = http_json(base + "/session", timeout=min(5.0, remaining()))
        ok_list = isinstance(sessions, list) and any(
            isinstance(s, dict) and s.get("id") == session_id for s in sessions
        )
        report.check("prompt_async 后 GET /session 可 JSON 序列化且含当前会话", ok_list)
    except Exception as exc:
        report.check("prompt_async 后 GET /session 可 JSON 序列化且含当前会话", False, str(exc))
    try:
        one = http_json(base + f"/session/{session_id}", timeout=min(5.0, remaining()))
        report.check(
            "prompt_async 后 GET /session/{id} 可 JSON 序列化",
            isinstance(one, dict) and one.get("id") == session_id,
        )
    except Exception as exc:
        report.check("prompt_async 后 GET /session/{id} 可 JSON 序列化", False, str(exc))
    # 会话恢复兼容：真机 XDG_STATE_HOME 持久的旧 session id 在桥接重启后应按需补建
    try:
        revived_id = "ses_revived_regression"
        revived = http_json(base + f"/session/{revived_id}", timeout=min(5.0, remaining()))
        report.check(
            "GET /session/{unknown_id} 按需补建（桥接重启恢复兼容）",
            isinstance(revived, dict) and revived.get("id") == revived_id,
        )
    except Exception as exc:
        report.check("GET /session/{unknown_id} 按需补建（桥接重启恢复兼容）", False, str(exc))

    # 5. 按序验证 SSE 事件序列，并按 bridge.rs 口径推导 AgentReply
    checked_sessions = 0
    session_mismatches = []
    stream_errors = []
    assistant_messages = set()
    finalized_parts = set()
    replies = []
    milestone_order = []  # (序号, 描述) 记录首次出现顺序
    saw_busy = False
    saw_idle = False

    stage_keys = {"busy": 0, "assistant": 1, "reply": 2, "idle": 3}

    def mark(key, desc):
        if key not in [k for k, _ in milestone_order]:
            milestone_order.append((stage_keys[key], desc))

    while remaining() > 0 and not (replies and saw_idle):
        try:
            ev = events.get(timeout=min(0.5, remaining()))
        except queue.Empty:
            continue
        if "_stream_error" in ev:
            stream_errors.append(ev["_stream_error"])
            continue

        kind = ev.get("type", "")
        props = props_of(ev)
        sid = props.get("sessionID")
        if isinstance(sid, str) and sid:
            checked_sessions += 1
            if sid != session_id:
                session_mismatches.append((kind, sid))

        if kind == "session.status":
            status = props.get("status")
            if isinstance(status, dict) and status.get("type") == "busy":
                if not saw_busy:
                    saw_busy = True
                    mark("busy", "session.status busy")

        elif kind == "message.updated":
            info = props.get("info")
            if isinstance(info, dict) and info.get("role") == "assistant":
                msg_id = info.get("id")
                if isinstance(msg_id, str) and msg_id:
                    assistant_messages.add(msg_id)
                    mark("assistant", "message.updated role=assistant")

        elif kind == "message.part.updated":
            part = props.get("part")
            if not isinstance(part, dict):
                continue
            # bridge.rs::part 三条件：time.end 存在、messageID ∈ assistant_messages、text 非空且未 finalized
            part_id = part.get("id", "")
            time_info = part.get("time")
            has_end = isinstance(time_info, dict) and "end" in time_info
            msg_id = part.get("messageID")
            text = part.get("text")
            if (
                part.get("type") == "text"
                and has_end
                and isinstance(msg_id, str)
                and msg_id in assistant_messages
                and isinstance(text, str)
                and text.strip()
                and part_id not in finalized_parts
            ):
                finalized_parts.add(part_id)
                replies.append(text)
                mark("reply", "message.part.updated -> AgentReply")

        elif kind == "session.idle":
            if not saw_idle:
                saw_idle = True
                mark("idle", "session.idle")

        elif kind == "session.error":
            detail = props.get("error")
            stream_errors.append(f"session.error: {detail}")
            break

    report.check(
        "带 sessionID 的事件均属于当前 session（belongs 过滤）",
        checked_sessions > 0 and not session_mismatches,
        f"checked={checked_sessions}, mismatches={session_mismatches[:3]}",
    )
    report.check("session.status busy", saw_busy)
    report.check("message.updated 声明 role=assistant 的 message id", bool(assistant_messages),
                 f"ids={sorted(assistant_messages)}")
    report.check(
        "message.part.updated 满足 part() 三条件并推导出 AgentReply",
        bool(replies),
        f"parts={len(finalized_parts)}",
    )
    report.check("session.idle", saw_idle)
    expected = ["busy", "assistant", "reply", "idle"]
    observed = [desc for _, desc in milestone_order]
    report.check(
        "事件序列按 busy -> assistant -> AgentReply -> idle 顺序出现",
        [k for k, _ in milestone_order] == sorted(k for k, _ in milestone_order)
        and set(k for k, _ in milestone_order) == set(stage_keys.values()),
        f"expect={' -> '.join(expected)} | actual={' -> '.join(observed) or '(none)'}",
    )
    report.check("SSE 流无异常断开/引擎错误", not stream_errors, f"; ".join(stream_errors[:3]))

    # 6. 校验推导出的 AgentReply
    reply_text = replies[0] if replies else ""
    if report.check("推导出 AgentReply 文本", bool(reply_text), f"text={reply_text[:200]!r}"):
        lowered = reply_text.lower()
        has_offline = any(marker in lowered for marker in OFFLINE_MARKERS)
        report.check("AgentReply 非离线文案", not has_offline)
        report.check("AgentReply 非纯空白且长度 > 4", bool(reply_text.strip()) and len(reply_text.strip()) > 4,
                     f"len={len(reply_text.strip())}")
        print(f"AGENT_REPLY: {reply_text}", flush=True)

    # 7. 可选模型身份检查
    if args.config:
        try:
            cfg = http_json(base + "/config", timeout=min(5.0, remaining()))
            model = cfg.get("model") if isinstance(cfg, dict) else None
            report.check("GET /config 模型身份", isinstance(model, str) and bool(model), f"model={model!r}")
        except Exception as exc:
            report.check("GET /config 模型身份", False, str(exc))

    stop.set()
    return report.finish()


if __name__ == "__main__":
    sys.exit(main())
