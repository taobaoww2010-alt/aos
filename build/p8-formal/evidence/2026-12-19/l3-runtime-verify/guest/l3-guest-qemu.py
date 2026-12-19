#!/usr/bin/env python3
"""Drive one QEMU disk boot of strict-agent.raw + L3 guest unit, capture serial.

Stdlib-only. Boots --mode disk, waits for L3_GUEST_VERIFY_OK/FAIL on the serial
console, saves the full transcript, and exits 0 only on OK.
"""
import argparse
import os
import pathlib
import pty
import selectors
import subprocess
import time

HERE = pathlib.Path(__file__).resolve().parent


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--qemu", type=pathlib.Path, required=True)
    ap.add_argument("--bundle", type=pathlib.Path, required=True)
    ap.add_argument("--disk", type=pathlib.Path, required=True)
    ap.add_argument("--log", type=pathlib.Path, required=True)
    ap.add_argument("--timeout", type=float, default=180.0)
    args = ap.parse_args()

    args.log.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        "/bin/sh", str(args.qemu), "--mode", "disk",
        "--bundle", str(args.bundle), "--disk", str(args.disk),
        "--ack-systemd-unverified",
    ]
    print("QEMU_CMD=" + " ".join(cmd), flush=True)

    master, slave = pty.openpty()
    proc = subprocess.Popen(
        cmd, stdin=slave, stdout=slave, stderr=slave,
        close_fds=True, start_new_session=True,
    )
    os.close(slave)
    sel = selectors.DefaultSelector()
    sel.register(master, selectors.EVENT_READ)
    buf = bytearray()
    deadline = time.monotonic() + args.timeout
    verdict = None
    try:
        while time.monotonic() < deadline and proc.poll() is None:
            if sel.select(timeout=0.5):
                try:
                    chunk = os.read(master, 65536)
                except OSError:
                    chunk = b""
                if not chunk:
                    break
                buf.extend(chunk)
                text = buf.decode("utf-8", errors="replace").replace("\r", "")
                if "L3_GUEST_VERIFY_OK" in text and verdict is None:
                    verdict = "OK"
                elif "L3_GUEST_VERIFY_FAIL" in text and verdict is None:
                    verdict = "FAIL"
                if verdict:
                    break
    finally:
        args.log.write_bytes(bytes(buf))
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()

    for line in buf.decode("utf-8", errors="replace").replace("\r", "").splitlines():
        if "L3_GUEST" in line:
            print(line, flush=True)
    if verdict == "OK":
        print("L3_GUEST_QEMU_PASS", flush=True)
        return 0
    print(f"L3_GUEST_QEMU_FAIL: verdict={verdict}; log={args.log}", flush=True)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
