#!/usr/bin/env python3
"""AOS P7 protocol conformance runner.

Reads the shared vector file (tests/vectors/proto_v1.txt) and drives any
ABI-1 daemon that accepts `--socket PATH --state-dir DIR`.  The exact same
file and runner execute against the host mock port and against the x86_64
strict-chain linux port; each prints `CONFORMANCE_PASS vectors=N`.

A non-zero exit on any mismatch is deliberate: "no parseable output" is
never counted as a pass.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import signal
import socket
import subprocess
import sys
import time

PROMPT_TIMEOUT = 5.0


class ConformanceError(RuntimeError):
    """Raised on the first failed vector step."""


class Daemon:
    """Own one daemon subprocess and its lifecycle."""

    def __init__(self, command: list[str], socket_path: str, state_dir: str,
                 env_extra: dict[str, str] | None = None) -> None:
        self.command = command
        self.socket_path = socket_path
        self.state_dir = state_dir
        self.env_extra = env_extra or {}
        self.proc: subprocess.Popen[bytes] | None = None
        self.start()

    def start(self) -> None:
        """Launch and wait for the listen socket to appear."""
        Path(self.socket_path).unlink(missing_ok=True)
        import os
        env = os.environ.copy()
        env.update(self.env_extra)
        self.proc = subprocess.Popen(
            [*self.command, "--socket", self.socket_path,
             "--state-dir", self.state_dir],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env,
        )
        deadline = time.monotonic() + PROMPT_TIMEOUT
        while not Path(self.socket_path).exists():
            if self.proc.poll() is not None:
                stderr = self.proc.stderr.read().decode("utf-8", "replace") if self.proc.stderr else ""
                raise ConformanceError(f"daemon exited before listen: {stderr[-500:]}")
            if time.monotonic() >= deadline:
                self.stop()
                raise ConformanceError("daemon did not create socket in time")
            time.sleep(0.02)

    def stop(self) -> None:
        """Terminate the daemon and reap it."""
        if self.proc is None:
            return
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(timeout=5.0)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5.0)
        self.proc = None


class Runner:
    """Interpret vector steps against a daemon and its client sockets."""

    def __init__(self, daemon: Daemon, state_dir: str) -> None:
        self.daemon = daemon
        self.state_dir = Path(state_dir)
        self.conns: dict[str, socket.socket] = {}
        self.vectors = 0

    def connect(self, name: str) -> None:
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.settimeout(PROMPT_TIMEOUT)
        sock.connect(self.daemon.socket_path)
        self.conns[name] = sock

    def send(self, name: str, line: str) -> None:
        self.conns[name].sendall((line + "\n").encode("utf-8"))

    def expect(self, name: str, expected: str) -> None:
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = self.conns[name].recv(4096)
            if not chunk:
                raise ConformanceError(
                    f"{name}: connection closed; expected {expected!r}")
            buf += chunk
            if len(buf) > 65536:
                raise ConformanceError(f"{name}: line too long")
        got = buf.decode("utf-8").rstrip("\n")
        if got != expected:
            raise ConformanceError(f"{name}: expected {expected!r}, got {got!r}")
        self.vectors += 1

    def expect_one_of(self, name: str, expected: list[str]) -> None:
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = self.conns[name].recv(4096)
            if not chunk:
                raise ConformanceError(f"{name}: connection closed; expected one of {expected}")
            buf += chunk
            if len(buf) > 65536:
                raise ConformanceError(f"{name}: line too long")
        got = buf.decode("utf-8").rstrip("\n")
        if got not in expected:
            raise ConformanceError(f"{name}: expected one of {expected}, got {got!r}")
        self.vectors += 1

    def close(self, name: str) -> None:
        self.conns[name].close()
        del self.conns[name]

    def state_contains(self, name: str, text: str) -> None:
        path = self.state_dir / name
        content = path.read_text(encoding="utf-8")
        if text not in content:
            raise ConformanceError(f"{name}: {text!r} not in {content!r}")
        self.vectors += 1

    def ledger_require(self, step: dict[str, object]) -> None:
        path = self.state_dir / "will.jsonl"
        lines = [line for line in path.read_text(encoding="utf-8").splitlines()
                 if line.strip()]
        expected_count = int(step.get("count", -1))
        if expected_count >= 0 and len(lines) != expected_count:
            raise ConformanceError(f"ledger rows: expected {expected_count}, got {len(lines)}")
        for idx, line in enumerate(lines, start=1):
            entry = json.loads(line)
            for field in step.get("fields", []):
                if field not in entry:
                    raise ConformanceError(f"ledger row {idx} missing field {field}")
            if "schema_version" in step and entry.get("schema_version") != step["schema_version"]:
                raise ConformanceError(
                    f"ledger row {idx} schema_version={entry.get('schema_version')}")
            if step.get("clock_rule"):
                kind = entry.get("ts_kind")
                ts = entry.get("ts")
                if kind not in ("abs", "rel"):
                    raise ConformanceError(f"ledger row {idx} ts_kind={kind!r}")
                if kind == "rel" and ts != 0:
                    raise ConformanceError(f"ledger row {idx} ts_kind=rel but ts={ts}")
                if kind == "abs" and not isinstance(ts, int):
                    raise ConformanceError(f"ledger row {idx} ts_kind=abs but ts={ts!r}")
                if kind == "abs" and ts <= 0:
                    raise ConformanceError(f"ledger row {idx} ts_kind=abs but ts={ts}")
        self.vectors += 1

    def restart(self) -> None:
        """Kill daemon and all clients, then relaunch against the same dir."""
        for sock in list(self.conns.values()):
            sock.close()
        self.conns.clear()
        self.daemon.stop()
        self.daemon.start()

    def run(self, steps: list[dict[str, object]]) -> int:
        """Execute every step in order; return the number of assertions."""
        for step in steps:
            kind = step.get("kind")
            if kind == "connect":
                self.connect(str(step["conn"]))
            elif kind == "send":
                self.send(str(step["conn"]), str(step["line"]))
            elif kind == "expect":
                self.expect(str(step["conn"]), str(step["line"]))
            elif kind == "expect_one_of":
                self.expect_one_of(str(step["conn"]), [str(x) for x in step["lines"]])
            elif kind == "close":
                self.close(str(step["conn"]))
            elif kind == "state_contains":
                self.state_contains(str(step["path"]), str(step["text"]))
            elif kind == "ledger_require":
                self.ledger_require(step)
            elif kind == "restart":
                self.restart()
            else:
                raise ConformanceError(f"unknown step kind: {kind}")
        return self.vectors


def main() -> int:
    """Parse arguments, run vectors and print the machine-readable verdict."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--daemon", required=True, nargs="+",
                        help="daemon command and its fixed arguments")
    parser.add_argument("--socket", required=True)
    parser.add_argument("--state-dir", required=True)
    parser.add_argument("--vectors", required=True, type=Path)
    parser.add_argument("--wall-mode", choices=("rel", "abs"), default="rel")
    args = parser.parse_args()

    spec = json.loads(args.vectors.read_text(encoding="utf-8"))
    state_dir = Path(args.state_dir)
    state_dir.mkdir(parents=True, exist_ok=True)
    # Ensure a clean ledger so generation starts at 0 for this vector run.
    for name in ("will.jsonl", "state.toml"):
        (state_dir / name).unlink(missing_ok=True)

    env_extra: dict[str, str] = {}
    if args.wall_mode == "rel":
        env_extra["AOS_MOCK_WALL"] = "0"
    else:
        env_extra["AOS_MOCK_WALL"] = "1"

    daemon = Daemon(args.daemon, args.socket, str(state_dir), env_extra)
    runner: Runner | None = None
    try:
        runner = Runner(daemon, str(state_dir))
        count = runner.run(list(spec.get("steps", [])))
        declared = int(spec.get("vectors", count))
        if declared != count:
            raise ConformanceError(
                f"vector file declares {declared} assertions but runner executed {count}")
        print(f"CONFORMANCE_PASS vectors={count}")
        return 0
    except Exception as error:  # noqa: BLE001 - any failure is evidence
        print(f"CONFORMANCE_FAIL {error}", file=sys.stderr)
        return 1
    finally:
        if runner is not None:
            for sock in list(runner.conns.values()):
                sock.close()
        daemon.stop()


if __name__ == "__main__":
    sys.exit(main())
