#!/usr/bin/env python3
"""AOS P5 strict-base acceptance harness (six gate groups, three cold boots).

Each run boots the strict-base image with QEMU (always `snapshot=on`), logs in
on the serial line through the real agetty+login auto-login pair, executes every
gate command, and then asks systemd to power off and checks the four-stage
shutdown transaction.  The full serial byte stream is written to the evidence
directory; nothing is summarised away.

Gates (all must pass, all three runs):

  G0  real PID 1                       comm=systemd and /proc/1/exe is init; cgroup v2
  G1  merged-usr and no lab paths      find / -xdev -name '*glibc-lab*' is empty;
                                       readlink -f /bin /sbin /lib /lib64 -> /usr/*
  G2  no unmerged-usr taint            systemctl show -P Tainted (255.7 has no verb)
  G3  manager fully up                 systemctl is-system-running == running;
                                       systemctl --failed is empty
  G4  journald working                 journalctl -b | wc -l >= 50;
                                       systemctl is-active systemd-journald == active
  G5  udev + kmod                      udevadm info -q path /dev/vda returns a path;
                                       modprobe -n -v i915 rc=0 from /lib/modules/<rel>
  G6  /tmp is tmpfs + clean shutdown   findmnt -no FSTYPE /tmp == tmpfs;
                                       shutdown.target -> final.target ->
                                       poweroff.target -> systemd-shutdown
  G7  login identity                   agetty auto-login reaches a shell and `id -un`
                                       in that shell returns root

Any gate that cannot be evaluated is reported as UNVERIFIED and fails the run:
"the command did not produce output I could parse" is not a pass.

Password-based /etc/shadow authentication is deliberately NOT a P5 gate: the
shipped agetty uses --autologin root, which bypasses password checking.  Every
run records that item explicitly as UNVERIFIED / P7 in its JSON and in
SUMMARY.txt; it is never counted as a pass.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import sys
import time

PROMPT = b"AOS_BASE> "
QEMU = "qemu-system-x86_64"


class GateFailure(RuntimeError):
    """Raised when a gate assertion fails."""


class SerialSession:
    """Own one QEMU process and its controlling pseudo-terminal."""

    def __init__(self, command: list[str], log_path: Path) -> None:
        self.command = command
        self.log_path = log_path
        self.buffer = bytearray()
        self.counter = 0
        self.pid, self.fd = pty.fork()
        if self.pid == 0:  # child
            os.execvp(command[0], command)
        self.status: int | None = None

    # -- io ---------------------------------------------------------------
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
        """Wait for a substring, draining and retaining all output."""
        deadline = time.monotonic() + timeout
        while marker not in self.buffer:
            if time.monotonic() >= deadline:
                raise GateFailure(f"timeout waiting for {marker!r}")
            if not self.pump():
                self.reap()
                raise GateFailure(f"serial EOF while waiting for {marker!r}; QEMU rc={self.status}")

    def wait_for_line(self, marker: bytes, timeout: float) -> None:
        """Wait for a complete line, so a command echo can never satisfy it."""
        pattern = re.compile(rb"(?m)^" + re.escape(marker) + rb"\r*$")
        deadline = time.monotonic() + timeout
        while pattern.search(self.buffer) is None:
            if time.monotonic() >= deadline:
                raise GateFailure(f"timeout waiting for output line {marker!r}")
            if not self.pump():
                self.reap()
                raise GateFailure(f"serial EOF while waiting for {marker!r}; QEMU rc={self.status}")

    def expect_from_here(self, marker: bytes, timeout: float) -> None:
        """Wait for a marker produced *after* this call (no stale matches)."""
        start = len(self.buffer)
        deadline = time.monotonic() + timeout
        while marker not in bytes(self.buffer[start:]):
            if time.monotonic() >= deadline:
                raise GateFailure(f"timeout waiting for {marker!r} after offset {start}")
            if not self.pump():
                self.reap()
                raise GateFailure(f"serial EOF while waiting for {marker!r}; QEMU rc={self.status}")

    # -- commands ---------------------------------------------------------
    def run(self, command: str, timeout: float = 60.0) -> tuple[int, str]:
        """Run one shell command; return (exit status, captured output).

        The tty echoes every byte we type.  Markers are therefore emitted by
        `printf` as real SOH (0x01) delimited tokens: the typed command only
        contains the backslash escapes, never the control bytes themselves,
        so an echoed line can never be mistaken for a marker.  The command's
        own output is redirected to a per-command file, which also keeps a
        wrapped echo from corrupting the captured value.
        """
        self.counter += 1
        token = f"__AOS{self.counter:03d}__"
        marker = token.encode("ascii")
        start = len(self.buffer)
        tmp = f"/tmp/.aos-smoke-{token}-out"
        payload = (
            f"{{ {command}; }} > {tmp} 2>&1; __aos_rc=$?; "
            f"printf '\\001{token}BEGIN\\001\\n'; cat {tmp}; "
            f"printf '\\001{token}RC=%s\\001\\n' \"$__aos_rc\"; "
            f"printf '\\001{token}END\\001\\n'; rm -f {tmp}\n"
        )
        # One write keeps the shell line intact; the echo is emitted as one
        # block before the command's redirected output is cat-ed back.
        os.write(self.fd, payload.encode("utf-8"))
        end_marker = b"\x01" + marker + b"END\x01"
        self.wait_for(end_marker, timeout)
        raw = bytes(self.buffer[start:])
        begin = re.search(rb"\x01" + marker + rb"BEGIN\x01", raw)
        match = re.search(rb"\x01" + marker + rb"RC=(\d+)\x01", raw)
        if begin is None or match is None:
            raise GateFailure(
                f"command produced no status marker: {command!r}\n"
                + raw.decode("utf-8", errors="replace"))
        body = raw[begin.end():match.start()].decode("utf-8", errors="replace")
        lines = [line.rstrip("\r") for line in body.splitlines() if line.strip()]
        return int(match.group(1)), "\n".join(lines).strip()

    # -- lifecycle --------------------------------------------------------
    def send_only(self, command: str) -> None:
        """Send a command without waiting for markers (used for poweroff)."""
        os.write(self.fd, (command + "\n").encode("utf-8"))

    def reap(self, timeout: float = 90.0) -> int:
        """Wait for QEMU to exit, draining serial until EOF."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = os.waitstatus_to_exitcode(status)
                drain = time.monotonic() + 3.0
                while time.monotonic() < drain and self.pump():
                    pass
                os.close(self.fd)
                return self.status
            self.pump()
        raise GateFailure("QEMU did not exit after the poweroff request")

    def abort(self) -> None:
        """Terminate only the QEMU process this harness started."""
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


def sha256_file(path: Path) -> str:
    """Return the hex SHA-256 of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def provenance_value(provenance: Path, key: str) -> str:
    """Read one `key=value` line out of a disk provenance file."""
    for line in provenance.read_text(encoding="utf-8").splitlines():
        if line.startswith(key + "="):
            return line.split("=", 1)[1]
    raise GateFailure(f"{provenance} has no {key}=")


class GateRecorder:
    """Collect gate results for one run and for the whole session."""

    def __init__(self, run: int) -> None:
        self.run = run
        self.results: list[dict[str, object]] = []

    def record(self, gate: str, name: str, passed: bool, expected: str,
               actual: str, output: str = "") -> None:
        """Record one gate assertion and print it immediately."""
        self.results.append({
            "gate": gate, "name": name, "passed": passed,
            "expected": expected, "actual": actual, "output": output,
        })
        mark = "PASS" if passed else "FAIL"
        print(f"  [{mark}] {gate} {name}: expected {expected!r}, got {actual!r}", flush=True)
        if not passed:
            raise GateFailure(f"{gate} {name}: expected {expected!r}, got {actual!r}\n{output}")

    def record_unverified(self, gate: str, name: str, reason: str) -> None:
        """Record a gate that could not be evaluated; this is a failure."""
        self.record(gate, name, False, "evaluable output", f"UNVERIFIED: {reason}")

    def failures(self) -> list[dict[str, object]]:
        """Return every failed or unverified result."""
        return [item for item in self.results if not item["passed"]]


def check_gate1(session: SerialSession, recorder: GateRecorder) -> None:
    """G1: merged-usr layout and zero lab paths anywhere on the root filesystem."""
    status, output = session.run(
        "find / -xdev -name '*glibc-lab*' -print 2>/dev/null | head -20")
    recorder.record("G1", "find / -xdev -name '*glibc-lab*' is empty",
                    status == 0 and output.strip() == "",
                    "empty output", output.strip() or "<empty>", output)
    status, output = session.run(
        "find / -xdev -name '*glibc-lab*' 2>/dev/null | wc -l")
    count = output.strip().splitlines()[-1].strip() if output.strip() else ""
    recorder.record("G1", "glibc-lab path count", count == "0", "0", count or "<empty>", output)

    # BusyBox readlink accepts a single FILE; util-linux's accepts many.
    status, output = session.run(
        "for d in bin sbin lib lib64; do readlink -f /$d; done")
    lines = [line.strip() for line in output.splitlines() if line.strip()]
    expected = ["/usr/bin", "/usr/sbin", "/usr/lib", "/usr/lib64"]
    recorder.record("G1", "readlink -f /bin /sbin /lib /lib64", status == 0 and lines == expected,
                    str(expected), str(lines), output)
    status, output = session.run(
        "for d in bin sbin lib lib64; do printf '%s->%s\\n' \"$d\" \"$(readlink /$d)\"; done")
    pairs = dict(line.split("->", 1) for line in output.splitlines() if "->" in line)
    recorder.record("G1", "top-level symlinks point at usr/*",
                    pairs == {name: "usr/" + name for name in ("bin", "sbin", "lib", "lib64")},
                    "all four -> usr/<name>", str(pairs), output)


def check_gate2(session: SerialSession, recorder: GateRecorder) -> None:
    """G2: systemd must not report the unmerged-usr taint.

    systemd 255.7 has no `systemd-analyze taint` verb (its --help lists no
    such command), so the taint string is read from the manager property
    `Tainted` -- the very same value that newer releases print via that verb.
    The substitution is recorded, not hidden.
    """
    status, verb_output = session.run("systemd-analyze taint 2>&1 || true")
    has_verb = status == 0 and "Unknown command verb" not in verb_output
    recorder.results.append({
        "gate": "G2", "name": "systemd-analyze taint verb availability",
        "passed": True, "expected": "recorded",
        "actual": ("present" if has_verb else
                   "absent in systemd 255.7; using 'systemctl show -P Tainted'"),
        "output": verb_output,
    })
    status, output = session.run("systemctl show -P Tainted 2>&1")
    taints = output.strip()
    recorder.record("G2", "manager Tainted property is readable", status == 0,
                    "rc=0", f"rc={status}", output)
    lowered = taints.lower()
    recorder.record("G2", "taint has no 'unmerged-usr'", "unmerged-usr" not in lowered,
                    "no unmerged-usr", taints or "<empty>", output)
    # Anything else systemd reports is recorded verbatim so the report can state
    # exactly which (if any) other taints the base carries.
    recorder.results.append({
        "gate": "G2", "name": "taint verbatim", "passed": True,
        "expected": "recorded", "actual": taints or "<empty>", "output": output,
    })


def check_gate3(session: SerialSession, recorder: GateRecorder) -> None:
    """G3: the manager must be fully running with no failed units."""
    status, output = session.run("systemctl is-system-running", timeout=120.0)
    state = output.strip().splitlines()[-1].strip() if output.strip() else ""
    recorder.record("G3", "systemctl is-system-running", state == "running",
                    "running (degraded is NOT a pass)", state or "<empty>", output)
    status, output = session.run("systemctl --failed --no-legend --plain")
    failed = [line for line in output.splitlines() if line.strip()]
    recorder.record("G3", "systemctl --failed is empty", status == 0 and not failed,
                    "no failed units", str(failed) if failed else "<empty>", output)
    status, output = session.run("systemctl is-active multi-user.target")
    recorder.record("G3", "multi-user.target is active", output.strip() == "active",
                    "active", output.strip() or "<empty>", output)
    status, output = session.run("systemctl is-active aos-console.service")
    recorder.record("G3", "aos-console.service is active", output.strip() == "active",
                    "active", output.strip() or "<empty>", output)


def check_gate4(session: SerialSession, recorder: GateRecorder) -> None:
    """G4: journald must be running and the boot must have real log content."""
    status, output = session.run("systemctl is-active systemd-journald")
    recorder.record("G4", "systemd-journald is active", output.strip() == "active",
                    "active", output.strip() or "<empty>", output)
    status, output = session.run("journalctl -b --no-pager | wc -l", timeout=120.0)
    count = output.strip().splitlines()[-1].strip() if output.strip() else ""
    recorder.record("G4", "journalctl -b line count >= 50",
                    count.isdigit() and int(count) >= 50, ">= 50", count or "<empty>", output)
    status, output = session.run("journalctl -b --no-pager -o short | tail -3", timeout=120.0)
    recorder.results.append({
        "gate": "G4", "name": "journal tail", "passed": bool(output.strip()),
        "expected": "non-empty", "actual": output.strip()[-200:], "output": output,
    })


def check_gate5(session: SerialSession, recorder: GateRecorder,
                kernel_release: str) -> None:
    """G5: udev must know the root block device and kmod must find i915."""
    status, output = session.run("uname -r")
    release = output.strip()
    recorder.record("G5", "uname -r", release == kernel_release,
                    kernel_release, release or "<empty>", output)
    status, output = session.run("udevadm info -q path /dev/vda")
    path = output.strip()
    recorder.record("G5", "udevadm info -q path /dev/vda",
                    status == 0 and path.startswith("/devices/"),
                    "/devices/...", path or "<empty>", output)
    status, output = session.run("modprobe -n -v i915")
    recorder.record("G5", "modprobe -n -v i915 rc", status == 0, "rc=0", f"rc={status}", output)
    recorder.record("G5", "modprobe reports a /lib/modules path",
                    f"/lib/modules/{kernel_release}/" in output,
                    f"insmod /lib/modules/{kernel_release}/...", output.strip() or "<empty>", output)
    status, output = session.run("modinfo -n i915")
    module = output.strip()
    recorder.record("G5", "modinfo -n i915 path",
                    status == 0 and module.startswith(f"/lib/modules/{kernel_release}/"),
                    f"/lib/modules/{kernel_release}/.../i915.ko", module or "<empty>", output)


def check_gate6_before_shutdown(session: SerialSession, recorder: GateRecorder) -> None:
    """G6 part 1: /tmp must be a tmpfs."""
    status, output = session.run("findmnt -no FSTYPE /tmp")
    fstype = output.strip()
    recorder.record("G6", "findmnt -no FSTYPE /tmp", fstype == "tmpfs", "tmpfs",
                    fstype or "<empty>", output)
    status, output = session.run("findmnt -no TARGET,SOURCE,FSTYPE /tmp")
    recorder.results.append({
        "gate": "G6", "name": "tmp mount detail", "passed": bool(output.strip()),
        "expected": "recorded", "actual": output.strip(), "output": output,
    })


G7_UNVERIFIED_P7 = {
    "gate": "G-PASSWD",
    "name": "password-based /etc/shadow login",
    "status": "UNVERIFIED",
    "scope": "P7",
    "reason": ("agetty uses --autologin root in P5, so the password path is "
               "bypassed; no password authentication is claimed by this gate"),
}


def check_gate7_login_identity(session: SerialSession, recorder: GateRecorder,
                               boot_log: str) -> None:
    """G7: prove the prompt came from agetty->BusyBox login and identify it.

    The shipped unit starts `/usr/sbin/agetty --autologin root`, which execs
    the BusyBox login applet.  We record the real serial banner and then ask
    the resulting shell `id -un`; an untested ExecStart line could otherwise
    leave a green prompt without proving the identity chain.
    """
    banner = next((line.strip() for line in boot_log.splitlines()
                   if "login:" in line and "automatic login" in line), "")
    recorder.record("G7", "agetty auto-login banner on serial console",
                    "login:" in banner and "root" in banner,
                    "'login: root (automatic login)'", banner or "<missing>", banner)
    status, output = session.run("id -un")
    identity = output.strip()
    recorder.record("G7", "login shell identity (id -un)",
                    status == 0 and identity == "root",
                    "root", identity or "<empty>", output)
    # Explicitly surface what P5 does NOT verify.  This is not a gate result:
    # the harness still exits non-zero only for failed gates, but neither the
    # JSON nor SUMMARY.txt may imply that password authentication passed.
    recorder.results.append({
        "gate": "G-PASSWD", "name": G7_UNVERIFIED_P7["name"],
        "passed": True, "status": "UNVERIFIED",
        "expected": "UNVERIFIED / P7 (not a P5 gate)",
        "actual": "UNVERIFIED: " + G7_UNVERIFIED_P7["reason"],
        "output": "",
    })


def check_gate6_shutdown(session: SerialSession, recorder: GateRecorder,
                         timeout: float) -> None:
    """G6 part 2: the four-stage shutdown transaction must complete in order."""
    # A poweroff does not get to print a trailing marker: the manager tears
    # down the very tty the marker would be written to.  Send the command and
    # wait for QEMU to exit instead.
    session.send_only("systemctl poweroff --no-block")
    status = session.reap(timeout)
    # systemd colours target names with ANSI SGR sequences, e.g.
    # b"Reached target \x1b[0;1;39mSystem Shutdown\x1b[0m.".  The raw log is kept
    # byte-for-byte on disk; strip SGR only for the marker search.
    raw_serial = bytes(session.buffer)
    serial = re.sub(rb"\x1b\[[0-9;]*m", b"", raw_serial)
    recorder.record("G6", "QEMU exit status after poweroff", status == 0, "0", str(status))

    # systemd logs the target *Description*, not the unit name:
    #   shutdown.target -> "System Shutdown"
    #   final.target    -> "Late Shutdown Services"
    #   poweroff.target -> "System Power Off"
    # All three plus the systemd-shutdown binary and the kernel powerdown are
    # required, in that order.  Names are kept in the labels for the report.
    stages = [
        (b"Reached target System Shutdown.", "stage 1 shutdown.target"),
        (b"Reached target Late Shutdown Services.", "stage 2 final.target"),
        (b"Reached target System Power Off.", "stage 3 poweroff.target"),
        (b"systemd-shutdown[1]: Powering off.", "stage 4 systemd-shutdown"),
    ]
    positions = []
    for marker, label in stages:
        position = serial.find(marker)
        recorder.record("G6", f"shutdown {label}", position >= 0,
                        marker.decode(), "found" if position >= 0 else "missing")
        positions.append(position if position >= 0 else -1)
    recorder.record("G6", "shutdown stages are ordered",
                    positions == sorted(positions) and min(positions) >= 0,
                    "monotonically increasing offsets", str(positions))
    recorder.record("G6", "kernel reports power down", b"reboot: Power down" in serial,
                    "reboot: Power down",
                    "found" if b"reboot: Power down" in serial else "missing")
    forced = [marker for marker in (b"poweroff -f", b"poweroff --force", b"--force --force")
              if marker in serial]
    recorder.record("G6", "no forced poweroff was used", not forced,
                    "no force", str(forced) if forced else "none")


def run_once(args: argparse.Namespace, number: int, kernel_release: str) -> dict[str, object]:
    """Boot once, run every gate, and return this run's structured result."""
    log_path = args.evidence / f"run-{number:02d}.serial.log"
    log_path.write_bytes(b"")
    command = [
        QEMU, "-machine", "q35", "-accel", args.accel, "-m", str(args.memory),
        "-nographic", "-monitor", "none", "-no-reboot",
        "-nic", "user,id=aosnet,model=virtio-net-pci",
        "-drive", f"file={args.disk},format=raw,if=virtio,snapshot=on",
        "-kernel", str(args.bundle / "bzImage"),
        "-initrd", str(args.bundle / "initramfs.cpio"),
        "-append", "console=ttyS0 root=/dev/vda rw panic=-1",
    ]
    print(f"run {number}: {' '.join(command)}", flush=True)
    session = SerialSession(command, log_path)
    recorder = GateRecorder(number)
    started = dt.datetime.now(dt.timezone.utc).isoformat()
    try:
        session.wait_for(PROMPT, args.boot_timeout)
        boot_log = bytes(session.buffer).decode("utf-8", errors="replace")
        if "systemd 255 running in system mode" not in boot_log:
            recorder.record_unverified("G0", "systemd PID1 banner",
                                       "serial log lacks 'systemd 255 running in system mode'")
        check_gate7_login_identity(session, recorder, boot_log)
        # /usr/sbin/init is a byte-identical copy of /usr/lib/systemd/systemd:
        # build-rootfs.py hardlinks them, but 'mkfs.ext4 -d' materialises the
        # second link as a separate inode, so inode comparison would be wrong.
        # BusyBox switch_root also refuses an absolute symlink as init.  The
        # kernel's comm=systemd plus an init pathname is the honest proof.
        status, output = session.run(
            "echo \"$(cat /proc/1/comm) $(readlink /proc/1/exe)\"")
        match = re.search(r"systemd\s+(/\S+)", output)
        pid1_is_systemd = (match is not None and match.group(1) in
                           ("/usr/sbin/init", "/sbin/init", "/usr/lib/systemd/systemd"))
        recorder.record("G0", "PID 1 is systemd", pid1_is_systemd,
                        "comm=systemd and /proc/1/exe is the regular init file",
                        output.strip() or "<empty>", output)
        status, output = session.run("grep -c 'cgroup2 /sys/fs/cgroup' /proc/mounts")
        recorder.record("G0", "cgroup v2 is mounted", output.strip() == "1", "1",
                        output.strip() or "<empty>", output)

        check_gate1(session, recorder)
        check_gate2(session, recorder)
        check_gate3(session, recorder)
        check_gate4(session, recorder)
        check_gate5(session, recorder, kernel_release)
        check_gate6_before_shutdown(session, recorder)
        check_gate6_shutdown(session, recorder, args.shutdown_timeout)
        result = {
            "run": number, "started_utc": started, "passed": True,
            "gates": recorder.results, "unverified": [dict(G7_UNVERIFIED_P7)],
            "serial_log": str(log_path),
        }
    except Exception as error:  # noqa: BLE001 - every failure is evidence
        session.write_log(f"\n=== AOS STRICT BASE GATE FAILURE ===\n{error}\n".encode())
        result = {
            "run": number, "started_utc": started, "passed": False,
            "error": str(error), "gates": recorder.results,
            "unverified": [dict(G7_UNVERIFIED_P7)], "serial_log": str(log_path),
        }
        print(f"FAIL run {number}: {error}", file=sys.stderr, flush=True)
    finally:
        session.abort()
    return result


def main() -> int:
    """Run the requested number of cold boots and write the evidence bundle."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--disk", required=True, type=Path)
    parser.add_argument("--evidence", required=True, type=Path)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--memory", type=int, default=1024)
    parser.add_argument("--boot-timeout", type=float, default=240.0)
    parser.add_argument("--shutdown-timeout", type=float, default=120.0)
    parser.add_argument("--accel", choices=("tcg", "kvm"), default="tcg")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    for path in (args.bundle / "bzImage", args.bundle / "initramfs.cpio", args.disk):
        if not path.exists():
            parser.error(f"missing required input: {path}")
    disk_provenance = Path(str(args.disk) + ".provenance.txt")
    if not disk_provenance.is_file():
        parser.error(f"missing disk provenance: {disk_provenance}")
    kernel_release = provenance_value(disk_provenance, "rootfs_kernel_release")
    args.evidence.mkdir(parents=True, exist_ok=True)

    before = sha256_file(args.disk)
    (args.evidence / "base.before.sha256").write_text(
        f"{before}  {args.disk.name}\n", encoding="utf-8")
    print(f"base image SHA-256 before: {before}")

    results = []
    for number in range(1, args.runs + 1):
        results.append(run_once(args, number, kernel_release))
        (args.evidence / f"run-{number:02d}.json").write_text(
            json.dumps(results[-1], indent=2) + "\n", encoding="utf-8")

    after = sha256_file(args.disk)
    (args.evidence / "base.after.sha256").write_text(
        f"{after}  {args.disk.name}\n", encoding="utf-8")
    base_unchanged = before == after

    passed_runs = sum(1 for result in results if result["passed"])
    lines = [
        f"AOS_STRICT_BASE_SMOKE_STARTED={results[0]['started_utc']}",
        f"AOS_STRICT_BASE_KERNEL={kernel_release}",
        f"AOS_STRICT_BASE_DISK={args.disk}",
        f"AOS_STRICT_BASE_DISK_SHA256_BEFORE={before}",
        f"AOS_STRICT_BASE_DISK_SHA256_AFTER={after}",
        f"AOS_STRICT_BASE_DISK_UNCHANGED={'yes' if base_unchanged else 'NO'}",
        f"AOS_STRICT_BASE_RUNS={len(results)}",
        f"AOS_STRICT_BASE_RUNS_PASSED={passed_runs}",
        "AOS_STRICT_BASE_PASSWORD_LOGIN=UNVERIFIED / P7 (not a P5 gate)",
        "AOS_STRICT_BASE_G_BPF=DEFERRED / UNVERIFIED (kernel lacks "
        "CONFIG_BPF_SYSCALL/CGROUP_BPF; systemd built with -Dbpf-framework=disabled)",
    ]
    for result in results:
        for item in result["gates"]:
            if "status" in item:  # reported once, in the unverified block below
                continue
            state = "PASS" if item["passed"] else "FAIL"
            lines.append(
                f"run{result['run']:02d} {item['gate']} "
                f"{state} {item['name']}: "
                f"expected={item['expected']!r} actual={item['actual']!r}")
        for item in result.get("unverified", []):
            lines.append(
                f"run{result['run']:02d} {item['gate']} UNVERIFIED "
                f"{item['name']} (deferred to {item['scope']}): {item['reason']}")
        if not result["passed"]:
            lines.append(f"run{result['run']:02d} ERROR: {result.get('error')}")
    verdict = "PASS" if passed_runs == len(results) and base_unchanged else "FAIL"
    lines.append(f"AOS_STRICT_BASE_SMOKE_RESULT={verdict}")
    (args.evidence / "SUMMARY.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")

    manifest = []
    for path in sorted(args.evidence.rglob("*")):
        if path.is_file() and path.name != "SHA256SUMS":
            manifest.append(f"{sha256_file(path)}  {path.relative_to(args.evidence)}\n")
    (args.evidence / "SHA256SUMS").write_text("".join(manifest), encoding="utf-8")

    print(f"AOS_STRICT_BASE_SMOKE_RESULT={verdict} ({passed_runs}/{len(results)} runs, "
          f"base image unchanged: {base_unchanged})")
    return 0 if verdict == "PASS" else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (GateFailure, OSError, ValueError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        sys.exit(1)
