#!/usr/bin/env python3
"""PTY acceptance for AOS's explicitly diagnostic systemd 255 rootfs.

This is a new systemd identity test, not the BusyBox minimal-vm smoke test.
Every run uses QEMU snapshot=on through the existing launcher.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import os
from pathlib import Path
import pty
import re
import select
import signal
import sys
import time

PROMPT = b"AOS_SYSTEMD_PROMPT> "


class SerialSession:
    """Own one QEMU process and its controlling pseudo-terminal."""

    def __init__(self, command: list[str], log_path: Path) -> None:
        self.command = command
        self.log_path = log_path
        self.buffer = bytearray()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execvp(command[0], command)
        self.status: int | None = None

    def write_log(self, data: bytes) -> None:
        """Append exact serial bytes to the persistent evidence log."""
        with self.log_path.open("ab") as stream:
            stream.write(data)

    def pump(self, timeout: float = 0.2) -> bool:
        """Read currently available serial bytes; return False at EOF."""
        ready, _, _ = select.select([self.fd], [], [], timeout)
        if not ready:
            return True
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            return False
        self.buffer.extend(data)
        self.write_log(data)
        return True

    def wait_for(self, marker: bytes, timeout: float) -> None:
        """Wait for an exact serial marker while retaining all output."""
        deadline = time.monotonic() + timeout
        while marker not in self.buffer:
            if time.monotonic() >= deadline:
                raise RuntimeError(f"timeout waiting for {marker!r}")
            if not self.pump():
                self.reap()
                raise RuntimeError(f"serial EOF while waiting for {marker!r}; QEMU rc={self.status}")

    def wait_for_line(self, marker: bytes, timeout: float) -> None:
        """Wait for a complete output line, never a substring of command echo."""
        pattern = re.compile(rb"(?m)^" + re.escape(marker) + rb"\r*$")
        deadline = time.monotonic() + timeout
        while pattern.search(self.buffer) is None:
            if time.monotonic() >= deadline:
                raise RuntimeError(f"timeout waiting for output line {marker!r}")
            if not self.pump():
                self.reap()
                raise RuntimeError(f"serial EOF while waiting for {marker!r}; QEMU rc={self.status}")

    def send_command(self, command: str, marker: str, timeout: float = 15.0) -> bytes:
        """Send one command and wait for its unique successful output marker."""
        start = len(self.buffer)
        os.write(self.fd, command.encode("utf-8") + b"\n")
        self.wait_for_line(marker.encode("utf-8"), timeout)
        return bytes(self.buffer[start:])

    def reap(self, timeout: float = 30.0) -> int:
        """Wait for QEMU, draining serial until its process exits."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = os.waitstatus_to_exitcode(status)
                # The final reboot line may still be queued when waitpid
                # reports exit. Drain the slave until EOF before closing it.
                drain_deadline = time.monotonic() + 2.0
                while time.monotonic() < drain_deadline and self.pump():
                    pass
                os.close(self.fd)
                return self.status
            self.pump()
        raise RuntimeError("QEMU did not exit after graceful poweroff request")

    def abort(self) -> None:
        """Terminate only the test-owned QEMU process on a failed assertion."""
        if self.status is None:
            try:
                os.kill(self.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                _, status = os.waitpid(self.pid, 0)
                self.status = os.waitstatus_to_exitcode(status)
            except ChildProcessError:
                pass
        try:
            os.close(self.fd)
        except OSError:
            pass


def require_in(needles: list[str], data: bytes, label: str) -> None:
    """Assert several substrings are present in a command response."""
    text = data.decode("utf-8", errors="replace")
    for needle in needles:
        if needle not in text:
            raise RuntimeError(f"{label}: missing {needle!r}\n{text}")


def require_unit_states(data: bytes) -> None:
    """Bind ordered ActiveState/SubState pairs to target and console units."""
    pairs = re.findall(rb"ActiveState=([a-z]+)\r*\nSubState=([a-z]+)", data)
    if len(pairs) < 2:
        raise RuntimeError("aos.target/aos-console.service state output is incomplete")
    expected = ((b"active", b"active"), (b"active", b"running"))
    names = ("aos.target", "aos-console.service")
    for index, (name, wanted) in enumerate(zip(names, expected)):
        if pairs[index] != wanted:
            raise RuntimeError(f"{name} has unexpected state {pairs[index]!r}; expected {wanted!r}")


def require_shutdown_transaction(serial: bytes) -> None:
    """Require ordered unit-transaction milestones before PID1 shutdown."""
    markers = [
        b"Reached target AOS diagnostic shutdown transaction (minimal subset).",
        b"Reached target AOS diagnostic final target.",
        b"systemd-poweroff.service: Deactivated successfully.",
        b"Reached target AOS minimal poweroff target.",
        b"Shutting down.",
    ]
    positions: list[int] = []
    for marker in markers:
        position = serial.find(marker)
        if position < 0:
            raise RuntimeError(f"shutdown transaction lacks milestone: {marker.decode()}")
        positions.append(position)
    if positions != sorted(positions):
        raise RuntimeError("shutdown transaction milestones are out of order")


def run_once(args: argparse.Namespace, number: int) -> str:
    """Perform one complete boot, identity, interaction and shutdown cycle."""
    log_path = args.log_dir / f"run-{number:02d}.serial.log"
    log_path.write_bytes(b"")
    command = [
        str(args.minimal_dir / "run-qemu.sh"), "--mode", "disk",
        "--bundle", str(args.bundle), "--disk", str(args.disk),
        "--ack-systemd-unverified", "--accel", args.accel,
    ]
    if args.qmp_socket is not None:
        command += ["--qmp-socket", str(args.qmp_socket)]
    session = SerialSession(command, log_path)
    try:
        session.wait_for(PROMPT, args.boot_timeout)
        startup = bytes(session.buffer)
        if re.search(rb"systemd\[1\]: [^\r\n]*systemd 255 running in system mode", startup) is None:
            raise RuntimeError("systemd startup log lacks PID1 systemd 255 identity")
        identity = session.send_command(
            "printf 'AOS_SD_PID1='; readlink /proc/1/exe; "
            "printf 'AOS_SD_UNAME='; uname -srm; "
            "printf 'AOS_SD_CGROUP='; grep -c 'cgroup2 /sys/fs/cgroup' /proc/mounts; "
            "printf 'AOS_SD_ID='; . /etc/os-release; printf '%s/%s\\n' \"$ID\" \"$PRETTY_NAME\"; "
            "printf 'AOS_SD_MACHINE_ID='; cat /etc/machine-id; "
            "printf 'AOS_SD_INTERACTIVE=ok\\n'",
            "AOS_SD_INTERACTIVE=ok",
        )
        require_in([
            "AOS_SD_PID1=/usr/lib/systemd/systemd", "AOS_SD_CGROUP=1",
            "AOS_SD_ID=aos/AOS strict-chain systemd 255 diagnostic",
        ], identity, "identity")
        machine = re.search(r"AOS_SD_MACHINE_ID=([0-9a-f]{32})", identity.decode("utf-8", "replace"))
        if machine is None or machine.group(1) != args.expected_machine_id:
            raise RuntimeError("machine-id does not match rootfs provenance")
        state = session.send_command(
            "systemctl is-system-running; printf 'AOS_SD_IS_RC=%s\\n' \"$?\"; "
            "systemctl show aos.target -p ActiveState -p SubState; "
            "systemctl show aos-console.service -p ActiveState -p SubState; "
            "printf 'AOS_SD_STATE_DONE\\n'",
            "AOS_SD_STATE_DONE",
        )
        require_in(["AOS_SD_IS_RC=0"], state, "manager state")
        require_unit_states(state)
        os.write(session.fd, b"printf 'AOS_SD_POWEROFF_SENT\\n'; systemctl poweroff\n")
        session.wait_for_line(b"AOS_SD_POWEROFF_SENT", 15.0)
        session.reap(args.shutdown_timeout)
        if session.status != 0:
            raise RuntimeError(f"QEMU exited unsuccessfully after poweroff: {session.status}")
        serial = bytes(session.buffer)
        require_shutdown_transaction(serial)
        require_in([
            "Shutting down.",
            "systemd-shutdown[1]: Syncing filesystems",
            "systemd-shutdown[1]: Unmounting file systems",
            "systemd-shutdown[1]: Powering off.",
            "reboot: Power down",
        ], serial, "graceful poweroff evidence")
        if any(marker in serial for marker in (b"poweroff -f", b"poweroff --force")):
            raise RuntimeError("forced poweroff is forbidden")
        return f"run {number}: PASS (systemd PID1, cgroup2, identity, interactive, graceful poweroff)"
    except Exception:
        session.write_log(b"\n=== SYSTEMD SMOKE FAILURE ===\n")
        print(f"FAIL run {number}: complete serial log: {log_path}", file=sys.stderr)
        (args.log_dir / "SUMMARY.txt").write_text(
            f"AOS_SYSTEMD_SMOKE_RESULT=FAIL run={number}\nlog={log_path}\n", encoding="utf-8"
        )
        raise
    finally:
        session.abort()


def main() -> int:
    """Run three cold boots by default and fail nonzero on any deviation."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--minimal-dir", type=Path, default=Path(__file__).resolve().parent.parent / "minimal-vm")
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--disk", required=True, type=Path)
    parser.add_argument("--log-dir", required=True, type=Path)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--boot-timeout", type=float, default=90.0)
    parser.add_argument("--shutdown-timeout", type=float, default=45.0)
    parser.add_argument("--accel", choices=("tcg", "kvm"), default="tcg")
    parser.add_argument("--qmp-socket", type=Path)
    parser.add_argument("--expected-machine-id", help="override the machine-id recorded in DISK.provenance.txt")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    for path in (args.minimal_dir / "run-qemu.sh", args.bundle / "bzImage", args.disk):
        if not path.exists():
            parser.error(f"missing required input: {path}")
    if args.qmp_socket is not None and args.qmp_socket.exists():
        parser.error("--qmp-socket must not already exist")
    if args.expected_machine_id is None:
        disk_provenance = Path(str(args.disk) + ".provenance.txt")
        if not disk_provenance.is_file():
            parser.error(f"missing disk provenance: {disk_provenance}; use --expected-machine-id")
        for line in disk_provenance.read_text(encoding="utf-8").splitlines():
            if line.startswith("machine_id="):
                args.expected_machine_id = line.split("=", 1)[1]
                break
        if args.expected_machine_id is None:
            parser.error("disk provenance lacks machine_id; use --expected-machine-id")
    if re.fullmatch(r"[0-9a-f]{32}", args.expected_machine_id) is None:
        parser.error("expected machine-id must contain exactly 32 lowercase hexadecimal characters")
    args.log_dir.mkdir(parents=True, exist_ok=True)
    started = datetime.now(timezone.utc).isoformat()
    summary = [f"AOS_SYSTEMD_SMOKE_STARTED={started}"]
    summary.append("AOS_SYSTEMD_IDENTITY=strict-chain systemd 255 diagnostic aos.target (NOT BusyBox, NOT full system)")
    for number in range(1, args.runs + 1):
        result = run_once(args, number)
        summary.append(result)
        print(result, flush=True)
    summary.append(f"AOS_SYSTEMD_SMOKE_RESULT=PASS runs={args.runs}")
    (args.log_dir / "SUMMARY.txt").write_text("\n".join(summary) + "\n", encoding="utf-8")
    print(summary[-1])
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (RuntimeError, OSError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        sys.exit(1)
