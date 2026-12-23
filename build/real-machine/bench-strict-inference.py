#!/usr/bin/env python3
"""严格链推理（aos-strict-inference）延迟/吞吐基准（Python 3 stdlib + curl，需从可访问
127.0.0.1:4096 的机器运行——本机经 SSH 隧道 `-L 14096:127.0.0.1:4096` 指向真机）。

度量口径（对齐 PRD P2-02 / 架构 Q3 预算：单轮响应 ≤30s，目标 ≤15s、首字 ≤5s）：
  - 每次新建 session，POST /session/{id}/prompt_async 开始计时，读 GET /event SSE；
  - accept_ms：POST 返回耗时；
  - busy_ms：收到 session.status busy 时间（服务端入队/开算）；
  - reply_ms：收到 finalized message.part.updated（AgentReply）时间；
  - idle_ms：收到 session.idle 时间（单轮完成总时延）；
  - tokens：session.updated 的 tokens.input/output（引擎计数）；
  - 文本核对：算术题期望值（若提供）是否出现在回复中。

用法：
  python3 build/real-machine/bench-strict-inference.py --url http://127.0.0.1:14096 --runs 1
"""
import argparse
import json
import queue
import subprocess
import sys
import threading
import time
import urllib.request


class Report:
    def __init__(self):
        self.rows = []

    def add(self, row):
        self.rows.append(row)

    def summary(self):
        n = len(self.rows)
        if not n:
            return None
        def med(xs):
            xs = sorted(xs)
            return xs[len(xs)//2]
        return {
            "runs": n,
            "idle_ms_median": med([r["idle_ms"] for r in self.rows]),
            "reply_ms_median": med([r["reply_ms"] for r in self.rows]),
            "idle_ms_max": max(r["idle_ms"] for r in self.rows),
            "chars_per_s_median": med([r["chars_per_s"] for r in self.rows]),
            "correct": sum(1 for r in self.rows if r.get("correct") is not False),
        }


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


def sse_reader(base_url, sink, stop):
    """后台读 GET /event（curl -N），把 (monotonic_time, event_dict) 放入 sink。"""
    url = base_url.rstrip("/") + "/event"
    proc = None
    try:
        proc = subprocess.Popen(
            ["curl", "-N", "-sS", "--max-time", "0",
             "-H", "Accept: text/event-stream", url],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1,
        )
        for line in proc.stdout:
            if stop.is_set():
                break
            now = time.monotonic()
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
                sink.put((now, event))
    finally:
        if proc is not None:
            try:
                proc.terminate(); proc.wait(timeout=2)
            except Exception:
                try: proc.kill()
                except Exception: pass


def props_of(ev):
    p = ev.get("properties")
    return p if isinstance(p, dict) else {}


def wait_connected(events, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            _, ev = events.get(timeout=max(0.05, deadline - time.monotonic()))
        except queue.Empty:
            break
        if ev.get("type") == "server.connected":
            return True
    return False


def run_one(base, prompt, expected, timeout, events):
    session = http_json(base + "/session", method="POST", body={}, timeout=10)
    sid = session.get("id")
    if not isinstance(sid, str) or not sid:
        raise RuntimeError(f"POST /session 无 id: {session!r}")

    # 清空旧事件队列（全局 SSE 流包含其它会话事件）
    while True:
        try:
            events.get_nowait()
        except queue.Empty:
            break

    t_submit = time.monotonic()
    http_json(base + f"/session/{sid}/prompt_async", method="POST",
              body={"parts": [{"type": "text", "text": prompt}]}, timeout=15)
    t_accept = time.monotonic()

    t_busy = t_reply = t_idle = None
    reply_text = ""
    tokens_in = tokens_out = None
    err = None
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            now, ev = events.get(timeout=max(0.05, deadline - time.monotonic()))
        except queue.Empty:
            break
        props = props_of(ev)
        if props.get("sessionID") != sid:
            continue
        kind = ev.get("type", "")
        if kind == "session.status":
            st = props.get("status")
            if isinstance(st, dict) and st.get("type") == "busy":
                t_busy = t_busy or now
        elif kind == "session.updated":
            info = props.get("info")
            toks = info.get("tokens") if isinstance(info, dict) else None
            if isinstance(toks, dict):
                tokens_in = toks.get("input", tokens_in)
                tokens_out = toks.get("output", tokens_out)
        elif kind == "message.part.updated":
            part = props.get("part")
            if isinstance(part, dict) and part.get("type") == "text":
                text = part.get("text")
                tinfo = part.get("time")
                if isinstance(text, str) and text.strip():
                    reply_text = text
                    if isinstance(tinfo, dict) and "end" in tinfo and t_reply is None:
                        t_reply = now
        elif kind == "session.idle":
            t_idle = now
            break
        elif kind == "session.error":
            err = str(props.get("error"))
            break

    def ms(delta):
        return int(round(delta * 1000)) if delta is not None else None

    reply_ms = ms((t_reply or t_idle or time.monotonic()) - t_submit)
    idle_ms = ms((t_idle or time.monotonic()) - t_submit)
    if err or not reply_text:
        t_idle = t_idle or time.monotonic()
        raise RuntimeError(f"生成失败 err={err!r} reply_len={len(reply_text)} idle_reached={t_idle is not None}")
    chars = len(reply_text.strip())
    row = {
        "session": sid,
        "prompt_chars": len(prompt),
        "accept_ms": ms(t_accept - t_submit),
        "busy_ms": ms(t_busy - t_submit) if t_busy else None,
        "reply_ms": reply_ms,
        "idle_ms": idle_ms,
        "reply_chars": chars,
        "chars_per_s": round(chars / max(0.001, (t_reply or t_idle) - t_submit), 2),
        "tokens_in": tokens_in,
        "tokens_out": tokens_out,
        "reply": reply_text,
    }
    if expected is not None:
        row["expected"] = expected
        row["correct"] = expected in reply_text
    return row


def main():
    ap = argparse.ArgumentParser(description="aos-strict-inference 延迟/吞吐基准")
    ap.add_argument("--url", default="http://127.0.0.1:14096")
    ap.add_argument("--runs", type=int, default=1)
    ap.add_argument("--timeout", type=float, default=120.0)
    ap.add_argument("--json", default="")
    args = ap.parse_args()

    base = args.url.rstrip("/")
    suite = [
        ("74 + 30 = ?", "104"),
        ("55 + 72 = ?", "127"),
        ("Write a Python function add(a, b) that returns the sum. Output only code.", None),
    ]
    events = queue.Queue()
    stop = threading.Event()
    worker = threading.Thread(target=sse_reader, args=(base, events, stop), daemon=True)
    worker.start()
    if not wait_connected(events, 10):
        print("BENCH_FAIL: GET /event 未收到 server.connected", file=sys.stderr)
        stop.set(); return 2
    health = http_json(base + "/global/health", timeout=5)
    cfg = http_json(base + "/config", timeout=5)
    print(f"# bench url={base} health={json.dumps(health, ensure_ascii=False)} config={json.dumps(cfg, ensure_ascii=False)}", flush=True)

    report = Report()
    for r in range(args.runs):
        for prompt, expected in suite:
            row = run_one(base, prompt, expected, args.timeout, events)
            row["run"] = r + 1
            row["prompt"] = prompt
            report.add(row)
            print(f"[run {r+1}] idle={row['idle_ms']}ms reply={row['reply_ms']}ms busy={row['busy_ms']}ms "
                  f"accept={row['accept_ms']}ms chars={row['reply_chars']} cps={row['chars_per_s']} "
                  f"tok={row['tokens_in']}/{row['tokens_out']} correct={row.get('correct')} reply={row['reply'][:80]!r}",
                  flush=True)
    stop.set()
    summary = report.summary()
    out = {"model": (cfg or {}).get("model"), "health": health, "summary": summary, "runs": report.rows}
    if args.json:
        with open(args.json, "w", encoding="utf-8") as f:
            json.dump(out, f, ensure_ascii=False, indent=2)
            f.write("\n")
    print("BENCH_SUMMARY: " + json.dumps(summary, ensure_ascii=False), flush=True)
    ok = summary and summary["correct"] == summary["runs"]
    print("BENCH_OK" if ok else "BENCH_CORRECTNESS_FAIL", flush=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
