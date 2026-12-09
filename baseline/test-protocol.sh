#!/bin/sh
# Falsifiable test for the C baseline skeleton prototype.
# Proves: IPC + WillPatch + ledger work with no display stack and no LLM.
set -eu

ROOT=$(cd "$(dirname "$0")" && pwd)
TMP=$(mktemp -d /tmp/aos-baseline-test.XXXXXX)
SOCK="$TMP/ipc.sock"
STATE="$TMP/state"
PID=""

cleanup() {
    if [ -n "$PID" ]; then
        kill "$PID" 2>/dev/null || true
        wait "$PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT INT TERM

"$ROOT/aos-baseline" --socket "$SOCK" --state-dir "$STATE" >"$TMP/daemon.log" 2>&1 &
PID=$!

i=0
while [ ! -S "$SOCK" ] && [ "$i" -lt 50 ]; do
    sleep 0.05
    i=$((i + 1))
done
if [ ! -S "$SOCK" ]; then
    echo "daemon did not create socket" >&2
    cat "$TMP/daemon.log" >&2
    exit 1
fi

python3 - "$SOCK" "$STATE" <<'PY'
import json
import socket
import sys
import time

sock_path, state_dir = sys.argv[1], sys.argv[2]


def connect():
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(2.0)
    s.connect(sock_path)
    return s


def read_line(s):
    buf = b""
    while not buf.endswith(b"\n"):
        chunk = s.recv(4096)
        if not chunk:
            raise AssertionError("connection closed while reading line")
        buf += chunk
        if len(buf) > 65536:
            raise AssertionError("line too long")
    return buf.decode().rstrip("\n")


def read_until(s, prefix):
    deadline = time.time() + 2.0
    while time.time() < deadline:
        line = read_line(s)
        if line.startswith(prefix):
            return line
    raise AssertionError("no line starting with %r" % prefix)


subscriber = connect()
patcher = connect()

subscriber.sendall(b"Subscribe\n")
assert read_line(subscriber) == "Event|Subscribed"

patcher.sendall(b"Ping\n")
assert read_line(patcher) == "Event|Pong"

patcher.sendall(
    b"WillPatch\t7\tagent\ttheme.package\tTokyo Night\tuser requested\n"
)
applied = read_until(patcher, "Event|WillApplied|")
fields = applied.split("|")
assert fields[2] == "7", applied
assert fields[3] == "1", applied
assert fields[4] == "1", applied

changed = read_until(subscriber, "Event|WillChanged|")
fields = changed.split("|")
assert fields[2] == "1", changed
assert fields[3] == "agent", changed
assert fields[4] == "theme.package", changed
assert fields[5] == "user requested", changed

patcher.sendall(b"WillGet\n")
snapshot = read_until(patcher, "Event|WillSnapshot|")
fields = snapshot.split("|")
assert fields[2] == "1", snapshot
assert fields[4] == "Tokyo Night", snapshot

# /usr and other paths are rejected by construction (WillPath allowlist).
patcher.sendall(
    b"WillPatch\t8\tagent\t/usr/bin/evil\tbad\tmust be rejected\n"
)
rejected = read_until(patcher, "Event|WillApplied|8|")
assert "|0|" in rejected, rejected

with open(state_dir + "/state.toml", "r", encoding="utf-8") as f:
    state = f.read()
assert 'theme.package = "Tokyo Night"' in state, state

with open(state_dir + "/will.jsonl", "r", encoding="utf-8") as f:
    lines = [line for line in f if line.strip()]
assert len(lines) == 1, lines
entry = json.loads(lines[0])
assert entry["generation"] == 1, entry
assert entry["actor"] == "agent", entry
assert entry["path"] == "theme.package", entry
assert entry["new"] == "Tokyo Night", entry
assert entry["reason"] == "user requested", entry

patcher.close()
subscriber.close()
print("PASS: IPC + WillPatch + ledger + allowlist; no display, no LLM")
PY

# Restart with the same state dir: generation and value must be recovered
# from state.toml + will.jsonl, proving the ledger is the source of truth.
kill "$PID"
wait "$PID" 2>/dev/null || true
PID=""
i=0
while [ -S "$SOCK" ] && [ "$i" -lt 50 ]; do
    sleep 0.05
    i=$((i + 1))
done

"$ROOT/aos-baseline" --socket "$SOCK" --state-dir "$STATE" >"$TMP/daemon2.log" 2>&1 &
PID=$!
i=0
while [ ! -S "$SOCK" ] && [ "$i" -lt 50 ]; do
    sleep 0.05
    i=$((i + 1))
done
if [ ! -S "$SOCK" ]; then
    echo "restarted daemon did not create socket" >&2
    cat "$TMP/daemon2.log" >&2
    exit 1
fi

python3 - "$SOCK" <<'PY'
import socket
import sys

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(2.0)
s.connect(sys.argv[1])
s.sendall(b"WillGet\n")
buf = b""
while not buf.endswith(b"\n"):
    buf += s.recv(4096)
line = buf.decode().rstrip("\n")
fields = line.split("|")
assert fields[0] == "Event", line
assert fields[1] == "WillSnapshot", line
assert fields[2] == "1", line
assert fields[4] == "Tokyo Night", line
s.close()
print("PASS: restart recovers generation + state from ledger")
PY
